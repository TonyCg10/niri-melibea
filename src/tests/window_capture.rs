//! Window capture seen from a client: who sees the globals, which windows may be captured, what
//! a capture session announces and the frames it fills.

use std::fs::File;
use std::io::Write as _;
use std::os::fd::{AsFd as _, FromRawFd as _};
use std::os::unix::fs::FileExt as _;
use std::sync::{Arc, Mutex};

use niri_config::Config;
use niri_ipc::Action;
use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::{
    self, ExtForeignToplevelHandleV1,
};
use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::{
    self, ExtForeignToplevelListV1,
};
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1;
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::{
    self, ExtImageCopyCaptureFrameV1, FailureReason,
};
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
    ExtImageCopyCaptureManagerV1, Options,
};
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    self, ExtImageCopyCaptureSessionV1,
};
use smithay::reexports::wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle};

use super::client::{ClientId, State};
use crate::niri::LockState;
use super::*;

const SOURCE_MANAGER: &str = "ext_foreign_toplevel_image_capture_source_manager_v1";
const COPY_MANAGER: &str = "ext_image_copy_capture_manager_v1";
const OUTPUT_SOURCE_MANAGER: &str = "ext_output_image_capture_source_manager_v1";

/// What a capture session has told its client so far.
#[derive(Debug, Default)]
struct Probe {
    size: Option<(u32, u32)>,
    formats: Vec<wl_shm::Format>,
    done: u32,
    stopped: bool,
}

/// What the capture registry bound and the toplevels the list announced.
#[derive(Default)]
struct CaptureData(Mutex<Bound>);

#[derive(Default)]
struct Bound {
    source_manager: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    copy_manager: Option<ExtImageCopyCaptureManagerV1>,
    lock_manager: Option<ExtSessionLockManagerV1>,
    shm: Option<WlShm>,
    toplevels: Vec<ExtForeignToplevelHandleV1>,
}

#[derive(Default)]
struct HandleData(Mutex<Toplevel>);

#[derive(Default)]
struct Toplevel {
    identifier: String,
    closed: bool,
}

/// A capture client: one of the fixture's clients, with a registry of its own.
struct Capture {
    client: ClientId,
    data: Arc<CaptureData>,
}

impl Capture {
    fn new(f: &mut Fixture, client: ClientId) -> Self {
        let data = Arc::new(CaptureData::default());
        let c = f.client(client);
        c.display.get_registry(&c.qh, data.clone());
        c.connection.flush().unwrap();
        // One roundtrip for the globals, another for what binding them announces.
        f.double_roundtrip(client);
        Self { client, data }
    }

    /// The foreign-toplevel handle of the window niri knows as `id`.
    fn handle(&self, id: u64) -> ExtForeignToplevelHandleV1 {
        let identifier = id.to_string();
        let bound = self.data.0.lock().unwrap();
        bound
            .toplevels
            .iter()
            .find(|handle| toplevel(handle, |t| t.identifier == identifier))
            .expect("the window was announced")
            .clone()
    }

    /// Opens a capture session on the window niri knows as `id`.
    fn session(&self, f: &mut Fixture, id: u64) -> Arc<Mutex<Probe>> {
        self.open(f, id).1
    }

    /// Opens a capture session on the window niri knows as `id` and keeps its proxy.
    fn open(&self, f: &mut Fixture, id: u64) -> (ExtImageCopyCaptureSessionV1, Arc<Mutex<Probe>>) {
        let opened = self.create_session(f, id);
        f.double_roundtrip(self.client);
        opened
    }

    /// Asks for a capture session without letting niri read the request yet.
    fn create_session(
        &self,
        f: &mut Fixture,
        id: u64,
    ) -> (ExtImageCopyCaptureSessionV1, Arc<Mutex<Probe>>) {
        let handle = self.handle(id);
        let probe = Arc::new(Mutex::new(Probe::default()));

        let qh = f.client(self.client).qh.clone();
        let session = {
            let bound = self.data.0.lock().unwrap();
            let sources = bound.source_manager.as_ref().expect("no source manager");
            let copies = bound.copy_manager.as_ref().expect("no copy manager");
            let source = sources.create_source(&handle, &qh, ());
            copies.create_session(&source, Options::empty(), &qh, probe.clone())
        };

        (session, probe)
    }

    /// A `wl_shm` buffer of this client, in a pool with 32 spare bytes after it.
    fn shm_buffer(
        &self,
        f: &mut Fixture,
        width: i32,
        height: i32,
        stride: i32,
        offset: i32,
        format: wl_shm::Format,
    ) -> ShmBuffer {
        let qh = f.client(self.client).qh.clone();
        let bound = self.data.0.lock().unwrap();
        let shm = bound.shm.as_ref().expect("no wl_shm");
        ShmBuffer::new(shm, &qh, width, height, stride, offset, format)
    }

    /// Asks for a frame into `buffer` and lets niri answer.
    fn frame(
        &self,
        f: &mut Fixture,
        session: &ExtImageCopyCaptureSessionV1,
        buffer: &ShmBuffer,
    ) -> (ExtImageCopyCaptureFrameV1, Arc<Mutex<FrameProbe>>) {
        let requested = self.request_frame(f, session, buffer);
        f.double_roundtrip(self.client);
        requested
    }

    /// Asks for a frame without letting niri read the request yet.
    fn request_frame(
        &self,
        f: &mut Fixture,
        session: &ExtImageCopyCaptureSessionV1,
        buffer: &ShmBuffer,
    ) -> (ExtImageCopyCaptureFrameV1, Arc<Mutex<FrameProbe>>) {
        let qh = f.client(self.client).qh.clone();
        let probe = Arc::new(Mutex::new(FrameProbe::default()));
        let frame = session.create_frame(&qh, probe.clone());
        frame.attach_buffer(&buffer.buffer);
        frame.capture();
        (frame, probe)
    }

    fn lock_session(&self, f: &mut Fixture) {
        let qh = f.client(self.client).qh.clone();
        {
            let bound = self.data.0.lock().unwrap();
            let manager = bound.lock_manager.as_ref().expect("no lock manager");
            manager.lock(&qh, ());
        }
        f.double_roundtrip(self.client);
    }
}

/// What a capture frame has told its client so far.
#[derive(Debug, Default)]
struct FrameProbe {
    ready: bool,
    failed: Option<FailureReason>,
    damage: Vec<(i32, i32, i32, i32)>,
}

const SPARE: usize = 32;
const FILL: u8 = 0xAA;

