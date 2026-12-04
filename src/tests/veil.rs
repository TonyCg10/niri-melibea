//! The session veil in the compositor: the IPC actions, the black element on every output, and
//! the wake that waits for every output to flip.
//!
//! The veil reads `Niri::clock` unadjusted. A dispatch clears that clock, so each test sets the
//! time again after one, as offsets from the real time it started at.

use std::time::Duration;

use niri_config::Config;
use niri_ipc::{Action, Request};

use super::*;
use crate::niri::{Niri, OutputRenderElements};
use crate::render_helpers::{RenderCtx, RenderTarget};
use crate::ui::veil::VeilPhase;

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Two outputs and a renderer; the veil starts clear (the test server lifts the startup veil).
fn fixture() -> (Fixture, Duration) {
    let mut f = Fixture::with_config(Config::default());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));
    let base = f.niri().clock.now_unadjusted();
    (f, base)
}

fn set_time(niri: &mut Niri, time: Duration) {
    niri.clock.set_unadjusted(time);
}

/// Sets the time and lets the veil move on to it.
fn advance_to(f: &mut Fixture, time: Duration) {
    set_time(f.niri(), time);
    f.niri().advance_animations();
}

/// The colour and logical size of the first (topmost) element rendered on output `n`, if it is a
/// solid colour.
fn top_solid(f: &mut Fixture, n: u8) -> Option<([f32; 4], (f64, f64))> {
    let output = f.niri_output(n);
    let state = f.niri_state();
    let niri = &state.niri;
    let elements = state
        .backend
        .with_primary_renderer(|renderer| {
            let ctx = RenderCtx {
                renderer,
                target: RenderTarget::Output,
                xray: None,
            };
            niri.render_to_vec(ctx, &output, false)
        })
        .unwrap();
    match elements.first()? {
        OutputRenderElements::SolidColor(elem) => {
            let c = elem.color();
            let size = elem.geo().size;
            Some(([c.r(), c.g(), c.b(), c.a()], (size.w, size.h)))
        }
        _ => None,
    }
}

const BLACK: [f32; 4] = [0., 0., 0., 1.];

fn assert_black(f: &mut Fixture, n: u8, size: (f64, f64)) {
    assert_eq!(
        top_solid(f, n),
        Some((BLACK, size)),
        "output {n} does not start with an opaque black element"
    );
}

/// One turn of niri's own loop: timers, then refresh and redraw of queued outputs. The fixture's
/// `dispatch` only turns it when a client wrote something.
fn serve(f: &mut Fixture) {
    f.state.server.dispatch();
}

fn run(f: &mut Fixture, action: Action) {
    assert!(f.niri_state().run_ipc_action(action).is_none());
}

#[test]
fn veil_starts_clear_in_tests() {
    let (mut f, base) = fixture();
    assert_eq!(f.niri().veil.phase(), &VeilPhase::Clear);
    assert_eq!(f.niri().veil.alpha(base), 0.);
}

#[test]
fn veil_out_action_blacks_every_output() {
    let (mut f, base) = fixture();
    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingOut { .. }));

    // Half-way: black, but not opaque yet.
    set_time(f.niri(), base + ms(100));
    let (color, _) = top_solid(&mut f, 1).unwrap();
    assert!(color[3] > 0. && color[3] < 1., "alpha {}", color[3]);

    advance_to(&mut f, base + ms(350));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Black { .. }));
    assert_black(&mut f, 1, (1920., 1080.));
    assert_black(&mut f, 2, (1280., 720.));
}

#[test]
fn veil_draws_above_session_lock() {
    let (mut f, base) = fixture();
    let id = f.add_client();
    f.client(id).lock_session();
    f.roundtrip(id);

    // With no lock surfaces niri locks after its one-second deadline.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !f.niri().is_locked() {
        assert!(
            std::time::Instant::now() < deadline,
            "the session never locked"
        );
        serve(&mut f);
    }

    // Locked and clear: the lock's own background is on top.
    let (color, _) = top_solid(&mut f, 1).unwrap();
    assert_ne!(color, BLACK);

    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    advance_to(&mut f, base + ms(350));
    assert!(f.niri().is_locked());
    assert_black(&mut f, 1, (1920., 1080.));
    assert_black(&mut f, 2, (1280., 720.));
}

#[test]
fn veil_in_clears() {
    let (mut f, base) = fixture();
    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    advance_to(&mut f, base + ms(400));
    assert_black(&mut f, 1, (1920., 1080.));

    set_time(f.niri(), base + ms(1000));
    run(&mut f, Action::VeilIn {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingIn { .. }));

    advance_to(&mut f, base + ms(1500));
    assert_eq!(f.niri().veil.phase(), &VeilPhase::Clear);
    let top = top_solid(&mut f, 1);
    assert!(
        top.is_none_or(|(color, _)| color != BLACK),
        "the veil is still drawn: {top:?}"
    );
}

#[test]
fn veil_fade_keeps_outputs_redrawing() {
    let (mut f, base) = fixture();
    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    assert!(f.niri().veil.is_animating());
    serve(&mut f);
    for n in [1, 2] {
        let output = f.niri_output(n);
        assert!(
            f.niri().output_state[&output].unfinished_animations_remain,
            "output {n} stopped redrawing during the fade"
        );
    }
}

#[test]
fn ipc_parses_veil_actions() {
    let (mut f, base) = fixture();
    for (line, expected, at) in [
        (r#"{"Action":{"VeilOut":{}}}"#, Action::VeilOut {}, ms(0)),
        (r#"{"Action":{"VeilIn":{}}}"#, Action::VeilIn {}, ms(200)),
    ] {
        let Request::Action(action) = serde_json::from_str(line).unwrap() else {
            panic!("not an action: {line}");
        };
        assert_eq!(action, expected);
        set_time(f.niri(), base + at);
        run(&mut f, action);
    }
    // VeilOut, then VeilIn half-way through: fading back in.
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingIn { .. }));
}
