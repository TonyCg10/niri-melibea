//! Whether a window covers the strip along the left edge, as an IPC event stream client sees it.

use std::collections::BTreeMap;

use niri_config::{Action, Config};
use niri_ipc::{Event, PositionChange};
use smithay::backend::input::InputTime;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::drop_zone::{drag, fixture, map_window, release, visible_window, Evs};
use super::*;

const CENTRED: &str = r#"layout { center-focused-column "always"; }"#;

fn shelf_config(extra: &str) -> Config {
    Config::parse_mem(&format!("minimize-shelf {{ width 250; }}\n{extra}")).unwrap()
}

/// Refreshes the strip and returns the shelf events sent since the last call.
fn shelf_events_since(f: &mut Fixture, rx: &async_channel::Receiver<Event>) -> Vec<Event> {
    f.niri_state().ipc_refresh_minimize_shelf();
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if matches!(event, Event::MinimizeShelfChanged { .. }) {
            events.push(event);
        }
    }
    events
}

/// The value a stream client would hold for `output` after a refresh.
fn covered(f: &mut Fixture, output: &str) -> Option<bool> {
    f.niri_state().ipc_refresh_minimize_shelf();
    f.niri().ipc_server.as_ref().unwrap().shelf_record(output)
}

fn changed(output: &str, covered: bool) -> Event {
    Event::MinimizeShelfChanged {
        output: output.into(),
        covered,
    }
}

/// The shelf events of the initial burst a new stream client would get.
fn burst(f: &mut Fixture) -> Vec<Event> {
    f.niri_state().ipc_refresh_minimize_shelf();
    f.niri()
        .ipc_server
        .as_ref()
        .unwrap()
        .replicated_for_test()
        .into_iter()
        .filter(|event| matches!(event, Event::MinimizeShelfChanged { .. }))
        .collect()
}

/// Maps a window of the given size for `id` and returns its surface.
fn map_sized(f: &mut Fixture, id: ClientId, size: (u16, u16)) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(size.0, size.1);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

#[test]
fn without_the_block_nothing_is_sent_and_nothing_is_kept() {
    let mut f = fixture(Config::default(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);

    assert!(shelf_events_since(&mut f, &rx).is_empty());
    assert_eq!(covered(&mut f, "headless-1"), None);
    assert!(burst(&mut f).is_empty());
}

#[test]
fn an_empty_output_is_reported_free_once() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();

    assert_eq!(
        Evs(shelf_events_since(&mut f, &rx)),
        Evs(vec![changed("headless-1", false)])
    );
    assert!(shelf_events_since(&mut f, &rx).is_empty());
}

#[test]
fn a_window_at_the_left_edge_covers_the_strip() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    assert_eq!(
        Evs(shelf_events_since(&mut f, &rx)),
        Evs(vec![changed("headless-1", false)])
    );

    let client = f.add_client();
    map_window(&mut f, client);
    assert_eq!(
        Evs(shelf_events_since(&mut f, &rx)),
        Evs(vec![changed("headless-1", true)])
    );
}

#[test]
fn a_centred_column_leaves_the_strip_free() {
    let mut f = fixture(shelf_config(CENTRED), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    assert_eq!(covered(&mut f, "headless-1"), Some(false));
}

#[test]
fn the_value_follows_the_view_s_target() {
    let mut f = fixture(shelf_config(CENTRED), (1920, 1080));
    let client = f.add_client();
    map_sized(&mut f, client, (800, 100));
    map_sized(&mut f, client, (800, 100));

    // The second column is focused and centred; the first one reaches x 544.
    assert_eq!(covered(&mut f, "headless-1"), Some(true));

    // The view animates towards the first column, but the value follows the target at once.
    f.niri_state()
        .do_action(Action::FocusColumnLeft, false, InputTime::now());
    assert_eq!(covered(&mut f, "headless-1"), Some(false));
}

#[test]
fn a_floating_window_counts_like_a_tiled_one() {
    let mut f = fixture(shelf_config(CENTRED), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);

    f.niri().layout.toggle_window_floating(None);
    assert_eq!(covered(&mut f, "headless-1"), Some(false));

    let move_to = |f: &mut Fixture, x: f64| {
        f.niri_state().do_action(
            Action::MoveFloatingWindowById {
                id: None,
                x: PositionChange::SetFixed(x),
                y: PositionChange::SetFixed(300.),
            },
            false,
            InputTime::now(),
        );
        covered(f, "headless-1")
    };
    assert_eq!(move_to(&mut f, 100.), Some(true));
    assert_eq!(move_to(&mut f, 250.), Some(false));
    assert_eq!(move_to(&mut f, 249.), Some(true));
}

#[test]
fn a_fullscreen_window_covers_the_strip() {
    let mut f = fixture(shelf_config(CENTRED), (1920, 1080));
    let client = f.add_client();
    let surface = map_window(&mut f, client);
    assert_eq!(covered(&mut f, "headless-1"), Some(false));

    f.niri_state()
        .do_action(Action::FullscreenWindow, false, InputTime::now());
    f.double_roundtrip(client);
    let window = f.client(client).window(&surface);
    let (_, configure) = window.configures_received.last().unwrap();
    window.set_size(configure.size.0 as u16, configure.size.1 as u16);
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    assert_eq!(covered(&mut f, "headless-1"), Some(true));
}

#[test]
fn a_workspace_switch_reports_the_new_workspace_at_once() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    assert_eq!(covered(&mut f, "headless-1"), Some(true));

    f.niri_state()
        .do_action(Action::FocusWorkspaceDown, false, InputTime::now());
    assert_eq!(covered(&mut f, "headless-1"), Some(false));

    f.niri_state()
        .do_action(Action::FocusWorkspaceUp, false, InputTime::now());
    assert_eq!(covered(&mut f, "headless-1"), Some(true));
}

