//! The crossfade into the session lock and out of it: a captured frame fades over the new
//! picture, never holds input, never reaches a capture, and never shows under a black veil.

use std::time::{Duration, Instant};

use niri_config::Config;
use niri_ipc::Action;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

use super::*;
use crate::niri::{LockFade, LockState, OutputRenderElements};
use crate::render_helpers::{RenderCtx, RenderTarget};
use crate::tests::client::ClientId;
use crate::ui::veil::VeilPhase;
use crate::utils::get_monotonic_time;

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn fixture_with_config(config: Config) -> Fixture {
    let mut f = Fixture::with_config(config);
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));
    f
}

fn fixture() -> Fixture {
    fixture_with_config(Config::default())
}

/// One turn of niri's own loop: timers, then refresh and redraw of queued outputs.
fn serve(f: &mut Fixture) {
    f.state.server.dispatch();
}

fn run(f: &mut Fixture, action: Action) {
    assert!(f.niri_state().run_ipc_action(action).is_none());
}

/// Locks the session from a client with no lock surfaces; niri locks after its own deadline.
fn lock(f: &mut Fixture, id: ClientId) {
    f.client(id).lock_session();
    f.roundtrip(id);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !f.niri().is_locked() {
        assert!(Instant::now() < deadline, "the session never locked");
        serve(f);
    }
}

fn unlock(f: &mut Fixture, id: ClientId) {
    f.client(id).unlock_session();
    f.roundtrip(id);
    assert!(!f.niri().is_locked());
}

/// Lets every transition run out.
fn finish_transitions(f: &mut Fixture) {
    let now = get_monotonic_time() + Duration::from_secs(1);
    f.niri().clock.set_unadjusted(now);
    f.niri().advance_animations();
    for n in [1, 2] {
        let output = f.niri_output(n);
        assert!(f.niri().output_state[&output].screen_transition.is_none());
    }
    // Let the clock fetch the time afresh, as niri does after each turn of its loop.
    f.niri().clock.clear();
}

fn has_transition(f: &mut Fixture, n: u8) -> bool {
    let output = f.niri_output(n);
    f.niri().output_state[&output].screen_transition.is_some()
}

/// How many screen transition elements output `n` draws for `target`.
fn transition_elements(f: &mut Fixture, n: u8, target: RenderTarget) -> usize {
    let output = f.niri_output(n);
    let state = f.niri_state();
    let niri = &state.niri;
    state
        .backend
        .with_primary_renderer(|renderer| {
            let ctx = RenderCtx {
                renderer,
                target,
                xray: None,
            };
            niri.render_to_vec(ctx, &output, false)
                .iter()
                .filter(|e| matches!(e, OutputRenderElements::Texture(_)))
                .count()
        })
        .unwrap()
}

/// A mapped window with keyboard focus; returns its server-side surface.
fn focused_window(f: &mut Fixture, id: ClientId) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);
    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(id);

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
    server_surface
}

#[test]
fn lock_crossfades_from_the_desktop() {
    let mut f = fixture();
    let id = f.add_client();
    lock(&mut f, id);

    // The lock backdrop's blur: Celestina's thumbnail (640 px long side) blurred by three box
    // passes of radius 6, so a sigma of sqrt(42) thumbnail pixels, scaled to the output.
    for (n, sigma) in [(1, 19.442), (2, 12.961)] {
        let output = f.niri_output(n);
        let transition = f.niri().output_state[&output]
            .screen_transition
            .as_ref()
            .unwrap_or_else(|| panic!("output {n} has no lock crossfade"));
        assert_eq!(transition.duration(), ms(350));
        assert_eq!(transition.delay(), Duration::ZERO);
        let blur = transition.blur_to().unwrap();
        assert!((blur - sigma).abs() < 0.01, "output {n}: blur {blur}");
    }

    // It runs out on its own.
    finish_transitions(&mut f);
}