/// A `wl_shm` buffer over a memfd whose bytes start as `FILL`.
struct ShmBuffer {
    file: File,
    len: usize,
    buffer: WlBuffer,
    _pool: WlShmPool,
}

impl ShmBuffer {
    fn new(
        shm: &WlShm,
        qh: &QueueHandle<State>,
        width: i32,
        height: i32,
        stride: i32,
        offset: i32,
        format: wl_shm::Format,
    ) -> Self {
        let len = usize::try_from(offset + stride * height).unwrap() + SPARE;

        // SAFETY: memfd_create returns a new fd or -1, checked below.
        let fd = unsafe { libc::memfd_create(c"window-capture-test".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0, "memfd_create failed");
        // SAFETY: the fd is new and owned by nothing else.
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(&vec![FILL; len]).unwrap();

        let pool = shm.create_pool(file.as_fd(), i32::try_from(len).unwrap(), qh, ());
        let buffer = pool.create_buffer(offset, width, height, stride, format, qh, ());
        Self {
            file,
            len,
            buffer,
            _pool: pool,
        }
    }

    /// Overwrites the pool from its start.
    fn write(&self, bytes: &[u8]) {
        self.file.write_all_at(bytes, 0).unwrap();
    }

    /// The whole pool.
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; self.len];
        self.file.read_exact_at(&mut bytes, 0).unwrap();
        bytes
    }
}

const RED: [u32; 4] = [u32::MAX, 0, 0, u32::MAX];
const GREEN: [u32; 4] = [0, u32::MAX, 0, u32::MAX];
/// Opaque red and green as `Argb8888` lays them out in memory.
const RED_BYTES: [u8; 4] = [0, 0, 255, 255];
const GREEN_BYTES: [u8; 4] = [0, 255, 0, 255];

fn attach_colour(f: &mut Fixture, client: ClientId, surface: &WlSurface, [r, g, b, a]: [u32; 4]) {
    let window = f.client(client).window(surface);
    let buffer = window
        .spbm
        .create_u32_rgba_buffer(r, g, b, a, &window.qh, ());
    window.surface.attach(Some(&buffer), 0, 0);
    // Upstream's capture serves a waiting frame on damage, not on any commit.
    window.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
}

/// Maps a 100×100 window of one colour and returns its surface and the id niri gave it.
fn map_coloured_window(f: &mut Fixture, client: ClientId, colour: [u32; 4]) -> (WlSurface, u64) {
    let (surface, id) = map_window(f, client, None);
    attach_colour(f, client, &surface, colour);
    f.client(client).window(&surface).commit();
    f.double_roundtrip(client);
    (surface, id)
}

/// A rendering fixture with a red window and a capture session on it.
fn set_up_red() -> (
    Fixture,
    ClientId,
    WlSurface,
    u64,
    Capture,
    ExtImageCopyCaptureSessionV1,
) {
    let (f, client, surface, id, capture, session, _) = set_up_red_with(Config::default());
    (f, client, surface, id, capture, session)
}

/// `set_up_red` with a config, also returning what the session was told.
fn set_up_red_with(
    config: Config,
) -> (
    Fixture,
    ClientId,
    WlSurface,
    u64,
    Capture,
    ExtImageCopyCaptureSessionV1,
    Arc<Mutex<Probe>>,
) {
    let mut f = Fixture::with_config(config);
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let (surface, id) = map_coloured_window(&mut f, client, RED);
    let capture = Capture::new(&mut f, client);
    let (session, probe) = capture.open(&mut f, id);
    assert_accepted(&probe);
    (f, client, surface, id, capture, session, probe)
}

/// A session that has served one frame and holds a second one, waiting for a commit.
struct Pending {
    f: Fixture,
    client: ClientId,
    surface: WlSurface,
    id: u64,
    capture: Capture,
    session: ExtImageCopyCaptureSessionV1,
    session_probe: Arc<Mutex<Probe>>,
    /// The waiting frame's buffer, never written so far.
    buffer: ShmBuffer,
    frame_probe: Arc<Mutex<FrameProbe>>,
}

fn set_up_pending(config: Config) -> Pending {
    let (mut f, client, surface, id, capture, session, session_probe) = set_up_red_with(config);
    let first = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_, probe) = capture.frame(&mut f, &session, &first);
    assert_ready(&probe);

    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_, frame_probe) = capture.frame(&mut f, &session, &buffer);
    assert_waiting(&frame_probe);

    Pending {
        f,
        client,
        surface,
        id,
        capture,
        session,
        session_probe,
        buffer,
        frame_probe,
    }
}

fn assert_untouched(buffer: &ShmBuffer) {
    assert!(
        buffer.bytes().iter().all(|&b| b == FILL),
        "the pool was written"
    );
}

fn assert_failed(probe: &Mutex<FrameProbe>, reason: FailureReason) {
    let probe = probe.lock().unwrap();
    assert!(!probe.ready, "the frame is ready: {probe:?}");
    assert_eq!(probe.failed, Some(reason));
}

/// The session and its pending frame were stopped, no pixel was handed out and niri holds nothing.
fn assert_stopped(pending: &mut Pending) {
    {
        let probe = pending.session_probe.lock().unwrap();
        assert!(probe.stopped, "the session is not stopped: {probe:?}");
    }
    assert_failed(&pending.frame_probe, FailureReason::Stopped);
    assert_untouched(&pending.buffer);
    assert_eq!(pending.f.niri().image_copy_sessions.len(), 0);
}

/// Blocks windows titled "secret", a rule that matches as soon as niri reads the title.
fn secret_rule() -> Config {
    Config::parse_mem(
        r#"
        window-rule {
            match title="secret"
            block-out-from "screencast"
        }
        "#,
    )
    .unwrap()
}

/// Blocks windows that are the target of a window cast: a rule niri only flags for its next
/// refresh.
fn flagged_rule() -> Config {
    Config::parse_mem(
        r#"
        window-rule {
            match is-window-cast-target=true
            block-out-from "screencast"
        }
        "#,
    )
    .unwrap()
}

/// Makes the flagged rule match without letting niri refresh before it reads the next request.
fn flag_the_window(f: &mut Fixture) {
    f.niri()
        .layout
        .with_windows_mut(|mapped, _| mapped.set_is_window_cast_target(true));
}

fn disconnect(f: &mut Fixture, client: ClientId) {
    f.state.clients.retain(|c| c.id != client);
    for _ in 0..10 {
        f.dispatch();
    }
}