#[test]
fn the_moved_window_does_not_count() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    let client = f.add_client();
    map_window(&mut f, client);
    let (window, _) = visible_window(&mut f, 0);
    assert_eq!(covered(&mut f, "headless-1"), Some(true));

    drag(&mut f, &window, (960., 540.), (600., 300.));
    assert_eq!(covered(&mut f, "headless-1"), Some(false));

    release(&mut f);
    assert_eq!(covered(&mut f, "headless-1"), Some(true));
}

#[test]
fn the_overview_does_not_change_the_value() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    assert_eq!(covered(&mut f, "headless-1"), Some(true));
    shelf_events_since(&mut f, &rx);

    f.niri().layout.toggle_overview();
    assert!(shelf_events_since(&mut f, &rx).is_empty());
    assert_eq!(covered(&mut f, "headless-1"), Some(true));
}

#[test]
fn each_output_has_its_own_value() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    f.add_output(2, (1280, 720));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);

    // Intermediate values may be sent while the window maps; the last one per output counts.
    let last: BTreeMap<_, _> = shelf_events_since(&mut f, &rx)
        .into_iter()
        .map(|event| match event {
            Event::MinimizeShelfChanged { output, covered } => (output, covered),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        last,
        BTreeMap::from([
            ("headless-1".to_owned(), true),
            ("headless-2".to_owned(), false)
        ])
    );
}

#[test]
fn outputs_that_go_are_forgotten_and_new_ones_reported() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    f.add_output(2, (1280, 720));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    assert_eq!(shelf_events_since(&mut f, &rx).len(), 2);

    let output = f.niri_output(2);
    f.niri().remove_output(&output);
    assert!(shelf_events_since(&mut f, &rx).is_empty());
    assert_eq!(covered(&mut f, "headless-2"), None);

    let output = f.niri_output(1);
    f.niri().remove_output(&output);
    assert!(shelf_events_since(&mut f, &rx).is_empty());
    assert!(burst(&mut f).is_empty());

    f.add_output(3, (1920, 1080));
    assert_eq!(
        Evs(shelf_events_since(&mut f, &rx)),
        Evs(vec![changed("headless-3", false)])
    );
}

#[test]
fn a_reload_adds_changes_and_removes_the_block() {
    let mut f = fixture(Config::default(), (1920, 1080));
    let rx = f.niri().ipc_server.as_ref().unwrap().subscribe_for_test();
    let client = f.add_client();
    map_window(&mut f, client);
    assert!(shelf_events_since(&mut f, &rx).is_empty());

    f.niri_state().reload_config(Ok(shelf_config("")));
    assert_eq!(
        Evs(shelf_events_since(&mut f, &rx)),
        Evs(vec![changed("headless-1", true)])
    );

    let narrow = Config::parse_mem("minimize-shelf { width 10; }").unwrap();
    f.niri_state().reload_config(Ok(narrow));
    assert_eq!(
        Evs(shelf_events_since(&mut f, &rx)),
        Evs(vec![changed("headless-1", false)])
    );

    f.niri_state().reload_config(Ok(Config::default()));
    assert!(shelf_events_since(&mut f, &rx).is_empty());
    assert_eq!(covered(&mut f, "headless-1"), None);
}

#[test]
fn a_new_stream_client_gets_every_output() {
    let mut f = fixture(shelf_config(""), (1920, 1080));
    f.add_output(2, (1280, 720));
    let client = f.add_client();
    map_window(&mut f, client);

    assert_eq!(
        Evs(burst(&mut f)),
        Evs(vec![
            changed("headless-1", true),
            changed("headless-2", false)
        ])
    );
}
