//! Releasing an interactive move inside the minimize drop zone, through a real pointer grab.

use niri_config::{Config, DropZoneAnchor, DropZoneCorner, MinimizeDropZone};
use niri_ipc::Action;
use smithay::backend::input::ButtonState;
use smithay::desktop::Window;
use smithay::input::pointer::{
    ButtonEvent, Focus, GrabStartData as PointerGrabStartData, MotionEvent,
};
use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::*;
use crate::input::move_grab::MoveGrab;
use crate::input::PointerOrTouchStartData;
use crate::layout::window_transition::ResolvedTransition;

const BTN_LEFT: u32 = 0x110;

fn zone() -> MinimizeDropZone {
    MinimizeDropZone {
        corner: DropZoneCorner::BottomLeft,
        radius: 200.,
        anchor: DropZoneAnchor {
            x: 65.,
            y: -105.,
            width: 40.,
            height: 40.,
        },
    }
}

fn config_with_zone() -> Config {
    Config {
        minimize_drop_zone: Some(zone()),
        ..Config::default()
    }
}

pub(super) fn fixture(config: Config, output_size: (u16, u16)) -> Fixture {
    let mut f = Fixture::with_config(config);
    f.add_output(1, output_size);
    f
}

/// Maps a window for `id` and returns its surface.
pub(super) fn map_window(f: &mut Fixture, id: ClientId) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

/// The niri window and IPC id of the `nth` visible window, in id order.
pub(super) fn visible_window(f: &mut Fixture, nth: usize) -> (Window, u64) {
    let mut windows = f
        .niri()
        .layout
        .windows()
        .map(|(_, mapped)| (mapped.window.clone(), mapped.id().get()))
        .collect::<Vec<_>>();
    windows.sort_by_key(|(_, id)| *id);
    windows.swap_remove(nth)
}

fn ipc_minimized(f: &mut Fixture, id: u64) -> Option<niri_ipc::MinimizedWindow> {
    f.niri_state().ipc_refresh_layout();
    f.niri().ipc_server.as_ref()?.minimized_record(id)
}

/// Starts a move grab for `window` at `from` and drags the pointer to `to` (global logical).
pub(super) fn drag(f: &mut Fixture, window: &Window, from: (f64, f64), to: (f64, f64)) {
    let state = f.niri_state();
    let pointer = state.niri.seat.get_pointer().unwrap();

    let start_data = PointerOrTouchStartData::Pointer(PointerGrabStartData {
        focus: None,
        button: BTN_LEFT,
        location: Point::<f64, Logical>::from(from),
    });
    let grab = MoveGrab::new(state, start_data, window.clone(), false, None).unwrap();
    pointer.set_grab(state, grab, SERIAL_COUNTER.next_serial(), Focus::Clear);

    pointer.motion(
        state,
        None,
        &MotionEvent {
            location: Point::from(to),
            serial: SERIAL_COUNTER.next_serial(),
            time: 1,
        },
    );
    pointer.frame(state);
}

/// Releases the button that started the grab.
pub(super) fn release(f: &mut Fixture) {
    let state = f.niri_state();
    let pointer = state.niri.seat.get_pointer().unwrap();
    pointer.button(
        state,
        &ButtonEvent {
            serial: SERIAL_COUNTER.next_serial(),
            time: 2,
            button: BTN_LEFT,
            state: ButtonState::Released,
        },
    );
    assert!(!pointer.is_grabbed(), "the release must end the grab");
}

#[test]
fn releasing_a_moved_window_in_the_zone_minimizes_it() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());

    release(&mut f);
    assert!(f.niri().layout.interactive_move_pointer().is_none());
    assert!(f.niri().layout.is_minimized(&window));
    assert_eq!(f.niri().layout.windows().count(), 0);
    assert!(ipc_minimized(&mut f, id).is_some());
    assert_eq!(f.niri().interactive_move_minimized_window, Some(id));
}

#[test]
fn releasing_outside_the_zone_inserts_the_window_as_before() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (600., 300.));
    assert!(f.niri().layout.interactive_move_pointer().is_some());
    assert!(!f.niri().layout.interactive_move_in_drop_zone());

    release(&mut f);
    assert!(f.niri().layout.interactive_move_pointer().is_none());
    assert!(!f.niri().layout.is_minimized(&window));
    assert_eq!(f.niri().layout.windows().count(), 1);
    assert!(ipc_minimized(&mut f, id).is_none());
    assert_eq!(f.niri().interactive_move_minimized_window, None);
}

#[test]
fn without_the_config_block_a_release_in_the_corner_inserts_the_window() {
    let mut f = fixture(Config::default(), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_pointer().is_some());
    assert!(!f.niri().layout.interactive_move_in_drop_zone());

    release(&mut f);
    assert!(!f.niri().layout.is_minimized(&window));
    assert_eq!(f.niri().layout.windows().count(), 1);
    assert!(ipc_minimized(&mut f, id).is_none());
    assert_eq!(f.niri().interactive_move_minimized_window, None);
}