fn assert_ready(probe: &Mutex<FrameProbe>) {
    let probe = probe.lock().unwrap();
    assert!(probe.ready, "the frame is not ready: {probe:?}");
    assert_eq!(probe.failed, None);
}

fn assert_waiting(probe: &Mutex<FrameProbe>) {
    let probe = probe.lock().unwrap();
    assert!(!probe.ready, "the frame is ready: {probe:?}");
    assert_eq!(probe.failed, None);
}

fn first_pixel(buffer: &ShmBuffer) -> [u8; 4] {
    buffer.bytes()[..4].try_into().unwrap()
}

fn toplevel<T>(handle: &ExtForeignToplevelHandleV1, read: impl FnOnce(&Toplevel) -> T) -> T {
    let data = handle.data::<Arc<HandleData>>().unwrap();
    read(&data.0.lock().unwrap())
}

fn set_up_with(config: Config) -> (Fixture, ClientId) {
    let mut f = Fixture::with_config(config);
    // Upstream's capture builds its constraints with the renderer.
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    (f, client)
}

fn set_up() -> (Fixture, ClientId) {
    set_up_with(Config::default())
}

/// Maps a 100×100 window and returns its surface and the id niri gave it.
fn map_window(f: &mut Fixture, client: ClientId, title: Option<&str>) -> (WlSurface, u64) {
    map_window_with_parent(f, client, title, None)
}

/// `map_window` for a window that may be the child of `parent`.
fn map_window_with_parent(
    f: &mut Fixture,
    client: ClientId,
    title: Option<&str>,
    parent: Option<&WlSurface>,
) -> (WlSurface, u64) {
    let parent = parent.map(|parent| f.client(client).window(parent).xdg_toplevel.clone());
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    if let Some(title) = title {
        window.set_title(title);
    }
    if let Some(parent) = &parent {
        window.xdg_toplevel.set_parent(Some(parent));
    }
    window.commit();
    f.roundtrip(client);

    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    // Ids only grow, so the newest window has the largest.
    let id = f
        .niri()
        .layout
        .windows()
        .map(|(_, mapped)| mapped.id().get())
        .max()
        .expect("the window is mapped");
    (surface, id)
}

fn assert_accepted(probe: &Mutex<Probe>) {
    let probe = probe.lock().unwrap();
    assert!(!probe.stopped, "the session is stopped: {probe:?}");
    assert_eq!(probe.done, 1);
}

fn assert_refused(probe: &Mutex<Probe>) {
    let probe = probe.lock().unwrap();
    assert!(probe.stopped, "the session is not stopped: {probe:?}");
    assert_eq!(probe.size, None);
    assert_eq!(probe.done, 0);
}

#[test]
fn the_capture_globals_are_hidden_from_restricted_clients() {
    let mut f = Fixture::new();
    let unrestricted = f.add_client();
    let restricted = f.add_restricted_client();

    let versions = |f: &mut Fixture, client: ClientId, interface: &str| -> Vec<u32> {
        let globals = &f.client(client).state.globals;
        globals
            .iter()
            .filter(|global| global.interface == interface)
            .map(|global| global.version)
            .collect()
    };

    for interface in [SOURCE_MANAGER, COPY_MANAGER] {
        assert_eq!(
            versions(&mut f, unrestricted, interface),
            [1],
            "{interface}"
        );
        assert!(
            versions(&mut f, restricted, interface).is_empty(),
            "{interface}"
        );
    }
    // Upstream also offers output capture, to unrestricted clients only.
    assert!(versions(&mut f, restricted, OUTPUT_SOURCE_MANAGER).is_empty());
}

#[test]
fn the_size_follows_the_output_scale() {
    let config = Config::parse_mem(r#"output "headless-1" { scale 2.0; }"#).unwrap();
    let (mut f, client) = set_up_with(config);
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);

    let probe = capture.session(&mut f, id);

    assert_accepted(&probe);
    assert_eq!(probe.lock().unwrap().size, Some((200, 200)));
}

#[test]
fn a_blocked_window_gets_a_stopped_session() {
    let config = Config::parse_mem(
        r#"
        window-rule {
            match title="secret"
            block-out-from "screencast"
        }
        window-rule {
            match title="vault"
            block-out-from "screen-capture"
        }
        "#,
    )
    .unwrap();
    let (mut f, client) = set_up_with(config);
    let (_, secret) = map_window(&mut f, client, Some("secret"));
    let (_, vault) = map_window(&mut f, client, Some("vault"));
    let (_, plain) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);

    assert_refused(&capture.session(&mut f, secret));
    assert_refused(&capture.session(&mut f, vault));
    assert_accepted(&capture.session(&mut f, plain));
}

#[test]
fn a_minimized_window_gets_a_session() {
    let (mut f, client) = set_up();
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);
    assert_accepted(&capture.session(&mut f, id));

    f.niri_state()
        .run_ipc_action(Action::MinimizeWindow {
            id: Some(id),
            transition: None,
        })
        .unwrap();
    f.double_roundtrip(client);

    let handle = capture.handle(id);
    assert!(!toplevel(&handle, |t| t.closed));
    let probe = capture.session(&mut f, id);
    assert_accepted(&probe);
    assert_eq!(probe.lock().unwrap().size, Some((100, 100)));
}

#[test]
fn a_locked_session_refuses_capture() {
    let (mut f, client) = set_up();
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);
    assert_accepted(&capture.session(&mut f, id));

    capture.lock_session(&mut f);

    assert_refused(&capture.session(&mut f, id));
}

#[test]
fn a_window_without_an_output_gets_a_stopped_session() {
    let (mut f, client) = set_up();
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);
    assert_accepted(&capture.session(&mut f, id));

    let output = f.niri_output(1);
    f.niri().remove_output(&output);
    f.double_roundtrip(client);

    assert_refused(&capture.session(&mut f, id));
}

#[test]
fn a_closed_window_s_handle_gets_a_stopped_session() {
    let (mut f, client) = set_up();
    let (surface, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);
    assert_accepted(&capture.session(&mut f, id));

    let window = f.client(client).window(&surface);
    window.attach_null();
    window.commit();
    f.double_roundtrip(client);

    let handle = capture.handle(id);
    assert!(toplevel(&handle, |t| t.closed));
    assert_refused(&capture.session(&mut f, id));
}

