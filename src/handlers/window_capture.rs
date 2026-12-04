//! Melibea's window capture rules on upstream's ext-image-copy-capture: which windows may be
//! captured, and the one picture a session gets of each minimize of a window.

use std::cell::Cell;
use std::mem;

use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::utils::{Buffer as BufferCoords, Rectangle, Scale, Size, Transform};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, CaptureFailureReason, Frame, SessionRef,
};

use crate::handlers::image_copy_capture::{
    capture_dmabuf_constraints, source_mapped_id, ImageCopySession,
};
use crate::layout::LayoutElement as _;
use crate::niri::{LockState, Niri, State};
use crate::render_helpers::{RenderCtx, RenderTarget};
use crate::utils::get_monotonic_time;
use crate::window::mapped::MappedId;
use crate::window::Mapped;

/// A window that may be captured.
pub struct Capturable<'a> {
    pub mapped: &'a Mapped,
    /// For a minimized window: the scale its held tile last had and the serial of its minimize.
    pub minimized: Option<(Scale<f64>, u64)>,
}

/// The serial of the minimize a session had its picture of, kept on the session.
struct MinimizedServed(Cell<Option<u64>>);

fn minimized_served(session: &SessionRef) -> &Cell<Option<u64>> {
    session
        .user_data()
        .insert_if_missing(|| MinimizedServed(Cell::new(None)));
    &session.user_data().get::<MinimizedServed>().unwrap().0
}

impl Niri {
    /// The one rule for what may be captured.
    ///
    /// Nothing unless the session is unlocked: a lock still waiting for its surfaces already
    /// refuses. No window with a `block-out-from` rule of either value: upstream draws window
    /// captures for the screen-capture target, which "screencast" does not black out. A window in
    /// the layout needs a live output, on any workspace; a minimized one is captured at the scale
    /// its tile left with, with or without an output.
    pub fn capturable_window(&self, id: MappedId) -> Option<Capturable<'_>> {
        if !matches!(self.lock_state, LockState::Unlocked) {
            return None;
        }

        let (mapped, minimized) = match self.find_mapped_output_by_id(id) {
            Some((mapped, output)) => {
                let output = output?;
                if !self.output_state.contains_key(output) {
                    return None;
                }
                (mapped, None)
            }
            // Minimized windows, their descendants included, are not among the layout's windows.
            None => {
                let (mapped, scale, serial) = self
                    .layout
                    .minimized_windows_with_scales()
                    .find(|(mapped, ..)| mapped.id() == id)?;
                (mapped, Some((Scale::from(scale), serial)))
            }
        };

        if mapped.rules().block_out_from.is_some() {
            return None;
        }

        Some(Capturable { mapped, minimized })
    }

    /// Whether the window is held minimized, whatever the capture rule says of it.
    pub fn is_minimized_window(&self, id: MappedId) -> bool {
        self.layout
            .minimized_windows_with_scales()
            .any(|(mapped, ..)| mapped.id() == id)
    }
}

impl State {
    pub fn window_capture_allowed(&self, id: MappedId) -> bool {
        self.niri.capturable_window(id).is_some()
    }

    /// Constraints for a minimized window, at the scale its tile left with; `None` for any other
    /// window.
    pub fn minimized_window_capture_constraints(
        &mut self,
        id: MappedId,
    ) -> Option<BufferConstraints> {
        let Capturable {
            mapped,
            minimized: Some((scale, _)),
        } = self.niri.capturable_window(id)?
        else {
            return None;
        };
        let size = mapped.capture_bbox(scale).size;

        let render_node = self.backend.primary_render_node();
        self.backend
            .with_primary_renderer(|renderer| BufferConstraints {
                size: Size::from((size.w, size.h)),
                shm: vec![wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888],
                dma: capture_dmabuf_constraints(renderer, render_node, true),
            })
    }