#[test]
fn the_lock_crossfade_never_reaches_a_capture() {
    let mut f = fixture();
    let id = f.add_client();
    lock(&mut f, id);
    assert!(has_transition(&mut f, 1));

    let targets = [
        RenderTarget::Output,
        RenderTarget::Screencast,
        RenderTarget::ScreenCapture,
    ];
    let during = targets.map(|target| transition_elements(&mut f, 1, target));
    finish_transitions(&mut f);
    let after = targets.map(|target| transition_elements(&mut f, 1, target));

    // On the screen the desktop's last frame lies over the lock; screencasts and screenshots see
    // the lock at once.
    assert_eq!(during[0], after[0] + 2, "sharp and blurred pictures");
    assert_eq!(during[1], after[1]);
    assert_eq!(during[2], after[2]);
}

#[test]
fn unlock_fades_the_lock_frame_out() {
    let mut f = fixture();
    let id = f.add_client();
    lock(&mut f, id);
    finish_transitions(&mut f);

    unlock(&mut f, id);
    for n in [1, 2] {
        let output = f.niri_output(n);
        let transition = f.niri().output_state[&output]
            .screen_transition
            .as_ref()
            .unwrap_or_else(|| panic!("output {n} has no unlock fade"));
        assert_eq!(transition.duration(), ms(500));
        assert_eq!(transition.delay(), Duration::ZERO);
        assert_eq!(transition.blur_to(), None);
    }
    let cast = transition_elements(&mut f, 1, RenderTarget::Screencast);
    let screen = transition_elements(&mut f, 1, RenderTarget::Output);

    finish_transitions(&mut f);
    // The fade adds one picture on the screen and none to a screencast.
    assert_eq!(
        screen,
        transition_elements(&mut f, 1, RenderTarget::Output) + 1
    );
    assert_eq!(
        cast,
        transition_elements(&mut f, 1, RenderTarget::Screencast)
    );
}

#[test]
fn unlock_input_is_immediate() {
    let mut f = fixture();
    let id = f.add_client();
    let surface = focused_window(&mut f, id);

    lock(&mut f, id);
    f.niri_state().update_keyboard_focus();
    assert_ne!(f.niri().keyboard_focus.surface(), Some(&surface));
    finish_transitions(&mut f);

    unlock(&mut f, id);
    // The fade has just started, and the desktop already has the keyboard: a key now reaches the
    // window.
    assert!(has_transition(&mut f, 1));
    f.niri_state().update_keyboard_focus();
    assert_eq!(f.niri().keyboard_focus.surface(), Some(&surface));
}

#[test]
fn no_crossfade_under_a_black_veil() {
    let mut f = fixture();
    let base = get_monotonic_time();
    f.niri().clock.set_unadjusted(base);
    run(&mut f, Action::VeilOut {});
    f.niri().clock.set_unadjusted(base + ms(350));
    f.niri().advance_animations();
    assert!(matches!(f.niri().veil.phase(), VeilPhase::Black { .. }));

    let id = f.add_client();
    lock(&mut f, id);
    assert!(!has_transition(&mut f, 1));
    assert!(!has_transition(&mut f, 2));

    // Nor out of it while the veil is still up.
    f.niri().veil.clear();
    run(&mut f, Action::VeilOut {});
    unlock(&mut f, id);
    assert!(!has_transition(&mut f, 1));
}

#[test]
fn no_crossfade_with_the_monitors_off() {
    let mut f = fixture();
    let state = f.niri_state();
    state.niri.deactivate_monitors(&mut state.backend);

    // A lock taken while idle has no desktop on screen to fade from.
    let id = f.add_client();
    lock(&mut f, id);
    assert!(!has_transition(&mut f, 1));
}

#[test]
fn the_veil_ends_a_lock_crossfade() {
    let mut f = fixture();
    let id = f.add_client();
    lock(&mut f, id);
    assert!(has_transition(&mut f, 1));

    // A fade to black (sleep, `VeilOut`) drops the desktop's picture at once: the lock covers.
    run(&mut f, Action::VeilOut {});
    assert!(!has_transition(&mut f, 1));
    assert!(!has_transition(&mut f, 2));
}

#[test]
fn reduced_motion_cuts() {
    let config = Config::parse_mem("animations { off; }").unwrap();
    let mut f = fixture_with_config(config);
    let id = f.add_client();

    lock(&mut f, id);
    assert!(!has_transition(&mut f, 1));
    unlock(&mut f, id);
    assert!(!has_transition(&mut f, 1));
}

