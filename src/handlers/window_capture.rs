//! Per-window capture: the protocol state, the rule that says which window may be captured, the
//! open capture sessions and the pacing of their frames.

use std::time::Instant;

use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::FailureReason;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::{Client, DisplayHandle};
use smithay::utils::{Physical, Rectangle, Scale, Size, Transform};
use smithay::wayland::image_capture_source::{ImageCaptureSource, ImageCaptureSourceHandler};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, Frame, FrameRef, ImageCopyCaptureHandler, ImageCopyCaptureState, Session,
    SessionRef,
};
use smithay::{delegate_image_capture_source, delegate_image_copy_capture};

use crate::delegate_toplevel_capture_source;
use crate::layout::{Layout, LayoutElement as _};
use crate::niri::{LockState, State};
use crate::protocols::toplevel_capture_source::{
    CaptureWindow, ToplevelCaptureSourceHandler, ToplevelCaptureSourceState,
};
use crate::render_helpers::window_capture::{render_window_to_shm, CaptureError};
use crate::utils::get_monotonic_time;
use crate::window::mapped::MappedId;
use crate::window::Mapped;

pub struct WindowCapture {
    pub copy: ImageCopyCaptureState,
    sessions: Vec<CaptureSession>,
}

/// A session niri accepted and has not seen destroyed.
struct CaptureSession {
    /// Dropping it stops the session and fails its frames with `stopped`.
    ///
    /// Declared before `pending` so that it drops first: a pending frame then ends `stopped`
    /// rather than `unknown`.
    session: Session,
    /// A requested frame waiting for the window to change.
    pending: Option<Frame>,
    window: MappedId,
    /// Whether a frame was ever served.
    served: bool,
    /// Whether the window committed since the last served frame.
    dirty: bool,
    /// The minimize whose picture this session had: the one it gets of that minimize. `None`
    /// when its last frame was of the visible window.
    minimized_served: Option<u64>,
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

    /// How many sessions are open.
    #[cfg(test)]
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }
}

/// A window that may be captured, with the size and scale of its picture.
struct Capturable<'a> {
    mapped: &'a Mapped,
    size: Size<i32, Physical>,
    scale: Scale<f64>,
    /// The serial of its minimize when the window is held minimized, where a session gets one
    /// picture of it.
    minimized: Option<u64>,
}

/// The one rule for what may be captured.
///
/// It takes the two parts of niri it reads, so that its callers can change the sessions while they
/// hold the window.
fn capturable_window<'a>(
    lock_state: &LockState,
    layout: &'a Layout<Mapped>,
    id: MappedId,
) -> Option<Capturable<'a>> {
    // A lock still waiting for its surfaces already refuses.
    if !matches!(lock_state, LockState::Unlocked) {
        return None;
    }

    // A minimized window is not among the layout's windows: it keeps the scale its tile last had,
    // with or without an output. A closed window is in neither place.
    let (mapped, scale, minimized) = match layout.windows().find(|(_, mapped)| mapped.id() == id) {
        Some((monitor, mapped)) => {
            let scale = monitor.map(|monitor| monitor.output().current_scale().fractional_scale());
            (mapped, scale, None)
        }
        None => {
            let (mapped, scale, serial) = layout
                .minimized_windows_with_scales()
                .find(|(mapped, ..)| mapped.id() == id)?;
            (mapped, Some(scale), Some(serial))
        }
    };

    // Either value blocks, also "screencast", which wlr-screencopy ignores.
    if mapped.rules().block_out_from.is_some() {
        return None;
    }

    // Without any output a visible window has no monitor.
    let scale = Scale::from(scale?);
    let size: Size<i32, Physical> = mapped.size().to_f64().to_physical_precise_round(scale);
    (size.w > 0 && size.h > 0).then_some(Capturable {
        mapped,
        size,
        scale,
        minimized,
    })
}

impl CaptureSession {
    /// Whether the session announced a size other than the window's picture has now.
    fn is_stale(&self, size: Size<i32, Physical>) -> bool {
        let announced = self.session.current_constraints().map(|c| c.size);
        announced != Some(Size::from((size.w, size.h)))
    }
}

fn constraints(size: Size<i32, Physical>) -> BufferConstraints {
    BufferConstraints {
        size: Size::from((size.w, size.h)),
        shm: vec![wl_shm::Format::Argb8888],
        dma: None,
    }
}

impl State {
    /// Stops every session whose window may no longer be captured. A waiting frame is served at
    /// once when its window was minimized, and gets new constraints when its window changed size
    /// without a commit, without waiting for its client to ask again. A session whose window is
    /// seen restored may have a picture of the next minimize.
    pub fn refresh_window_capture(&mut self) {
        let niri = &mut self.niri;
        if niri.window_capture.sessions.is_empty() {
            return;
        }

        // Dropping a session fails its pending frame with `stopped`.
        niri.window_capture.sessions.retain(|entry| {
            capturable_window(&niri.lock_state, &niri.layout, entry.window).is_some()
        });

        // A minimized window commits nothing its client waits for: its waiting frame is its one
        // picture. A size or scale change without a commit: serving sends the new constraints and
        // fails the waiting frame. Serving only removes the entry it serves, so go from the end.
        for index in (0..niri.window_capture.sessions.len()).rev() {
            let niri = &mut self.niri;
            let entry = &mut niri.window_capture.sessions[index];
            let Some(capturable) = capturable_window(&niri.lock_state, &niri.layout, entry.window)
            else {
                continue;
            };
            if capturable.minimized.is_none() {
                entry.minimized_served = None;
            }
            let serve = entry.pending.is_some()
                && (capturable.minimized.is_some() || entry.is_stale(capturable.size));
            if serve {
                self.serve_window_capture(index);
            }
        }
    }