#[test]
fn a_frame_holds_the_window_s_pixels() {
    let (mut f, _, _, _, capture, session) = set_up_red();
    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);

    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

    assert_ready(&probe);
    assert_eq!(probe.lock().unwrap().damage, [(0, 0, 100, 100)]);
    let bytes = buffer.bytes();
    assert_eq!(bytes[..4], RED_BYTES);
    let last = 400 * 100 - 4;
    assert_eq!(bytes[last..last + 4], RED_BYTES);
}

#[test]
fn a_wider_stride_and_an_offset_are_filled_row_by_row() {
    let (mut f, _, _, _, capture, session) = set_up_red();
    let (offset, stride) = (64, 416);
    let buffer = capture.shm_buffer(&mut f, 100, 100, stride, offset, wl_shm::Format::Argb8888);

    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

    assert_ready(&probe);
    let bytes = buffer.bytes();
    let (offset, stride) = (offset as usize, stride as usize);
    assert_eq!(bytes.len(), offset + stride * 100 + SPARE);
    assert!(
        bytes[..offset].iter().all(|&b| b == FILL),
        "the leading bytes"
    );
    for y in 0..100 {
        let row = &bytes[offset + y * stride..offset + (y + 1) * stride];
        assert!(
            row[..400].chunks(4).all(|pixel| pixel == RED_BYTES),
            "row {y}"
        );
        assert!(row[400..].iter().all(|&b| b == FILL), "row {y}'s padding");
    }
    assert!(
        bytes[offset + stride * 100..].iter().all(|&b| b == FILL),
        "the trailing bytes"
    );
}

#[test]
fn a_wrong_buffer_fails_with_buffer_constraints() {
    let (mut f, _, _, _, capture, session) = set_up_red();

    for (width, stride, format) in [
        (101, 404, wl_shm::Format::Argb8888),
        (99, 396, wl_shm::Format::Argb8888),
    ] {
        let buffer = capture.shm_buffer(&mut f, width, 100, stride, 0, format);

        let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

        let failed = probe.lock().unwrap().failed;
        assert_eq!(
            failed,
            Some(FailureReason::BufferConstraints),
            "{width} {format:?}"
        );
        assert!(
            buffer.bytes().iter().all(|&b| b == FILL),
            "{width} {format:?}"
        );
    }
}

#[test]
fn a_resized_window_sends_new_constraints() {
    let (mut f, client, surface, id, capture, _) = set_up_red();
    let (session, probe) = capture.open(&mut f, id);

    let window = f.client(client).window(&surface);
    window.set_size(150, 100);
    window.commit();
    f.double_roundtrip(client);

    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_frame, frame_probe) = capture.frame(&mut f, &session, &buffer);

    let failed = frame_probe.lock().unwrap().failed;
    assert_eq!(failed, Some(FailureReason::BufferConstraints));
    let probe = probe.lock().unwrap();
    assert_eq!(probe.size, Some((150, 100)));
    assert_eq!(probe.done, 2);
    assert!(!probe.stopped);
}

#[test]
fn a_second_frame_waits_for_a_commit() {
    let (mut f, client, surface, _, capture, session) = set_up_red();
    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_first, probe) = capture.frame(&mut f, &session, &buffer);
    assert_ready(&probe);

    let (_second, probe) = capture.frame(&mut f, &session, &buffer);
    f.double_roundtrip(client);
    assert_waiting(&probe);

    attach_colour(&mut f, client, &surface, GREEN);
    f.client(client).window(&surface).commit();
    f.double_roundtrip(client);

    assert_ready(&probe);
    assert_eq!(first_pixel(&buffer), GREEN_BYTES);
}

#[test]
fn a_commit_before_the_request_serves_at_once() {
    let (mut f, client, surface, _, capture, session) = set_up_red();
    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_first, probe) = capture.frame(&mut f, &session, &buffer);
    assert_ready(&probe);

    attach_colour(&mut f, client, &surface, GREEN);
    f.client(client).window(&surface).commit();
    f.double_roundtrip(client);
    let (_second, probe) = capture.frame(&mut f, &session, &buffer);

    assert_ready(&probe);
    assert_eq!(first_pixel(&buffer), GREEN_BYTES);
}

#[test]
fn a_suspended_window_gives_its_last_frame() {
    let (mut f, client, _, id, capture, session) = set_up_red();

    f.niri_state()
        .run_ipc_action(Action::SetWindowSuspended {
            id,
            suspended: true,
        })
        .unwrap();
    f.double_roundtrip(client);

    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

    assert_ready(&probe);
    assert_eq!(first_pixel(&buffer), RED_BYTES);
}

#[test]
fn a_pending_frame_is_served_at_the_minimize() {
    let mut p = set_up_pending(Config::default());

    p.f.niri_state()
        .run_ipc_action(Action::MinimizeWindow {
            id: Some(p.id),
            transition: None,
        })
        .unwrap();
    p.f.double_roundtrip(p.client);

    assert!(!p.session_probe.lock().unwrap().stopped);
    assert_ready(&p.frame_probe);
    assert_eq!(first_pixel(&p.buffer), RED_BYTES);
    assert_eq!(p.f.niri().image_copy_sessions.len(), 1);
}

#[test]
fn a_rule_that_starts_to_match_stops_the_session() {
    let mut p = set_up_pending(secret_rule());

    let window = p.f.client(p.client).window(&p.surface);
    window.set_title("secret");
    window.commit();
    p.f.double_roundtrip(p.client);

    assert_stopped(&mut p);
}

#[test]
fn locking_stops_the_session() {
    let mut p = set_up_pending(Config::default());

    p.capture.lock_session(&mut p.f);

    assert_stopped(&mut p);
}

#[test]
fn unmapping_stops_the_session() {
    let mut p = set_up_pending(Config::default());

    let window = p.f.client(p.client).window(&p.surface);
    window.attach_null();
    window.commit();
    p.f.double_roundtrip(p.client);

    assert_stopped(&mut p);
}

#[test]
fn removing_the_last_output_stops_the_session() {
    let mut p = set_up_pending(Config::default());

    let output = p.f.niri_output(1);
    p.f.niri().remove_output(&output);
    p.f.double_roundtrip(p.client);

    assert_stopped(&mut p);
}

#[test]
fn a_title_blocked_a_moment_ago_yields_no_pixels() {
    let (mut f, client, surface, id, capture, _, _) = set_up_red_with(secret_rule());
    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);

    // The new title and the whole capture go to niri in one flush.
    f.client(client).window(&surface).set_title("secret");
    let (session, session_probe) = capture.create_session(&mut f, id);
    let (_frame, frame_probe) = capture.request_frame(&mut f, &session, &buffer);
    f.double_roundtrip(client);

    assert_refused(&session_probe);
    assert!(!frame_probe.lock().unwrap().ready);
    assert_untouched(&buffer);
}