    /// Melibea's part of a frame request.
    ///
    /// Gives the frame back for upstream's handler when the source is not a window or the window
    /// is visible. Otherwise answers it: `stopped`, with its session, for a window that may not be
    /// captured or whose minimize the session already had its picture of. A minimized window's
    /// frame waits for `refresh_window_captures()`, which judges it by the rules of this refresh:
    /// a minimize in the same dispatch has not changed them yet.
    pub fn window_capture_frame(&mut self, session: &SessionRef, frame: Frame) -> Option<Frame> {
        let Some(id) = source_mapped_id(&session.source()) else {
            return Some(frame);
        };

        // The rule must not judge by window rules still waiting for the next refresh.
        self.niri.refresh_window_rules();

        let Some(capturable) = self.niri.capturable_window(id) else {
            self.stop_window_capture(session, frame);
            return None;
        };
        let served = minimized_served(session);
        let Some((_, serial)) = capturable.minimized else {
            // Seen visible: the session may have a picture of the next minimize.
            served.set(None);
            return Some(frame);
        };
        if served.get() == Some(serial) {
            self.stop_window_capture(session, frame);
            return None;
        }

        match self
            .niri
            .image_copy_sessions
            .iter_mut()
            .find(|s| s.session == *session)
        {
            // Same as upstream: one frame in flight at a time.
            Some(s) if s.pending_frame.is_some() => frame.fail(CaptureFailureReason::Unknown),
            Some(s) => {
                s.pending_frame = Some(frame);
                s.frames_requested = s.frames_requested.saturating_add(1);
            }
            None => frame.fail(CaptureFailureReason::Unknown),
        }

        None
    }

    /// Judges every window session by the window rules just recomputed: stops those whose window
    /// may no longer be captured and serves a minimized window's waiting frame, the picture of
    /// this minimize. Runs in `State::refresh()` after `refresh_window_rules()`, since the same
    /// refresh can change what a rule matches (a minimize unfocuses the window).
    pub fn refresh_window_captures(&mut self) {
        if self.niri.image_copy_sessions.is_empty() {
            return;
        }

        let mut sessions = mem::take(&mut self.niri.image_copy_sessions);
        sessions.retain_mut(|s| {
            let Some(id) = source_mapped_id(&s.session.source()) else {
                return true;
            };
            // Dropping a session sends `stopped` and fails its waiting frame.
            let Some(capturable) = self.niri.capturable_window(id) else {
                return false;
            };
            let served = minimized_served(&s.session);
            let Some((_, serial)) = capturable.minimized else {
                served.set(None);
                return true;
            };

            if s.pending_frame.is_some() {
                if served.get() == Some(serial) {
                    return false;
                }
                self.serve_minimized_window_capture(s);
            }
            true
        });
        sessions.append(&mut self.niri.image_copy_sessions);
        self.niri.image_copy_sessions = sessions;

        self.niri.image_copy_capture_state.cleanup();
    }

    /// Fails the frame with `stopped` and stops its session.
    fn stop_window_capture(&mut self, session: &SessionRef, frame: Frame) {
        frame.fail(CaptureFailureReason::Stopped);
        // Dropping the session sends `stopped`.
        self.niri
            .image_copy_sessions
            .retain(|s| s.session != *session);
    }

    /// Renders a minimized window offscreen into the session's waiting frame, which must not be
    /// in `self.niri.image_copy_sessions` while this runs.
    fn serve_minimized_window_capture(&mut self, s: &mut ImageCopySession) {
        let Some(id) = source_mapped_id(&s.session.source()) else {
            return;
        };
        let Some(Capturable {
            mapped,
            minimized: Some((scale, serial)),
        }) = self.niri.capturable_window(id)
        else {
            return;
        };

        let size = mapped.capture_bbox(scale).size;
        let buffer_size = Size::<i32, BufferCoords>::from((size.w, size.h));
        let announced = s.session.current_constraints().map(|c| c.size);
        if announced != Some(buffer_size) {
            // Like upstream's refresh: fail the frame, then send the new constraints.
            if let Some(frame) = s.pending_frame.take() {
                frame.fail(CaptureFailureReason::BufferConstraints);
            }
            if let Some(constraints) = self.minimized_window_capture_constraints(id) {
                s.session.update_constraints(constraints);
            }
            return;
        }

        // The session has no earlier picture of this minimize: full damage.
        s.damage_tracker = OutputDamageTracker::new(size, scale, Transform::Normal);

        let niri = &self.niri;
        let served = self.backend.with_primary_renderer(|renderer| {
            let mut elements = Vec::new();
            let ctx = RenderCtx {
                renderer,
                target: RenderTarget::ScreenCapture,
                xray: None,
            };
            mapped.render_for_screen_cast(ctx, scale, &mut |elem| elements.push(elem));
            let (_, states) = s.damage_tracker.damage_output(1, &elements).unwrap();

            let damage = vec![Rectangle::from_size(buffer_size)];
            niri.capture_image_copy_frame(
                renderer,
                s,
                damage,
                Transform::Normal,
                buffer_size,
                &elements,
                states,
                get_monotonic_time(),
            )
        });

        match served {
            Some(true) => minimized_served(&s.session).set(Some(serial)),
            Some(false) => (),
            // No renderer.
            None => {
                if let Some(frame) = s.pending_frame.take() {
                    frame.fail(CaptureFailureReason::Unknown);
                }
            }
        }
    }
}
