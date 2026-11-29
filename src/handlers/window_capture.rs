//! Per-window capture: the protocol state, the rule that says which window may be captured, and the
//! open capture sessions.

use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::{Client, DisplayHandle};
use smithay::utils::{Physical, Scale, Size};
use smithay::wayland::image_capture_source::{ImageCaptureSource, ImageCaptureSourceHandler};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, Frame, ImageCopyCaptureHandler, ImageCopyCaptureState, Session, SessionRef,
};
use smithay::{delegate_image_capture_source, delegate_image_copy_capture};

use crate::delegate_toplevel_capture_source;
use crate::layout::LayoutElement as _;
use crate::niri::{LockState, State};
use crate::protocols::toplevel_capture_source::{
    CaptureWindow, ToplevelCaptureSourceHandler, ToplevelCaptureSourceState,
};
use crate::window::mapped::MappedId;

pub struct WindowCapture {
    pub copy: ImageCopyCaptureState,
    sessions: Vec<CaptureSession>,
}

/// A session niri accepted and has not seen destroyed.
struct CaptureSession {
    /// Dropping it stops the session.
    session: Session,
    window: MappedId,
}

impl WindowCapture {
    /// Creates the source and copy-capture globals for the clients `filter` lets through.
    pub fn new<F>(display: &DisplayHandle, filter: F) -> Self
    where
        F: Fn(&Client) -> bool + Clone + Send + Sync + 'static,
    {
        ToplevelCaptureSourceState::new::<State, _>(display, filter.clone());
        Self {
            copy: ImageCopyCaptureState::new_with_filter::<State, _>(display, filter),
            sessions: Vec::new(),
        }
    }
}

impl State {
    /// The one rule for what may be captured. For an allowed window, returns the size and scale of
    /// its picture.
    pub fn capturable_window(&self, id: MappedId) -> Option<(Size<i32, Physical>, Scale<f64>)> {
        // A lock still waiting for its surfaces already refuses.
        if !matches!(self.niri.lock_state, LockState::Unlocked) {
            return None;
        }

        // Closed and minimized windows are not among the layout's windows.
        let (monitor, mapped) = self
            .niri
            .layout
            .windows()
            .find(|(_, mapped)| mapped.id() == id)?;

        // Either value blocks, also "screencast", which wlr-screencopy ignores.
        if mapped.rules().block_out_from.is_some() {
            return None;
        }

        // Without any output there is no monitor.
        let scale = Scale::from(monitor?.output().current_scale().fractional_scale());
        let size: Size<i32, Physical> = mapped.size().to_f64().to_physical_precise_round(scale);
        (size.w > 0 && size.h > 0).then_some((size, scale))
    }
}

impl ToplevelCaptureSourceHandler for State {
    fn toplevel_window(&self, handle: &ExtForeignToplevelHandleV1) -> Option<MappedId> {
        self.niri.foreign_toplevel_state.identifier_of(handle)
    }
}
delegate_toplevel_capture_source!(State);

impl ImageCaptureSourceHandler for State {}
delegate_image_capture_source!(State);

impl ImageCopyCaptureHandler for State {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.niri.window_capture.copy
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let &CaptureWindow(window) = source.user_data().get()?;
        let (size, _) = self.capturable_window(window)?;
        Some(BufferConstraints {
            size: Size::from((size.w, size.h)),
            shm: vec![wl_shm::Format::Argb8888],
            dma: None,
        })
    }

    fn new_session(&mut self, session: Session) {
        // Only a source with a window gets constraints; dropping any other session stops it.
        let Some(&CaptureWindow(window)) = session.source().user_data().get() else {
            return;
        };

        let entry = CaptureSession { session, window };
        debug!("window capture session for window {}", entry.window.get());
        self.niri.window_capture.sessions.push(entry);
    }

    fn frame(&mut self, _session: &SessionRef, frame: Frame) {
        // No picture is served yet: dropping the frame fails it.
        drop(frame);
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        let capture = &mut self.niri.window_capture;
        capture.sessions.retain(|entry| entry.session != session);
        capture.copy.cleanup();
    }
}
delegate_image_copy_capture!(State);
