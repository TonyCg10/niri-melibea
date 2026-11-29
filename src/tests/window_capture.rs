//! Window capture seen from a client: who sees the globals, which windows may be captured and what
//! a capture session announces.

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
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
    ExtImageCopyCaptureManagerV1, Options,
};
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    self, ExtImageCopyCaptureSessionV1,
};
use smithay::reexports::wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use smithay::reexports::wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_shm;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle};

use super::client::{ClientId, State};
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
        let handle = self.handle(id);
        let probe = Arc::new(Mutex::new(Probe::default()));

        let qh = f.client(self.client).qh.clone();
        {
            let bound = self.data.0.lock().unwrap();
            let sources = bound.source_manager.as_ref().expect("no source manager");
            let copies = bound.copy_manager.as_ref().expect("no copy manager");
            let source = sources.create_source(&handle, &qh, ());
            copies.create_session(&source, Options::empty(), &qh, probe.clone());
        }
        f.double_roundtrip(self.client);

        probe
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

fn toplevel<T>(handle: &ExtForeignToplevelHandleV1, read: impl FnOnce(&Toplevel) -> T) -> T {
    let data = handle.data::<Arc<HandleData>>().unwrap();
    read(&data.0.lock().unwrap())
}

fn set_up_with(config: Config) -> (Fixture, ClientId) {
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    let client = f.add_client();
    (f, client)
}

fn set_up() -> (Fixture, ClientId) {
    set_up_with(Config::default())
}

/// Maps a 100×100 window and returns its surface and the id niri gave it.
fn map_window(f: &mut Fixture, client: ClientId, title: Option<&str>) -> (WlSurface, u64) {
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    if let Some(title) = title {
        window.set_title(title);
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
    for client in [unrestricted, restricted] {
        assert!(versions(&mut f, client, OUTPUT_SOURCE_MANAGER).is_empty());
    }
}

#[test]
fn a_session_announces_the_window_s_size() {
    let (mut f, client) = set_up();
    let (_, id) = map_window(&mut f, client, None);
    let capture = Capture::new(&mut f, client);

    let probe = capture.session(&mut f, id);

    let probe = probe.lock().unwrap();
    assert_eq!(probe.size, Some((100, 100)));
    assert_eq!(probe.formats, [wl_shm::Format::Argb8888]);
    assert_eq!(probe.done, 1);
    assert!(!probe.stopped);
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
fn a_minimized_window_gets_a_stopped_session() {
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
    assert_refused(&capture.session(&mut f, id));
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

delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);
delegate_noop!(State: ExtSessionLockManagerV1);
delegate_noop!(State: ignore ExtSessionLockV1);
