//! The session veil in the compositor: the IPC actions, the black element on every output, and
//! the wake that waits for every output to flip.
//!
//! The veil reads `Niri::clock` unadjusted. A dispatch clears that clock, so each test sets the
//! time again after one, as offsets from the real time it started at.

use std::time::Duration;

use niri_config::Config;
use niri_ipc::{Action, Request};

use super::*;
use crate::niri::{Niri, OutputRenderElements, RedrawState};
use crate::render_helpers::{RenderCtx, RenderTarget};
use crate::ui::veil::VeilPhase;
use crate::utils::get_monotonic_time;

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

    // Locked and clear: once the crossfade from the desktop has run out, the lock's own
    // background is on top.
    advance_to(&mut f, get_monotonic_time() + ms(1000));
    f.niri().clock.clear();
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

// Wake and readiness.

fn ready_names(f: &mut Fixture) -> Vec<String> {
    match f.niri().veil.phase() {
        VeilPhase::Waiting { ready, .. } => {
            let mut names: Vec<_> = ready.iter().cloned().collect();
            names.sort();
            names
        }
        other => panic!("not waiting: {other:?}"),
    }
}

/// Blacks the veil out and lets it settle on black.
fn black(f: &mut Fixture) {
    let now = get_monotonic_time();
    set_time(f.niri(), now);
    f.niri().veil_out();
    advance_to(f, now + ms(350));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Black { .. }));
}

/// After a wake: no output is ready until it has rendered a frame; once all have and the margin
/// has passed, the veil fades in.
fn assert_waits_for_every_output(f: &mut Fixture) {
    assert!(ready_names(f).is_empty(), "ready before any frame");
    serve(f);
    assert_eq!(ready_names(f), ["headless-1", "headless-2"]);
    advance_to(f, get_monotonic_time() + ms(100));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Waiting { .. }));
    advance_to(f, get_monotonic_time() + ms(400));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingIn { .. }));
}

#[cfg(feature = "dbus")]
#[test]
fn prepare_for_sleep_true_fades_out() {
    use crate::dbus::freedesktop_login1::Login1ToNiri;

    let (mut f, base) = fixture();
    set_time(f.niri(), base);
    f.niri_state()
        .on_login1_msg(Login1ToNiri::PrepareForSleep(true));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingOut { .. }));

    // A second one (or the shell's VeilOut before it) does not restart the fade.
    set_time(f.niri(), base + ms(200));
    f.niri_state()
        .on_login1_msg(Login1ToNiri::PrepareForSleep(true));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingOut { start } if *start == base));
}

#[cfg(feature = "dbus")]
#[test]
fn resume_waits_for_flips() {
    use crate::dbus::freedesktop_login1::Login1ToNiri;

    let (mut f, _) = fixture();
    black(&mut f);
    set_time(f.niri(), get_monotonic_time());
    f.niri_state()
        .on_login1_msg(Login1ToNiri::PrepareForSleep(false));
    assert!(matches!(
        f.niri().veil.phase(),
        VeilPhase::Waiting { startup: false, .. }
    ));
    assert_waits_for_every_output(&mut f);
}

#[test]
fn idle_power_on_waits_for_every_output() {
    let (mut f, _) = fixture();
    serve(&mut f);
    {
        let state = f.niri_state();
        state.niri.deactivate_monitors(&mut state.backend);
    }
    assert_eq!(f.niri().veil.phase(), &VeilPhase::Clear);
    set_time(f.niri(), get_monotonic_time());
    {
        let state = f.niri_state();
        state.niri.activate_monitors(&mut state.backend);
    }
    assert_waits_for_every_output(&mut f);
}

#[test]
fn redraw_all_on_wake() {
    let (mut f, _) = fixture();
    black(&mut f);
    serve(&mut f);
    for n in [1, 2] {
        let output = f.niri_output(n);
        assert!(matches!(
            f.niri().output_state[&output].redraw_state,
            RedrawState::Idle
        ));
    }

    set_time(f.niri(), get_monotonic_time());
    f.niri().veil_wake();
    for n in [1, 2] {
        let output = f.niri_output(n);
        assert!(
            matches!(
                f.niri().output_state[&output].redraw_state,
                RedrawState::Queued
            ),
            "output {n} has no frame queued"
        );
    }
}