#[test]
fn a_config_reload_without_the_zone_during_the_move_inserts_the_window() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, _) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());

    f.niri().layout.update_config(&Config::default());
    assert!(!f.niri().layout.interactive_move_in_drop_zone());

    release(&mut f);
    assert!(!f.niri().layout.is_minimized(&window));
    assert_eq!(f.niri().layout.windows().count(), 1);
}

#[test]
fn opening_the_overview_during_the_move_turns_the_zone_off() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, _) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());

    f.niri().layout.toggle_overview();
    assert!(!f.niri().layout.interactive_move_in_drop_zone());

    release(&mut f);
    assert!(!f.niri().layout.is_minimized(&window));
    assert_eq!(f.niri().layout.windows().count(), 1);
}

#[test]
fn a_removed_output_under_the_pointer_ends_the_move_as_before() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    f.add_output(2, (1280, 720));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, _) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());

    let output = f.niri_output(1);
    f.niri().remove_output(&output);
    assert!(!f.niri().layout.interactive_move_in_drop_zone());

    release(&mut f);
    assert!(!f.niri().layout.is_minimized(&window));
    assert_eq!(f.niri().layout.windows().count(), 1);
}

#[test]
fn a_window_closed_during_the_move_leaves_no_minimized_entry() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    let surface = map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());

    let w = f.client(client).window(&surface);
    w.attach_null();
    w.commit();
    f.double_roundtrip(client);

    release(&mut f);
    assert!(f.niri().layout.minimized_windows().next().is_none());
    assert!(ipc_minimized(&mut f, id).is_none());
    assert_eq!(f.niri().interactive_move_minimized_window, None);
}

#[test]
fn a_window_closed_after_its_drop_leaves_no_minimized_entry() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    let surface = map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    release(&mut f);
    assert!(f.niri().layout.is_minimized(&window));

    let w = f.client(client).window(&surface);
    w.attach_null();
    w.commit();
    f.double_roundtrip(client);
    f.niri_complete_animations();

    assert!(f.niri().layout.minimized_windows().next().is_none());
    assert!(ipc_minimized(&mut f, id).is_none());
}

#[test]
fn dropping_a_window_with_a_dialog_minimizes_both_and_restore_brings_both_back() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let client = f.add_client();
    let parent = map_window(&mut f, client);

    let window = f.client(client).create_window();
    let dialog = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let parent_toplevel = f.client(client).window(&parent).xdg_toplevel.clone();
    f.client(client)
        .window(&dialog)
        .set_parent(Some(&parent_toplevel));
    f.roundtrip(client);
    let window = f.client(client).window(&dialog);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(client);
    assert_eq!(f.niri().layout.windows().count(), 2);

    let (parent_window, parent_id) = visible_window(&mut f, 0);
    drag(&mut f, &parent_window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());
    release(&mut f);

    assert_eq!(f.niri().layout.windows().count(), 0);
    assert_eq!(f.niri().layout.minimized_windows().count(), 1);
    assert_eq!(
        f.niri()
            .layout
            .minimized_group_windows(&parent_window)
            .count(),
        2
    );
    assert_eq!(f.niri().interactive_move_minimized_window, Some(parent_id));

    f.niri_state()
        .run_ipc_action(Action::RestoreWindow {
            id: parent_id,
            transition: None,
        })
        .unwrap();
    assert_eq!(f.niri().layout.windows().count(), 2);
    assert!(f.niri().layout.minimized_windows().next().is_none());
}

#[test]
fn an_anchor_outside_the_output_falls_back_to_the_generic_transition_and_still_minimizes() {
    // On a 100×50 output the anchor (y = 50 - 105, 40 high) lies above the top edge.
    let mut f = fixture(config_with_zone(), (100, 50));
    let client = f.add_client();
    map_window(&mut f, client);
    f.niri().layout.toggle_window_floating(None);
    f.double_roundtrip(client);
    let (window, id) = visible_window(&mut f, 0);

    // A floating window moves at once, so a short drag on the small output starts the move.
    drag(&mut f, &window, (50., 25.), (10., 45.));
    assert!(f.niri().layout.interactive_move_in_drop_zone());
    assert_eq!(
        f.niri().layout.interactive_move_drop_transition(),
        ResolvedTransition::Generic
    );

    release(&mut f);
    assert!(f.niri().layout.is_minimized(&window));
    assert!(ipc_minimized(&mut f, id).is_some());
}

/// `Event` has no `PartialEq` upstream; events are compared through their `Debug` form.
#[derive(Debug)]
pub(super) struct Evs(pub(super) Vec<niri_ipc::Event>);