#[test]
fn do_screen_transition_keeps_its_timing() {
    let mut f = fixture();
    run(&mut f, Action::DoScreenTransition { delay_ms: None });
    let output = f.niri_output(1);
    let transition = f.niri().output_state[&output]
        .screen_transition
        .as_ref()
        .unwrap();
    assert_eq!(transition.duration(), ms(500));
    assert_eq!(transition.delay(), ms(250));
    assert_eq!(transition.blur_to(), None);
    // Unlike the lock's, it is also what a capture sees.
    let cast = transition_elements(&mut f, 1, RenderTarget::Screencast);
    finish_transitions(&mut f);
    assert_eq!(
        cast,
        transition_elements(&mut f, 1, RenderTarget::Screencast) + 1
    );
}

// Round 1: the lock state, wakes, monitors and the screenshot UI.

#[test]
fn a_lock_fade_needs_its_lock_state() {
    let mut f = fixture();
    // Unlocked: neither fade.
    f.niri_state().fade_session_lock(LockFade::Lock);
    f.niri_state().fade_session_lock(LockFade::Unlock);
    assert!(!has_transition(&mut f, 1));

    // Waiting for lock surfaces: the lock does not draw yet, so the capture is the desktop. Only
    // the fade into the lock may start; an unlock fade needs a lock that was confirmed.
    let id = f.add_client();
    f.client(id).lock_session();
    f.roundtrip(id);
    assert!(matches!(
        f.niri().lock_state,
        LockState::WaitingForSurfaces { .. }
    ));
    assert!(!f.niri().is_locked());
    f.niri_state().fade_session_lock(LockFade::Unlock);
    assert!(!has_transition(&mut f, 1));
    f.niri_state().fade_session_lock(LockFade::Lock);
    assert!(has_transition(&mut f, 1));

    // Locked: a late fade into the lock would paint the lock over itself, or worse a stale
    // desktop over a live lock; it does nothing.
    lock(&mut f, id);
    finish_transitions(&mut f);
    assert!(matches!(f.niri().lock_state, LockState::Locked(_)));
    f.niri_state().fade_session_lock(LockFade::Lock);
    assert!(!has_transition(&mut f, 1));
}

#[test]
fn a_wake_ends_the_lock_crossfade_with_the_veil_off() {
    let config = Config::parse_mem("veil { off; }").unwrap();
    let mut f = fixture_with_config(config);
    let id = f.add_client();
    lock(&mut f, id);
    assert!(has_transition(&mut f, 1));

    // Resume with no veil to cover it: the frozen desktop must not come back over the lock.
    f.niri().veil_wake();
    assert!(!has_transition(&mut f, 1));
    assert!(!has_transition(&mut f, 2));
}

#[test]
fn powering_the_monitors_off_ends_the_lock_crossfade() {
    let mut f = fixture();
    let id = f.add_client();
    lock(&mut f, id);
    assert!(has_transition(&mut f, 1));

    let state = f.niri_state();
    state.niri.deactivate_monitors(&mut state.backend);
    assert!(!has_transition(&mut f, 1));
}

#[test]
fn the_screenshot_ui_does_not_carry_the_unlock_fade() {
    let mut f = fixture();
    let id = f.add_client();
    lock(&mut f, id);
    finish_transitions(&mut f);
    unlock(&mut f, id);
    assert!(has_transition(&mut f, 1));

    let screen = transition_elements(&mut f, 1, RenderTarget::Output);
    // While hidden, the screen target draws one element less: the fade.
    f.niri().lock_fades_hidden.set(true);
    let without = transition_elements(&mut f, 1, RenderTarget::Output);
    f.niri().lock_fades_hidden.set(false);
    assert_eq!(screen, without + 1);

    // Opening the screenshot UI captures without it and leaves the flag down.
    f.niri_state().open_screenshot_ui(false, None);
    assert!(f.niri().screenshot_ui.is_open());
    assert!(!f.niri().lock_fades_hidden.get());
}