#[test]
fn unplugged_output_is_not_waited_for() {
    let (mut f, _) = fixture();
    black(&mut f);
    let now = get_monotonic_time();
    set_time(f.niri(), now);
    f.niri().veil_wake();
    let first = f.niri_output(1);
    f.niri().veil_output_ready(&first);

    advance_to(&mut f, now + ms(1000));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Waiting { .. }));

    let second = f.niri_output(2);
    f.niri().remove_output(&second);
    advance_to(&mut f, now + ms(1100));
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingIn { .. }));
}

#[test]
fn input_passes_while_waiting() {
    let (mut f, _) = fixture();
    let client = f.add_client();
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    let server_surface = f
        .niri()
        .layout
        .windows()
        .next()
        .unwrap()
        .1
        .toplevel()
        .wl_surface()
        .clone();
    f.niri_state().update_keyboard_focus();
    assert_eq!(f.niri().keyboard_focus.surface(), Some(&server_surface));

    black(&mut f);
    set_time(f.niri(), get_monotonic_time());
    f.niri().veil_wake();
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Waiting { .. }));

    // The veil holds no input: the key that woke the screen still goes to the focused window.
    f.niri_state().update_keyboard_focus();
    assert_eq!(f.niri().keyboard_focus.surface(), Some(&server_surface));
}

// Configuration.

fn fixture_with(text: &str) -> (Fixture, Duration) {
    let config = Config::parse_mem(text).unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    let base = f.niri().clock.now_unadjusted();
    (f, base)
}

#[test]
fn config_off_never_veils() {
    let (mut f, base) = fixture_with("veil { off; }");
    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    f.niri().veil_wake();
    assert_eq!(f.niri().veil.phase(), &VeilPhase::Clear);
}

#[test]
fn config_times_reach_the_veil() {
    let (mut f, _) = fixture_with(
        "veil { margin-ms 100; wait-timeout-ms 2000; black-cap-ms 4000; startup-cap-ms 500; }",
    );
    let c = f.niri().veil.config();
    assert!(c.enabled);
    assert_eq!(c.margin, ms(100));
    assert_eq!(c.wait_timeout, ms(2000));
    assert_eq!(c.black_cap, ms(4000));
    assert_eq!(c.startup_cap, ms(500));
    assert_eq!(c.out, ms(350));
    assert_eq!(c.into, ms(500));
}

#[test]
fn animations_off_cut_to_black() {
    let (mut f, base) = fixture_with("animations { off; }");
    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Black { .. }));
}

#[test]
fn reload_applies_the_veil_block() {
    let (mut f, base) = fixture_with("");
    set_time(f.niri(), base);
    run(&mut f, Action::VeilOut {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingOut { .. }));

    let config = Config::parse_mem("veil { off; }").unwrap();
    f.niri_state().reload_config(Ok(config));
    assert_eq!(f.niri().veil.phase(), &VeilPhase::Clear);
    assert!(!f.niri().veil.config().enabled);
}

// Startup and the veil's own timer.

/// Lets niri's event loop sleep until one of its sources fires, without the refresh that would
/// advance the veil on its own, until `done` holds or `limit` of real time has passed. Only a
/// timer can move the veil here. niri's one-second fallback timer starts with the fixture, so a
/// limit well under a second shows the veil's own timer at work.
fn wait_for_timers(
    f: &mut Fixture,
    limit: Duration,
    mut done: impl FnMut(&mut Fixture) -> bool,
) -> bool {
    let deadline = std::time::Instant::now() + limit;
    loop {
        if done(f) {
            return true;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        let server = &mut f.state.server;
        server
            .event_loop
            .dispatch(Some(left), &mut server.state)
            .unwrap();
    }
}

#[test]
fn a_session_off_a_tty_starts_clear() {
    let mut f = Fixture::new();
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Clear));
}

#[test]
fn startup_veil_waits_for_outputs_and_the_shell() {
    let mut f = Fixture::with_startup_veil(Config::default());
    f.add_output(1, (1920, 1080));
    assert!(f.niri().veil.is_startup_wait());
    assert!(f.niri().veil_timer.is_some(), "no timer armed at startup");

    serve(&mut f);
    let now = get_monotonic_time();
    advance_to(&mut f, now + ms(400));
    // The output flipped and the margin passed, but the shell has not spoken.
    assert!(f.niri().veil.is_startup_wait());

    set_time(f.niri(), now + ms(500));
    run(&mut f, Action::VeilIn {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::FadingIn { .. }));
}