#[test]
fn a_flagged_rule_refuses_a_new_session() {
    let (mut f, _, _, id, capture, _, _) = set_up_red_with(flagged_rule());

    flag_the_window(&mut f);
    let probe = capture.session(&mut f, id);

    assert_refused(&probe);
}

#[test]
fn a_flagged_rule_stops_a_frame() {
    let (mut f, _, _, _, capture, session, session_probe) = set_up_red_with(flagged_rule());
    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);

    flag_the_window(&mut f);
    let (_frame, frame_probe) = capture.frame(&mut f, &session, &buffer);

    assert!(session_probe.lock().unwrap().stopped);
    assert_failed(&frame_probe, FailureReason::Stopped);
    assert_untouched(&buffer);
}

/// The minimize itself unfocuses the window: its waiting frame is judged by the rules after it.
#[test]
fn a_minimize_that_makes_a_rule_match_stops_the_waiting_frame() {
    let config = Config::parse_mem(
        r#"
        window-rule {
            match is-focused=false
            block-out-from "screen-capture"
        }
        "#,
    )
    .unwrap();
    let mut p = set_up_pending(config);

    minimize(&mut p.f, p.client, p.id);

    assert_stopped(&mut p);
}

/// Upstream flags a window as a cast target once a capture of it asks for a second frame.
#[test]
fn a_flagged_rule_stops_a_capture_once_it_is_a_cast() {
    let (mut f, _, _, _, capture, session, session_probe) = set_up_red_with(flagged_rule());
    // One frame is a screenshot, not a cast.
    assert_red_frame(&mut f, &capture, &session);

    let buffer = red_buffer(&mut f, &capture);
    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

    assert_failed(&probe, FailureReason::Stopped);
    assert!(session_probe.lock().unwrap().stopped);
    assert_untouched(&buffer);
    assert_eq!(f.niri().image_copy_sessions.len(), 0);
}

#[test]
fn destroying_the_session_or_the_client_with_a_pending_frame_cleans_up() {
    let mut p = set_up_pending(Config::default());
    assert_eq!(p.f.niri().image_copy_sessions.len(), 1);

    p.session.destroy();
    p.f.double_roundtrip(p.client);
    assert_eq!(p.f.niri().image_copy_sessions.len(), 0);

    // A second client leaves without destroying anything.
    let other = p.f.add_client();
    let capture = Capture::new(&mut p.f, other);
    let (session, _) = capture.open(&mut p.f, p.id);
    let buffer = capture.shm_buffer(&mut p.f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_, first) = capture.frame(&mut p.f, &session, &buffer);
    assert_ready(&first);
    let (_, second) = capture.frame(&mut p.f, &session, &buffer);
    assert_waiting(&second);
    assert_eq!(p.f.niri().image_copy_sessions.len(), 1);

    disconnect(&mut p.f, other);
    assert_eq!(p.f.niri().image_copy_sessions.len(), 0);

    // The window's next commit finds nothing left to serve.
    p.f.client(p.client).window(&p.surface).commit();
    p.f.double_roundtrip(p.client);
}

/// A rendering fixture without a rule, a client and its capture registry.
fn set_up_rendering() -> (Fixture, ClientId) {
    let mut f = Fixture::with_config(Config::default());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    (f, client)
}

fn map_red_window(f: &mut Fixture, client: ClientId, title: &str) -> (WlSurface, u64) {
    let (surface, id) = map_window(f, client, Some(title));
    attach_colour(f, client, &surface, RED);
    f.client(client).window(&surface).commit();
    f.double_roundtrip(client);
    (surface, id)
}

fn act(f: &mut Fixture, client: ClientId, action: Action) {
    f.niri_state().run_ipc_action(action);
    f.double_roundtrip(client);
}

fn minimize(f: &mut Fixture, client: ClientId, id: u64) {
    let action = Action::MinimizeWindow {
        id: Some(id),
        transition: None,
    };
    act(f, client, action);
}

/// Restores `id` and, before niri refreshes, opens a session on it and asks for a frame; then
/// checks that no pixel came out.
fn assert_restored_and_refused(f: &mut Fixture, client: ClientId, capture: &Capture, id: u64) {
    f.niri_state()
        .run_ipc_action(Action::RestoreWindow {
            id,
            transition: None,
        })
        .unwrap();
    let buffer = capture.shm_buffer(f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (session, session_probe) = capture.create_session(f, id);
    let (_frame, frame_probe) = capture.request_frame(f, &session, &buffer);
    f.double_roundtrip(client);

    assert_refused(&session_probe);
    assert!(!frame_probe.lock().unwrap().ready);
    assert_untouched(&buffer);
}

/// Two windows in one column, the second active; returns the first, non-active one.
fn map_two_in_a_column(f: &mut Fixture, client: ClientId) -> u64 {
    let (_, first) = map_red_window(f, client, "secret");
    map_red_window(f, client, "plain");
    act(f, client, Action::ConsumeOrExpelWindowLeft { id: None });
    first
}

#[test]
fn a_title_changed_while_minimized_is_judged_by_the_reloaded_rules() {
    let (mut f, client) = set_up_rendering();
    let (surface, id) = map_red_window(&mut f, client, "plain");
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);

    let window = f.client(client).window(&surface);
    window.set_title("secret");
    window.commit();
    f.double_roundtrip(client);
    f.niri_state().reload_config(Ok(secret_rule()));
    f.double_roundtrip(client);

    assert_restored_and_refused(&mut f, client, &capture, id);
}

#[test]
fn a_minimized_inactive_tile_is_judged_by_the_reloaded_rules() {
    let (mut f, client) = set_up_rendering();
    let id = map_two_in_a_column(&mut f, client);
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);

    f.niri_state().reload_config(Ok(secret_rule()));
    f.double_roundtrip(client);

    assert_restored_and_refused(&mut f, client, &capture, id);
}

