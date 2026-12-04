//! The ping to the focused client and the unresponsive flag it reports over IPC.
//!
//! Ticks run `State::ping_tick` at explicit times; the periodic timer stays out of tests.

use std::time::Duration;

use niri_config::Config;
use niri_ipc::Action;

use super::client::ClientId;
use super::suspend::map_window;
use super::*;
use crate::utils::get_monotonic_time;

fn fixture() -> Fixture {
    let mut f = Fixture::with_config(Config::default());
    f.add_output(1, (1920, 1080));
    f
}

fn secs(n: f64) -> Duration {
    Duration::from_secs_f64(n)
}

/// The ids of the windows in the layout, oldest first.
fn window_ids(f: &mut Fixture) -> Vec<u64> {
    let mut ids: Vec<_> = f
        .niri()
        .layout
        .windows()
        .map(|(_, mapped)| mapped.id().get())
        .collect();
    ids.sort_unstable();
    ids
}

/// Runs a ping tick at `now` and lets `ids` see and answer what it sent.
fn tick(f: &mut Fixture, now: Duration, ids: &[ClientId]) {
    f.niri_state().ping_tick(now);
    for &id in ids {
        f.double_roundtrip(id);
    }
}

fn is_unresponsive(f: &mut Fixture, id: u64) -> bool {
    f.niri_state().ipc_refresh_layout();
    f.ipc_window(id).unwrap().is_unresponsive
}

#[test]
fn focused_client_that_answers_stays_responsive() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];

    let t0 = get_monotonic_time();
    for n in 0..=10 {
        tick(&mut f, t0 + secs(f64::from(n)), &[client]);
        assert!(!is_unresponsive(&mut f, id), "flagged at {n} s");
    }
    assert!(f.client(client).state.pings_seen > 0);
}

#[test]
fn focused_client_is_pinged_every_2s() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);

    let t0 = get_monotonic_time();
    for n in 0..=4 {
        tick(&mut f, t0 + secs(f64::from(n)), &[client]);
    }
    assert_eq!(f.client(client).state.pings_seen, 3);
}

#[test]
fn silent_focused_client_turns_unresponsive_after_5s() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    assert_eq!(f.client(client).state.held_pings.len(), 1);

    tick(&mut f, t0 + secs(4.9), &[client]);
    assert!(!is_unresponsive(&mut f, id));

    tick(&mut f, t0 + secs(5.), &[client]);
    assert!(is_unresponsive(&mut f, id));
}

#[test]
fn late_pong_clears_the_flag() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    tick(&mut f, t0 + secs(5.), &[client]);
    assert!(is_unresponsive(&mut f, id));

    f.client(client).release_pings();
    f.double_roundtrip(client);
    assert!(!is_unresponsive(&mut f, id));
}

#[test]
fn unfocused_client_is_not_pinged() {
    let mut f = fixture();
    let first = f.add_client();
    map_window(&mut f, first);
    let second = f.add_client();
    map_window(&mut f, second);
    let ids = window_ids(&mut f);
    assert!(f.niri().layout.focus().unwrap().id().get() == ids[1]);

    let t0 = get_monotonic_time();
    for n in 0..=10 {
        tick(&mut f, t0 + secs(f64::from(n)), &[first, second]);
    }
    assert_eq!(f.client(first).state.pings_seen, 0);
    assert!(f.client(second).state.pings_seen > 0);
}

#[test]
fn close_request_pings_an_unfocused_client() {
    let mut f = fixture();
    let first = f.add_client();
    map_window(&mut f, first);
    let second = f.add_client();
    map_window(&mut f, second);
    let id = window_ids(&mut f)[0];
    f.client(first).state.hold_pings = true;

    f.niri_state()
        .run_ipc_action(Action::CloseWindow { id: Some(id) });
    f.double_roundtrip(first);
    assert_eq!(f.client(first).state.pings_seen, 1);
    assert!(!is_unresponsive(&mut f, id));

    let later = get_monotonic_time() + secs(5.);
    tick(&mut f, later, &[first, second]);
    assert!(is_unresponsive(&mut f, id));
}

#[test]
fn minimized_window_reports_the_flag() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    tick(&mut f, t0 + secs(5.), &[client]);
    assert!(is_unresponsive(&mut f, id));

    f.niri_state().run_ipc_action(Action::MinimizeWindow {
        id: Some(id),
        transition: None,
    });
    f.niri_state().ipc_refresh_layout();
    assert!(f.ipc_window(id).is_none());
    assert!(f.ipc_minimized_window(id).unwrap().is_unresponsive);
}

#[test]
fn every_window_of_a_client_shares_the_flag() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    map_window(&mut f, client);
    let ids = window_ids(&mut f);
    assert_eq!(ids.len(), 2);
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    tick(&mut f, t0 + secs(5.), &[client]);
    assert!(is_unresponsive(&mut f, ids[0]));
    assert!(is_unresponsive(&mut f, ids[1]));
}

#[test]
fn suspended_window_is_not_pinged_nor_flagged() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    set_suspended(&mut f, id, true);
    tick(&mut f, t0 + secs(5.), &[client]);
    assert!(!is_unresponsive(&mut f, id));
    tick(&mut f, t0 + secs(10.), &[client]);
    assert_eq!(f.client(client).state.pings_seen, 1);
}

fn set_suspended(f: &mut Fixture, id: u64, suspended: bool) {
    f.niri_state()
        .run_ipc_action(Action::SetWindowSuspended { id, suspended })
        .expect("the action answers with a window result");
}

#[test]
fn resumed_window_gets_a_fresh_timeout() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    set_suspended(&mut f, id, true);
    tick(&mut f, t0 + secs(6.), &[client]);
    // Resumed at about t0: the pending ping times out 5 s after the resume, not at once.
    set_suspended(&mut f, id, false);
    let resumed = get_monotonic_time();
    tick(&mut f, resumed + secs(4.9), &[client]);
    assert!(!is_unresponsive(&mut f, id));
    tick(&mut f, resumed + secs(5.), &[client]);
    assert!(is_unresponsive(&mut f, id));
}

#[test]
fn closing_a_suspended_window_does_not_ping() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    set_suspended(&mut f, id, true);

    f.niri_state()
        .run_ipc_action(Action::CloseWindow { id: Some(id) });
    f.double_roundtrip(client);
    assert_eq!(f.client(client).state.pings_seen, 0);
}

#[test]
fn no_ping_ages_while_the_monitors_are_off() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    f.niri().monitors_active = false;
    tick(&mut f, t0 + secs(4.), &[client]);
    tick(&mut f, t0 + secs(30.), &[client]);
    assert!(!is_unresponsive(&mut f, id));
    assert_eq!(f.client(client).state.pings_seen, 1);

    f.niri().monitors_active = true;
    tick(&mut f, t0 + secs(34.9), &[client]);
    assert!(!is_unresponsive(&mut f, id));
    tick(&mut f, t0 + secs(35.), &[client]);
    assert!(is_unresponsive(&mut f, id));
}

#[test]
fn a_flag_outlives_the_monitors_going_off() {
    let mut f = fixture();
    let client = f.add_client();
    map_window(&mut f, client);
    let id = window_ids(&mut f)[0];
    f.client(client).state.hold_pings = true;

    let t0 = get_monotonic_time();
    tick(&mut f, t0, &[client]);
    tick(&mut f, t0 + secs(5.), &[client]);
    assert!(is_unresponsive(&mut f, id));
    f.niri().monitors_active = false;
    tick(&mut f, t0 + secs(6.), &[client]);
    assert!(is_unresponsive(&mut f, id));
}