#[test]
fn veil_timer_lifts_startup_without_any_flip() {
    // No output ever flips: only the veil's own timer can end the wait before niri's one-second
    // fallback.
    let config = Config::parse_mem("veil { wait-timeout-ms 50; }").unwrap();
    let mut f = Fixture::with_startup_veil(config);
    let lifted = wait_for_timers(&mut f, ms(600), |f| {
        !matches!(f.niri().veil.phase(), VeilPhase::Waiting { .. })
    });
    assert!(lifted, "the startup wait did not end on its timer");
}

#[test]
fn veil_timer_lifts_black_at_its_cap() {
    let config = Config::parse_mem("veil { black-cap-ms 50; }\nanimations { off; }").unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, (1920, 1080));
    run(&mut f, Action::VeilOut {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Black { .. }));
    assert!(f.niri().veil_timer.is_some());
    let lifted = wait_for_timers(&mut f, ms(600), |f| {
        f.niri().veil.phase() == &VeilPhase::Clear
    });
    assert!(lifted, "black outlived its cap");
}

#[test]
fn removing_an_output_rearms_the_timer() {
    let (mut f, _) = fixture();
    black(&mut f);
    let now = get_monotonic_time();
    set_time(f.niri(), now);
    f.niri().veil_wake();
    let first = f.niri_output(1);
    f.niri().veil_output_ready(&first);
    // Waiting for output 2: the deadline is the 6 s timeout.
    assert_eq!(
        f.niri()
            .veil
            .next_deadline(&["headless-1".into(), "headless-2".into()]),
        Some(now + ms(6000))
    );

    let second = f.niri_output(2);
    f.niri().remove_output(&second);
    // Now only the margin after output 1 is left, and the timer knows it.
    let lifted = wait_for_timers(&mut f, ms(600), |f| {
        matches!(
            f.niri().veil.phase(),
            VeilPhase::FadingIn { .. } | VeilPhase::Clear
        )
    });
    assert!(lifted, "the veil kept waiting for a removed output");
}

/// One output stays dark (it renders nothing, as a TTY output on an inactive device) through a
/// suspend with the veil up. On resume the veil lifts over the lit output, the dark one is never
/// drawn, and no estimated-vblank timer left from the dark frames fires into a later frame.
#[cfg(feature = "dbus")]
#[test]
fn the_veil_lifts_on_wake_with_an_inactive_output() {
    use crate::dbus::freedesktop_login1::Login1ToNiri;

    let config = Config::parse_mem("veil { wait-timeout-ms 100; }\nanimations { off; }").unwrap();
    let mut f = Fixture::with_config(config);
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));
    serve(&mut f);

    let second = f.niri_output(2);
    f.niri_state()
        .backend
        .headless()
        .inactive_outputs
        .insert(second.name());

    // Suspend with the veil up; both outputs are asked to redraw the black.
    run(&mut f, Action::VeilOut {});
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Black { .. }));
    f.niri_state()
        .on_login1_msg(Login1ToNiri::PrepareForSleep(true));
    serve(&mut f);

    set_time(f.niri(), get_monotonic_time());
    f.niri_state()
        .on_login1_msg(Login1ToNiri::PrepareForSleep(false));
    assert!(ready_names(&mut f).is_empty(), "ready before any frame");
    serve(&mut f);
    // Only the lit output drew a frame.
    assert_eq!(ready_names(&mut f), ["headless-1"]);

    // The wait times out on the veil's own timer and the veil clears.
    let lifted = wait_for_timers(&mut f, ms(600), |f| {
        f.niri().veil.phase() == &VeilPhase::Clear
    });
    assert!(lifted, "the veil stayed up with an output dark");
    serve(&mut f);

    // The dark output powers back on and draws one frame; nothing queued while it was dark fires
    // after that frame.
    f.niri_state()
        .backend
        .headless()
        .inactive_outputs
        .remove(&second.name());
    f.niri().queue_redraw(&second);
    serve(&mut f);
    assert!(matches!(
        f.niri().output_state[&second].redraw_state,
        RedrawState::Idle
    ));
    let sequence = f.niri().output_state[&second].frame_callback_sequence;
    wait_for_timers(&mut f, ms(100), |_| false);
    assert_eq!(
        f.niri().output_state[&second].frame_callback_sequence,
        sequence,
        "a stale estimated-vblank timer fired after the frame"
    );
    assert!(matches!(
        f.niri().output_state[&second].redraw_state,
        RedrawState::Idle
    ));
}