#[test]
fn a_minimized_inactive_tile_is_judged_by_the_rules_after_startup() {
    let config = Config::parse_mem(
        r#"
        window-rule {
            match at-startup=false
            block-out-from "screencast"
        }
        "#,
    )
    .unwrap();
    let mut f = Fixture::with_config(config);
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    f.niri().is_at_startup = true;
    let id = map_two_in_a_column(&mut f, client);
    let capture = Capture::new(&mut f, client);
    assert_accepted(&capture.session(&mut f, id));
    minimize(&mut f, client, id);

    // What the startup timeout does.
    f.niri().is_at_startup = false;
    f.niri().recompute_window_rules();
    f.double_roundtrip(client);

    assert_restored_and_refused(&mut f, client, &capture, id);
}

#[test]
fn a_restored_parent_is_judged_by_the_reloaded_rules() {
    let (mut f, client) = set_up_rendering();
    let (parent_surface, parent) = map_red_window(&mut f, client, "secret");
    let (_, child) = map_window_with_parent(&mut f, client, None, Some(&parent_surface));
    act(
        &mut f,
        client,
        Action::MoveWindowToTiling { id: Some(child) },
    );
    act(&mut f, client, Action::FocusWindow { id: child });
    act(
        &mut f,
        client,
        Action::ConsumeOrExpelWindowLeft { id: Some(child) },
    );
    let capture = Capture::new(&mut f, client);

    // Minimizes the parent and its child.
    minimize(&mut f, client, parent);
    f.niri_state().reload_config(Ok(secret_rule()));
    f.double_roundtrip(client);
    act(
        &mut f,
        client,
        Action::RestoreWindow {
            id: parent,
            transition: None,
        },
    );
    f.double_roundtrip(client);

    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (session, session_probe) = capture.open(&mut f, parent);
    let (_frame, frame_probe) = capture.frame(&mut f, &session, &buffer);

    assert_refused(&session_probe);
    assert!(!frame_probe.lock().unwrap().ready);
    assert_untouched(&buffer);
}

fn restore(f: &mut Fixture, client: ClientId, id: u64) {
    let action = Action::RestoreWindow {
        id,
        transition: None,
    };
    act(f, client, action);
}

fn red_buffer(f: &mut Fixture, capture: &Capture) -> ShmBuffer {
    capture.shm_buffer(f, 100, 100, 400, 0, wl_shm::Format::Argb8888)
}

/// Asks for a frame into a fresh buffer and checks that it came out red, without a commit.
fn assert_red_frame(f: &mut Fixture, capture: &Capture, session: &ExtImageCopyCaptureSessionV1) {
    let buffer = red_buffer(f, capture);
    let (_frame, probe) = capture.frame(f, session, &buffer);
    assert_ready(&probe);
    assert_eq!(first_pixel(&buffer), RED_BYTES);
}

/// Asks for a frame into a fresh buffer and checks that it ended the session without a pixel.
fn assert_stopped_frame(
    f: &mut Fixture,
    capture: &Capture,
    session: &ExtImageCopyCaptureSessionV1,
    session_probe: &Mutex<Probe>,
) {
    let buffer = red_buffer(f, capture);
    let (_frame, probe) = capture.frame(f, session, &buffer);
    assert_failed(&probe, FailureReason::Stopped);
    assert!(session_probe.lock().unwrap().stopped);
    assert_untouched(&buffer);
    assert_eq!(f.niri().image_copy_sessions.len(), 0);
}

#[test]
fn a_minimized_window_is_captured_once() {
    let (mut f, client) = set_up_rendering();
    let (_, id) = map_red_window(&mut f, client, "plain");
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);

    let (session, session_probe) = capture.open(&mut f, id);
    assert_accepted(&session_probe);

    assert_red_frame(&mut f, &capture, &session);
    assert_stopped_frame(&mut f, &capture, &session, &session_probe);
}

#[test]
fn a_session_served_while_visible_gets_one_more_picture_minimized() {
    let (mut f, client, _, id, capture, session, session_probe) =
        set_up_red_with(Config::default());
    assert_red_frame(&mut f, &capture, &session);

    minimize(&mut f, client, id);

    assert_red_frame(&mut f, &capture, &session);
    assert_stopped_frame(&mut f, &capture, &session, &session_probe);
}

#[test]
fn a_restored_window_returns_to_the_normal_pacing() {
    let (mut f, client, surface, id, capture, session) = set_up_red();
    minimize(&mut f, client, id);
    assert_red_frame(&mut f, &capture, &session);

    restore(&mut f, client, id);

    let buffer = red_buffer(&mut f, &capture);
    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);
    f.double_roundtrip(client);
    assert_waiting(&probe);

    attach_colour(&mut f, client, &surface, GREEN);
    f.client(client).window(&surface).commit();
    f.double_roundtrip(client);

    assert_ready(&probe);
    assert_eq!(first_pixel(&buffer), GREEN_BYTES);
}

#[test]
fn a_second_minimize_gives_a_second_picture() {
    let (mut f, client, _, id, capture, session) = set_up_red();
    minimize(&mut f, client, id);
    assert_red_frame(&mut f, &capture, &session);

    restore(&mut f, client, id);
    minimize(&mut f, client, id);

    assert_red_frame(&mut f, &capture, &session);
}

#[test]
fn a_second_minimize_with_no_refresh_between_gives_a_second_picture() {
    let (mut f, client, _, id, capture, session) = set_up_red();
    minimize(&mut f, client, id);
    assert_red_frame(&mut f, &capture, &session);

    // Both in one dispatch: no refresh sees the window restored.
    let state = f.niri_state();
    state.run_ipc_action(Action::RestoreWindow {
        id,
        transition: None,
    });
    state.run_ipc_action(Action::MinimizeWindow {
        id: Some(id),
        transition: None,
    });
    f.double_roundtrip(client);

    assert_red_frame(&mut f, &capture, &session);
}

#[test]
fn a_wrong_buffer_for_a_minimized_window_can_be_retried() {
    let (mut f, client) = set_up_rendering();
    let (_, id) = map_red_window(&mut f, client, "plain");
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);
    let (session, session_probe) = capture.open(&mut f, id);
    assert_accepted(&session_probe);

    let wrong = capture.shm_buffer(&mut f, 99, 100, 396, 0, wl_shm::Format::Argb8888);
    let (_frame, probe) = capture.frame(&mut f, &session, &wrong);
    assert_failed(&probe, FailureReason::BufferConstraints);
    assert_untouched(&wrong);

    assert_red_frame(&mut f, &capture, &session);
    assert!(!session_probe.lock().unwrap().stopped);
}