    /// Marks the sessions on `window` dirty and serves their pending frames.
    pub fn window_capture_committed(&mut self, window: MappedId) {
        let sessions = &self.niri.window_capture.sessions;
        if sessions
            .iter()
            .any(|entry| entry.window == window && entry.pending.is_some())
        {
            // The rule must not judge by window rules still waiting for the next refresh.
            self.niri.refresh_window_rules();
        }

        for index in (0..self.niri.window_capture.sessions.len()).rev() {
            let entry = &mut self.niri.window_capture.sessions[index];
            if entry.window != window {
                continue;
            }
            entry.dirty = true;
            if entry.pending.is_some() {
                self.serve_window_capture(index);
            }
        }
    }

    /// Serves the pending frame of the session at `index`, or drops the session if its window may
    /// no longer be captured.
    fn serve_window_capture(&mut self, index: usize) {
        let niri = &mut self.niri;
        let window = niri.window_capture.sessions[index].window;
        let Some(Capturable {
            mapped,
            size,
            scale,
            minimized,
        }) = capturable_window(&niri.lock_state, &niri.layout, window)
        else {
            // Dropping the session fails its pending frame with `stopped`.
            niri.window_capture.sessions.remove(index);
            return;
        };

        let entry = &mut niri.window_capture.sessions[index];
        let Some(frame) = entry.pending.take() else {
            return;
        };

        if entry.is_stale(size) {
            entry.session.update_constraints(constraints(size));
            // The client has no picture of this size yet: its retry must not wait for a commit.
            entry.dirty = true;
            frame.fail(FailureReason::BufferConstraints);
            return;
        }

        let start = Instant::now();
        let buffer = frame.buffer();
        let result = self.backend.with_primary_renderer(|renderer| {
            render_window_to_shm(renderer, mapped, size, scale, &buffer)
        });

        match result {
            Some(Ok(())) => {
                let damage = Rectangle::from_size(Size::from((size.w, size.h)));
                frame.success(Transform::Normal, Some(vec![damage]), get_monotonic_time());

                entry.served = true;
                entry.dirty = false;
                entry.minimized_served = minimized;

                debug!(
                    "window capture frame for window {}: {}x{} in {} us",
                    window.get(),
                    size.w,
                    size.h,
                    start.elapsed().as_micros()
                );
            }
            Some(Err(CaptureError::Buffer)) => frame.fail(FailureReason::BufferConstraints),
            Some(Err(CaptureError::Render(err))) => {
                warn!("error rendering window capture: {err:?}");
                frame.fail(FailureReason::Unknown);
            }
            None => frame.fail(FailureReason::Unknown),
        }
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
        // The rule must not judge by window rules still waiting for the next refresh.
        self.niri.refresh_window_rules();
        let capturable = capturable_window(&self.niri.lock_state, &self.niri.layout, window)?;
        Some(constraints(capturable.size))
    }

    fn new_session(&mut self, session: Session) {
        // Only a source with a window gets constraints; dropping any other session stops it.
        let Some(&CaptureWindow(window)) = session.source().user_data().get() else {
            return;
        };

        self.niri.window_capture.sessions.push(CaptureSession {
            session,
            pending: None,
            window,
            served: false,
            dirty: false,
            minimized_served: None,
        });
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        // The rule must not judge by window rules still waiting for the next refresh.
        self.niri.refresh_window_rules();

        let niri = &mut self.niri;
        let sessions = &mut niri.window_capture.sessions;
        let Some(index) = sessions.iter().position(|entry| entry.session == *session) else {
            frame.fail(FailureReason::Stopped);
            return;
        };

        let window = sessions[index].window;
        let Some(Capturable {
            size, minimized, ..
        }) = capturable_window(&niri.lock_state, &niri.layout, window)
        else {
            // Drop the session while the frame is alive, so the frame ends `stopped`, not
            // `unknown`.
            sessions.remove(index);
            frame.fail(FailureReason::Stopped);
            return;
        };

        let entry = &mut sessions[index];
        if entry.pending.is_some() {
            frame.fail(FailureReason::Unknown);
            return;
        }

        if minimized.is_some() {
            if entry.minimized_served == minimized {
                // The session had its one picture of this minimize. Same order as above.
                sessions.remove(index);
                frame.fail(FailureReason::Stopped);
                return;
            }

            // A minimized window commits nothing its client waits for.
            entry.pending = Some(frame);
            self.serve_window_capture(index);
            return;
        }
        entry.minimized_served = None;

        // A size or scale change since the constraints is news to the client even without a
        // commit.
        let wait = entry.served && !entry.dirty && !entry.is_stale(size);
        entry.pending = Some(frame);
        if !wait {
            self.serve_window_capture(index);
        }
    }

    fn frame_aborted(&mut self, frame: FrameRef) {
        for entry in &mut self.niri.window_capture.sessions {
            if entry
                .pending
                .as_ref()
                .is_some_and(|pending| *pending == frame)
            {
                entry.pending = None;
            }
        }
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        let capture = &mut self.niri.window_capture;
        capture.sessions.retain(|entry| entry.session != session);
        capture.copy.cleanup();
    }
}
delegate_image_copy_capture!(State);