impl PartialEq for Evs {
    fn eq(&self, other: &Self) -> bool {
        format!("{:?}", self.0) == format!("{:?}", other.0)
    }
}

/// Refreshes the IPC state and returns the move events sent since the last call.
fn move_events_since(
    f: &mut Fixture,
    rx: &async_channel::Receiver<niri_ipc::Event>,
) -> Vec<niri_ipc::Event> {
    f.niri_state().ipc_refresh_interactive_move();
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if matches!(
            event,
            niri_ipc::Event::InteractiveMoveStarted { .. }
                | niri_ipc::Event::InteractiveMoveChanged { .. }
                | niri_ipc::Event::InteractiveMoveEnded { .. }
        ) {
            events.push(event);
        }
    }
    events
}

#[test]
fn a_drop_in_the_zone_is_reported_from_start_to_minimized_end() {
    use niri_ipc::Event;

    let mut f = fixture(config_with_zone(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (600., 300.));
    assert_eq!(
        Evs(move_events_since(&mut f, &rx)),
        Evs(vec![Event::InteractiveMoveStarted {
            window: id,
            output: "headless-1".into(),
            in_zone: false
        }])
    );
    assert!(move_events_since(&mut f, &rx).is_empty());

    let state = f.niri_state();
    let pointer = state.niri.seat.get_pointer().unwrap();
    pointer.motion(
        state,
        None,
        &MotionEvent {
            location: Point::from((50., 1060.)),
            serial: SERIAL_COUNTER.next_serial(),
            time: 3,
        },
    );
    pointer.frame(state);
    assert_eq!(
        Evs(move_events_since(&mut f, &rx)),
        Evs(vec![Event::InteractiveMoveChanged {
            window: id,
            output: "headless-1".into(),
            in_zone: true
        }])
    );

    release(&mut f);
    assert_eq!(
        Evs(move_events_since(&mut f, &rx)),
        Evs(vec![Event::InteractiveMoveEnded {
            window: id,
            minimized: true
        }])
    );
    assert_eq!(f.niri().interactive_move_minimized_window, None);
    assert!(move_events_since(&mut f, &rx).is_empty());
}

#[test]
fn a_drop_outside_the_zone_ends_the_report_as_not_minimized() {
    use niri_ipc::Event;

    let mut f = fixture(config_with_zone(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (600., 300.));
    move_events_since(&mut f, &rx);
    release(&mut f);
    assert_eq!(
        Evs(move_events_since(&mut f, &rx)),
        Evs(vec![Event::InteractiveMoveEnded {
            window: id,
            minimized: false
        }])
    );
}

#[test]
fn without_the_config_block_a_move_sends_no_event_and_keeps_no_state() {
    let mut f = fixture(Config::default(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, _) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(move_events_since(&mut f, &rx).is_empty());
    assert!(f
        .niri()
        .ipc_server
        .as_ref()
        .unwrap()
        .move_snapshot()
        .is_none());
    release(&mut f);
    assert!(move_events_since(&mut f, &rx).is_empty());
}

#[test]
fn removing_the_block_during_a_move_ends_the_report() {
    use niri_ipc::Event;

    let mut f = fixture(config_with_zone(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert_eq!(move_events_since(&mut f, &rx).len(), 1);

    f.niri().config.borrow_mut().minimize_drop_zone = None;
    assert_eq!(
        Evs(move_events_since(&mut f, &rx)),
        Evs(vec![Event::InteractiveMoveEnded {
            window: id,
            minimized: false
        }])
    );
    release(&mut f);
    assert!(move_events_since(&mut f, &rx).is_empty());
}

#[test]
fn a_move_that_began_with_the_overview_open_sends_nothing() {
    let mut f = fixture(config_with_zone(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, _) = visible_window(&mut f, 0);

    f.niri().layout.toggle_overview();
    drag(&mut f, &window, (960., 540.), (50., 1060.));
    assert!(f.niri().layout.interactive_move_began_in_overview());
    assert!(move_events_since(&mut f, &rx).is_empty());
    release(&mut f);
    assert!(move_events_since(&mut f, &rx).is_empty());
}

#[test]
fn opening_the_overview_mid_move_keeps_reporting_with_the_zone_off() {
    use niri_ipc::Event;

    let mut f = fixture(config_with_zone(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, id) = visible_window(&mut f, 0);

    drag(&mut f, &window, (960., 540.), (50., 1060.));
    move_events_since(&mut f, &rx);
    f.niri().layout.toggle_overview();
    assert_eq!(
        Evs(move_events_since(&mut f, &rx)),
        Evs(vec![Event::InteractiveMoveChanged {
            window: id,
            output: "headless-1".into(),
            in_zone: false
        }])
    );
}