#[test]
fn a_blocked_window_stays_refused_when_minimized() {
    let config = Config::parse_mem(
        r#"
        window-rule {
            match title="secret"
            block-out-from "screencast"
        }
        window-rule {
            match title="vault"
            block-out-from "screen-capture"
        }
        "#,
    )
    .unwrap();
    let (mut f, client) = set_up_with(config);
    let (_, secret) = map_window(&mut f, client, Some("secret"));
    let (_, vault) = map_window(&mut f, client, Some("vault"));
    let (_, plain) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);

    for id in [secret, vault, plain] {
        minimize(&mut f, client, id);
    }

    assert_refused(&capture.session(&mut f, secret));
    assert_refused(&capture.session(&mut f, vault));
    assert_accepted(&capture.session(&mut f, plain));
}

#[test]
fn a_title_that_becomes_blocked_while_minimized_stops_and_refuses() {
    let mut f = Fixture::with_config(secret_rule());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    let (surface, id) = map_red_window(&mut f, client, "plain");
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);
    let (session, session_probe) = capture.open(&mut f, id);
    assert_accepted(&session_probe);
    assert_red_frame(&mut f, &capture, &session);

    let window = f.client(client).window(&surface);
    window.set_title("secret");
    window.commit();
    f.double_roundtrip(client);

    assert!(session_probe.lock().unwrap().stopped);
    assert_eq!(f.niri().image_copy_sessions.len(), 0);

    let buffer = red_buffer(&mut f, &capture);
    let (session, session_probe) = capture.open(&mut f, id);
    let (_frame, frame_probe) = capture.frame(&mut f, &session, &buffer);
    assert_refused(&session_probe);
    assert!(!frame_probe.lock().unwrap().ready);
    assert_untouched(&buffer);
}

#[test]
fn a_locked_session_refuses_a_minimized_window() {
    let (mut f, client) = set_up();
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);
    let probe = capture.session(&mut f, id);
    assert_accepted(&probe);

    capture.lock_session(&mut f);

    assert!(probe.lock().unwrap().stopped);
    assert_refused(&capture.session(&mut f, id));
}

#[test]
fn a_minimized_window_that_closes_is_refused() {
    let (mut f, client) = set_up_rendering();
    let (surface, id) = map_red_window(&mut f, client, "plain");
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);
    let (session, session_probe) = capture.open(&mut f, id);
    assert_accepted(&session_probe);
    assert_red_frame(&mut f, &capture, &session);

    let window = f.client(client).window(&surface);
    window.attach_null();
    window.commit();
    f.double_roundtrip(client);

    assert!(session_probe.lock().unwrap().stopped);
    let handle = capture.handle(id);
    assert!(toplevel(&handle, |t| t.closed));
    assert_eq!(f.niri().image_copy_sessions.len(), 0);
    assert_refused(&capture.session(&mut f, id));
}

#[test]
fn a_minimized_window_is_captured_without_any_output() {
    let (mut f, client) = set_up_rendering();
    let (_, id) = map_red_window(&mut f, client, "plain");
    let capture = Capture::new(&mut f, client);
    minimize(&mut f, client, id);

    let output = f.niri_output(1);
    f.niri().remove_output(&output);
    f.double_roundtrip(client);

    let (session, session_probe) = capture.open(&mut f, id);
    assert_accepted(&session_probe);
    assert_eq!(session_probe.lock().unwrap().size, Some((100, 100)));
    assert_red_frame(&mut f, &capture, &session);
}

#[test]
fn a_minimized_window_keeps_the_scale_it_left_with() {
    let (mut f, client, _, id, capture, _, _) = set_up_red_with(scale_2());
    minimize(&mut f, client, id);

    let (session, session_probe) = capture.open(&mut f, id);

    assert_accepted(&session_probe);
    assert_eq!(session_probe.lock().unwrap().size, Some((200, 200)));
    assert_served_at_scale_2(&mut f, &capture, &session);
}

#[test]
fn a_minimized_child_is_captured_with_its_parent() {
    let (mut f, client) = set_up_rendering();
    let (parent_surface, parent) = map_red_window(&mut f, client, "plain");
    let (_, child) = map_window_with_parent(&mut f, client, None, Some(&parent_surface));
    let capture = Capture::new(&mut f, client);

    // Minimizes the parent and its child.
    minimize(&mut f, client, parent);

    let (session, session_probe) = capture.open(&mut f, child);
    assert_accepted(&session_probe);
    let buffer = red_buffer(&mut f, &capture);
    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);
    assert_ready(&probe);
}

fn scale_2() -> Config {
    Config::parse_mem(r#"output "headless-1" { scale 2.0; }"#).unwrap()
}

/// A buffer of the new size, asked for right after the constraints changed, is served without a
/// commit: the client has no picture of that size yet.
fn assert_served_at_scale_2(
    f: &mut Fixture,
    capture: &Capture,
    session: &ExtImageCopyCaptureSessionV1,
) {
    let buffer = capture.shm_buffer(f, 200, 200, 800, 0, wl_shm::Format::Argb8888);
    let (_frame, probe) = capture.frame(f, session, &buffer);

    assert_ready(&probe);
    assert_eq!(first_pixel(&buffer), RED_BYTES);
}

#[test]
fn a_frame_after_a_scale_change_gets_new_constraints() {
    let (mut f, client, _, _, capture, session, session_probe) = set_up_red_with(Config::default());
    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_, first) = capture.frame(&mut f, &session, &buffer);
    assert_ready(&first);

    f.niri_state().reload_config(Ok(scale_2()));
    f.double_roundtrip(client);
    let second_buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_, second) = capture.frame(&mut f, &session, &second_buffer);

    assert_failed(&second, FailureReason::BufferConstraints);
    assert_untouched(&second_buffer);
    {
        let probe = session_probe.lock().unwrap();
        assert_eq!(probe.size, Some((200, 200)));
        assert_eq!(probe.done, 2);
        assert!(!probe.stopped);
    }
    assert_served_at_scale_2(&mut f, &capture, &session);
}

#[test]
fn a_pending_frame_fails_when_the_scale_changes() {
    let mut p = set_up_pending(Config::default());

    p.f.niri_state().reload_config(Ok(scale_2()));
    p.f.double_roundtrip(p.client);

    assert_failed(&p.frame_probe, FailureReason::BufferConstraints);
    assert_untouched(&p.buffer);
    {
        let probe = p.session_probe.lock().unwrap();
        assert_eq!(probe.size, Some((200, 200)));
        assert_eq!(probe.done, 2);
        assert!(!probe.stopped);
    }
    assert_served_at_scale_2(&mut p.f, &p.capture, &p.session);
}

#[test]
fn a_frame_keeps_the_window_s_orientation() {
    let (mut f, client, surface, _, capture, session) = set_up_red();

    // A green rectangle in the top-left corner, wider than tall, so that flipping, mirroring and
    // transposing all show.
    let picture = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let mut pattern = Vec::with_capacity(400 * 100);
    for y in 0..100 {
        for x in 0..100 {
            let pixel = if x < 60 && y < 30 {
                GREEN_BYTES
            } else {
                RED_BYTES
            };
            pattern.extend_from_slice(&pixel);
        }
    }
    picture.write(&pattern);
    let window = f.client(client).window(&surface);
    window.surface.attach(Some(&picture.buffer), 0, 0);
    window.surface.damage_buffer(0, 0, 100, 100);
    window.commit();
    f.double_roundtrip(client);

    let buffer = capture.shm_buffer(&mut f, 100, 100, 400, 0, wl_shm::Format::Argb8888);
    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

    assert_ready(&probe);
    let bytes = buffer.bytes();
    let pixel =
        |x: usize, y: usize| -> [u8; 4] { bytes[y * 400 + x * 4..][..4].try_into().unwrap() };
    for (x, y, expected) in [
        (0, 0, GREEN_BYTES),
        (59, 29, GREEN_BYTES),
        (29, 59, RED_BYTES),
        (60, 30, RED_BYTES),
        (99, 0, RED_BYTES),
        (0, 99, RED_BYTES),
        (99, 99, RED_BYTES),
    ] {
        assert_eq!(pixel(x, y), expected, "pixel ({x}, {y})");
    }
}

#[test]
fn a_locking_session_refuses_capture() {
    let (mut f, client) = set_up();
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);
    assert_accepted(&capture.session(&mut f, id));

    // No lock surface: niri waits for them, the lock is not confirmed yet.
    capture.lock_session(&mut f);
    assert!(matches!(
        f.niri().lock_state,
        LockState::WaitingForSurfaces { .. }
    ));

    assert_refused(&capture.session(&mut f, id));
}

#[test]
fn a_window_on_a_hidden_workspace_is_captured() {
    let (mut f, client) = set_up_rendering();
    let (_, id) = map_red_window(&mut f, client, "plain");
    act(&mut f, client, Action::FocusWorkspaceDown {});
    let active = f.niri().layout.active_workspace().unwrap();
    assert!(!active.windows().any(|m| m.id().get() == id));
    let capture = Capture::new(&mut f, client);

    let (session, session_probe) = capture.open(&mut f, id);

    assert_accepted(&session_probe);
    assert_red_frame(&mut f, &capture, &session);
    assert!(!session_probe.lock().unwrap().stopped);
}

#[test]
fn a_window_minimized_mid_session_gets_one_picture_then_stops() {
    let (mut f, client, _, id, capture, session, session_probe) =
        set_up_red_with(Config::default());

    minimize(&mut f, client, id);
    assert!(!session_probe.lock().unwrap().stopped);

    assert_red_frame(&mut f, &capture, &session);
    assert_stopped_frame(&mut f, &capture, &session, &session_probe);
}

#[test]
fn a_frame_while_locked_fails() {
    let (mut f, _, _, _, capture, session, session_probe) = set_up_red_with(Config::default());
    capture.lock_session(&mut f);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !f.niri().is_locked() {
        assert!(
            std::time::Instant::now() < deadline,
            "the session never locked"
        );
        f.state.server.dispatch();
    }
    assert!(matches!(f.niri().lock_state, LockState::Locked(_)));

    let buffer = red_buffer(&mut f, &capture);
    let (_frame, probe) = capture.frame(&mut f, &session, &buffer);

    let probe = probe.lock().unwrap();
    assert!(!probe.ready, "the frame is ready: {probe:?}");
    assert!(probe.failed.is_some() || session_probe.lock().unwrap().stopped);
    assert_untouched(&buffer);
}

impl Dispatch<WlRegistry, Arc<CaptureData>> for State {
    fn event(
        _state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        data: &Arc<CaptureData>,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };

        let mut bound = data.0.lock().unwrap();
        if interface == ExtForeignToplevelListV1::interface().name {
            let _: ExtForeignToplevelListV1 = registry.bind(name, 1, qh, data.clone());
        } else if interface == SOURCE_MANAGER {
            bound.source_manager = Some(registry.bind(name, 1, qh, ()));
        } else if interface == COPY_MANAGER {
            bound.copy_manager = Some(registry.bind(name, 1, qh, ()));
        } else if interface == ExtSessionLockManagerV1::interface().name {
            bound.lock_manager = Some(registry.bind(name, 1, qh, ()));
        } else if interface == WlShm::interface().name {
            bound.shm = Some(registry.bind(name, 1, qh, ()));
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, Arc<CaptureData>> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        data: &Arc<CaptureData>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            data.0.lock().unwrap().toplevels.push(toplevel);
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, Arc::default()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, Arc<HandleData>> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        data: &Arc<HandleData>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mut toplevel = data.0.lock().unwrap();
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                toplevel.identifier = identifier;
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => toplevel.closed = true,
            _ => (),
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, Arc<Mutex<Probe>>> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        data: &Arc<Mutex<Probe>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;

        let mut probe = data.lock().unwrap();
        match event {
            Event::BufferSize { width, height } => probe.size = Some((width, height)),
            Event::ShmFormat { format } => probe.formats.push(format.into_result().unwrap()),
            Event::Done => probe.done += 1,
            Event::Stopped => probe.stopped = true,
            _ => panic!("unexpected session event: {event:?}"),
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, Arc<Mutex<FrameProbe>>> for State {
    fn event(
        _state: &mut Self,
        proxy: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        data: &Arc<Mutex<FrameProbe>>,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;

        // A finished frame is destroyed at once, as the protocol asks before the next one.
        if matches!(event, Event::Ready | Event::Failed { .. }) {
            proxy.destroy();
        }

        let mut probe = data.lock().unwrap();
        match event {
            Event::Damage {
                x,
                y,
                width,
                height,
            } => probe.damage.push((x, y, width, height)),
            Event::Ready => probe.ready = true,
            Event::Failed { reason } => probe.failed = Some(reason.into_result().unwrap()),
            Event::Transform { .. } | Event::PresentationTime { .. } => (),
            _ => panic!("unexpected frame event: {event:?}"),
        }
    }
}

delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WlShmPool);
