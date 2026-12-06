# U06 · What the shelf of minimized windows needs from the compositor — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use
> `- [ ]`. Read `AGENTS.md` and the spec first. Large unit, five tasks, no per-task reviewer (the
> session reads each diff; `U06.R` is the gate).

**Goal:** the fork lets a client take one picture of a minimized window, tells the shell per output
whether a window covers the left strip, lets the shell say where a dropped window travels to, and
can fade a blur from the left edge.

**Architecture:** four independent additions, each off unless a config block or a client uses it.
The capture rule of `U05` gains the minimized tiles and a one-picture policy per session. The
occupancy is computed from the layout's settled geometry once per refresh and kept in the IPC
event-stream state, so a new client gets it in the initial burst. The drop anchor is a per-output
rectangle stored in `Layout`. The falloff shape is one more shader uniform beside the two radii.

**Tech stack:** Rust, smithay `ff5fa7d`, knuffel (config), serde + clap (`niri-ipc`), GLES shaders.

**Spec:** `2026-11-29-celestina-window-shelf-design.md` (approved by the author on 2026-11-29),
section 6; sections 2, 4 and 8.5 give the reasons. Reference only, never copied as is: the spike
`git -C ../NIRI-MELIBEA.worktrees/spike-shelf diff main...spike/shelf` and its facts
`hechos-spike.md` (session notes, beside the spec). All line anchors below are for `main` at
`616541b1`.

## Global constraints

- Worktree `../NIRI-MELIBEA.worktrees/u06-minimized-shelf`, branch `u06-minimized-shelf` from `main`
  (`616541b1`), the convention of `U05` (`…/u05-window-capture`, branch `u05-window-capture`). Do
  not touch `main`'s working tree. The worktree `…/spike-shelf` holds the spike: leave it.
- Task 1 starts by copying this plan to `docs/plans/U06-minimized-shelf.md` and the spec beside it,
  in the new worktree. `docs/plans/` stays untracked, as on `main`.
- Commits only if the author authorized them in chat when approving this plan; then one commit per
  task, English subjects, on the unit's branch. Never push, merge into `main`, run
  `scripts/install.sh` or edit `~/.config/niri/config.kdl`: those wait for the author's word.
- Cargo: `CARGO_TARGET_DIR=~/.cache/melibea-u06-tgt`. It does not exist. With the author's word it
  may start warm as `cp -a --reflink=auto ~/.cache/spike-shelf-niri-tgt ~/.cache/melibea-u06-tgt`
  (2.1 GB, release deps built); otherwise the first build is cold. Never `/tmp`.
- Checks before a task is done: `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`. Baseline on `main`: 403 tests pass;
  clippy fails on 8 upstream lines with clippy 0.1.98 (`U05` ruling R5). Record the clippy output of
  `main` once, before Task 1; the gate is "no lint beyond the base's".
- New fork files start with a `//!` line. Upstream files gain only wiring; do not reformat them.
- Nested niri only, one nest at a time, under the host-wide nest lock. Never `niri msg` outside a
  nest's environment, never the author's session, never `pkill` by name.
- Cross-repository names, fixed (the shell's plans use them): event
  `Event::MinimizeShelfChanged { output: String, covered: bool }`, JSON
  `{"MinimizeShelfChanged":{"output":"DP-1","covered":true}}`; actions
  `Action::SetMinimizeDropAnchor { anchor: BubbleAnchor }` and
  `Action::ClearMinimizeDropAnchor { output: String }`; config `minimize-shelf { width 250 }` (top
  level, off by default) and `background-effect { falloff-from "corner" | "left" }`, `"corner"` the
  default and today's behaviour.
- `"left"` is `1 - smoothstep(falloff-inner, falloff-outer, x)`, `x` the logical distance from the
  left edge of the effect's clip geometry.
- Capture of a minimized window: the first frame request of a session is served at once; a frame
  pending when the window is minimized is served at once; a later request while it stays minimized
  ends the session `stopped`; restoring returns the session to the normal pacing. The lock refusal
  and the `block-out-from` refusal apply unchanged; a closed window stays refused.
- A session whose configuration and clients use none of the four additions behaves as before.
- No pixels, titles or app ids in any log line. The served-frame line stays `debug!`.

## Review focus

1. A minimized window whose output is gone, or no output at all: a picture at the scale its tile
   last had, no panic (Task 1).
2. A client that keeps asking for frames of a minimized window: the second ends `stopped`, nothing
   waits; a request refused for its buffer is not the session's one picture (Task 1).
3. An anchor for an output that does not exist, an ill-formed one, and one left behind when its
   output goes or the configuration reloads in the middle of a move: never used, never kept
   (Task 4).
4. An anchor action that arrives during a move or in a binding mode: the move goes on and the mode
   stays. `do_action_inner` cancels every touch on any action (`src/input/mod.rs:944-946`), which
   would end a touch move (Task 4; the touch half has no fixture, see "Not covered").
5. Zero outputs, an output added or removed, the block added, changed or removed by a reload: no
   value for a dead output, in the stream or in the initial burst (Task 3).
6. `width 0`, a negative, a missing or a huge `width`: the first three are configuration errors, the
   last is the whole output (Task 3).
7. `falloff-from "left"` with `xray true` while the overview zooms: the band keeps its width
   relative to the surface (Task 2 unit test, Task 5 nest).

A restricted client gains nothing: the capture globals stay hidden from it
(`the_capture_globals_are_hidden_from_restricted_clients`, `src/tests/window_capture.rs:501`, must
stay green) and the IPC socket is not a Wayland global.

## Decisions settled by reading the code

| # | Decision | Evidence |
|---|---|---|
| D1 | The rule returns `struct Capturable<'a> { mapped, size, scale, minimized }`, not a tuple. A window not among `layout.windows()` is looked up among the minimized tiles, descendants included, with `Tile::scale()` of its held tile | `capturable_window` `src/handlers/window_capture.rs:75-97`; `Layout::minimized` `src/layout/mod.rs:350`; `minimized_windows_with_descendants` `:6107`; `Tile::scale` `src/layout/tile.rs:752` |
| D2 | `minimized_served: bool` lives in `CaptureSession`. It is set from `Capturable::minimized` only when a frame succeeds, and cleared whenever the window is seen not minimized: in `frame()` and in the sweep. The sweep's clearing is what gives a second minimize its own picture | `CaptureSession` `:35-48`; sweep `:119-142`; `serve_window_capture` `:169-221`; `frame` `:262-295` |
| D3 | Rules of minimized windows are already recomputed, so a title that starts to match a block rule while minimized refuses | `src/niri.rs:4116-4122`, `:6597-6602` (`U05` fix `8c7ae8f6`) |
| D4 | Occupancy is recomputed in `State::refresh`, right after `ipc_refresh_layout()`, on every loop iteration, as the other IPC refreshers are. No hook per cause: layout, view target, active workspace, outputs and config are all read there. Cost: one pass over the tiles of each output's active workspace; `ipc_refresh_windows` already walks every window per refresh | `src/niri.rs:854-861`; `src/ipc/server.rs:918-923`, `:1024` |
| D5 | "Settled" = column x minus `ScrollingSpace::target_view_pos()` plus the tile's offset in its column, with no render offset. During a view gesture the target is the gesture's current offset | `src/layout/scrolling.rs:2335-2337`, `:2341`, `:2414-2431` (the animated twin), `:3847-3853`, `Column::tiles` `:5300` |
| D6 | Floating tiles count with `FloatingSpace::tiles_with_offsets()` (no render offset), whether or not floating is drawn: they are hidden only when a fullscreen scrolling window has the focus, which covers the strip anyway | `src/layout/floating.rs:290-293`; `Workspace::is_floating_visible` `src/layout/workspace.rs:1872-1878` |
| D7 | A fullscreen tile needs no special case: `Tile::tile_size()` is at least the view size for it | `src/layout/tile.rs:1060-1069` |
| D8 | The window of a move in `Moving` state is excluded by construction: its tile is outside every workspace. A move still in `Starting` (below the drag threshold) keeps the window in the layout, so it counts; no move event is sent for it either | `src/layout/mod.rs:420-434`; `ipc_refresh_interactive_move` `src/ipc/server.rs:1155-1188` |
| D9 | The strip's top is `Monitor::working_area().loc.y`; its bottom is `Monitor::view_size().h`. The active workspace is `Monitor::active_workspace_ref()`, which is already the target during a switch animation | `src/layout/monitor.rs:376`, `:435`, `:2079-2085`; `compute_working_area` `src/layout/workspace.rs:2281` |
| D10 | The value is kept in `niri_ipc::state::EventStreamState` as a new part, so `replicate()` sends it in the initial burst. The move events are not kept there and so are not in the burst; they are not the model. A `BTreeMap` gives the burst a stable order | burst `src/ipc/server.rs:323-333`; `MoveSnapshot` `:47-54`; `MinimizedWindowsState` `niri-ipc/src/state.rs:145-157` |
| D11 | The burst panics above 64 events (`EVENT_STREAM_BUFFER_SIZE`); today it has 8, the part adds one per connected output. Left as it is | `src/ipc/server.rs:41-43`, `:329` |
| D12 | An output that goes is dropped from the state with no event; removing the block empties the state with no event (the spec sends events only while the block is present). A client learns of both from the output list and from the configuration it wrote | spec 6.2 |
| D13 | The anchor is stored in `Layout` as `HashMap<String, Rectangle<f64, Logical>>` keyed by output name, beside the options that hold the zone. `interactive_move_drop_transition` takes it instead of `drop_zone::anchor(..)` and resolves it by the same rules; one that misses the output gives `Generic`, as a configured one does | `src/layout/mod.rs:5292-5325`; `window_transition::resolve` `src/layout/window_transition.rs:70-121` |
| D14 | Forgotten in `Layout::remove_output` and in `Layout::update_config`, which only a configuration reload calls. An anchor for an output that is not connected is not stored | `src/layout/mod.rs:1031`, `:3634`; `src/niri.rs:1483`, `:2973-2978` |
| D15 | The two actions go the usual way (`niri_ipc::Action` → `niri_config::Action` → `do_action_inner`) with two guards, because they are bookkeeping and not input: they do not cancel touches and do not leave an `exit-on-action` binding mode. An ill-formed rectangle is refused in `validate_action`, so the client gets an error reply | `run_ipc_action` `src/ipc/server.rs:546-554`; `validate_action` `:785-808`; `From` `niri-config/src/binds.rs:518-540`; `do_action` `src/input/mod.rs:908-937`; `do_action_inner` `:939-946`, arms `:1147-1158` |
| D16 | `niri msg action` derives from the enum with clap. `BubbleAnchor` gains `clap::Args` and the action flattens it, as `OutputAction::Vrr` does with `VrrToSet`; the JSON is not affected | `niri-ipc/src/lib.rs:195-200`, `:1150`, `:1235`, `:1464-1478`; `src/cli.rs:85` |
| D17 | The shape travels as its own uniform `falloff_from` (`0.` corner, `1.` left), never folded into the radii. Under `xray true` the backdrop element scales the radii by the zoom because its clip geometry is in zoomed coordinates; `x` is in the same pixels as `geo_size` in both elements, so the same scaling is right for `"left"` and the shape must not be scaled. The spike's 30000 offset broke exactly there | `src/render_helpers/xray.rs:204-206`, `:256-258`; `clipped_surface.frag:49-50`; `postprocess.frag:40-47` |
| D18 | The `clipped_surface` program's stub of `niri_effect_mask` reads no uniform and does not change | `src/render_helpers/shaders/mod.rs:106-121` |
| D19 | `niri-ipc` is a published API. No serde attribute lets an older client skip an unknown externally tagged variant: its `Event` fails to parse the line. What protects older clients is that the event is sent only while `minimize-shelf` is configured, as the move events are for `minimize-drop-zone`. The new variants are plain (named fields, no rename, no default); an older compositor answers an unknown action with an error reply. `Celestina` pins `niri-ipc` 26.4.0 and reads and writes these by hand | `niri-ipc/src/lib.rs:1743-1745`, `:1897-1927`; tests `:2288-2296`, `:2396-2430` |

## Files

| File | Responsibility |
|---|---|
| `src/handlers/window_capture.rs`, `src/tests/window_capture.rs` | The rule finds minimized windows; the one-picture policy; its tests |
| `niri-config/src/appearance.rs`, `src/render_helpers/{background_effect,xray,framebuffer_effect}.rs`, `src/render_helpers/shaders/{mod.rs,postprocess.frag}` | `falloff-from` from the config to the shader |
| `niri-config/src/minimize_shelf.rs` (new) | The `minimize-shelf` block |
| `src/layout/shelf_strip.rs` (new) | The strip's rectangle and the overlap test, pure |
| `src/tests/minimize_shelf.rs` (new) | Headless tests of the occupancy and its event |
| `niri-ipc/src/lib.rs`, `niri-ipc/src/state.rs` | The event, the two actions, the state part |
| `src/ipc/server.rs`, `src/ipc/client.rs`, `src/niri.rs` | Publishing the occupancy; refusing an ill-formed anchor |
| `src/layout/{mod,monitor,workspace,scrolling}.rs` | Settled tile rectangles; the stored anchors |
| `niri-config/src/binds.rs`, `src/input/mod.rs`, `src/tests/drop_zone.rs` | Routing of the anchor actions; their tests |
| `docs/wiki/Configuration:-{Layer-Rules,Window-Rules,Minimize-Drop-Zone,Minimize-Shelf}.md`, `docs/wiki/{IPC,_Sidebar}.md`, `docs/mkdocs.yaml`, `MELIBEA-NATIVE-MINIMIZATION.md` | Documentation, each part in the task that changes the behaviour |

---

### Task 1 (U06.1): capture of a minimized window

**Files:** modify `src/handlers/window_capture.rs:35-48`, `:75-97`, `:119-142`, `:169-221`,
`:239-245`, `:253-259`, `:262-295`; `src/layout/mod.rs` (after `:6111`);
`src/tests/window_capture.rs`; `MELIBEA-NATIVE-MINIMIZATION.md:40-42`.

**Interfaces — produces:**
- `Layout::minimized_windows_with_scales(&self) -> impl Iterator<Item = (&W, f64)>`: every
  minimized window, descendants included, with `Tile::scale()` of its held tile.
- `struct Capturable<'a> { mapped: &'a Mapped, size: Size<i32, Physical>, scale: Scale<f64>, minimized: bool }`
  and `fn capturable_window<'a>(lock_state: &LockState, layout: &'a Layout<Mapped>, id: MappedId) -> Option<Capturable<'a>>`.
  Order: lock; find among `layout.windows()` (scale from the monitor's output, `None` without a
  monitor, as today) or else among `minimized_windows_with_scales()`; `block-out-from`; size above
  zero. Size is `mapped.size()` at that scale, as today.
- `CaptureSession::minimized_served: bool`, `false` in `new_session`.
- `frame()`, after the "already pending" check: for a minimized window, if `minimized_served`, remove
  the session and then `frame.fail(FailureReason::Stopped)` (that order, as at `:277-278`);
  otherwise store the frame and serve it at once. For a visible window clear the flag and pace as
  today.
- `serve_window_capture`: on success `entry.minimized_served = minimized`; no other path sets it.
- `refresh_window_capture`: in its second loop, clear the flag of a session whose window is not
  minimized, and serve a pending frame when the window is minimized or the size is stale.

- [ ] **Step 1: write the failing tests.** Replace `a_minimized_window_gets_a_stopped_session`
  (`:586`) and `minimizing_stops_the_session` (`:829`) by the first two below; add the rest. Use
  the file's helpers: `set_up`, `set_up_rendering`, `set_up_red`, `set_up_red_with`,
  `set_up_pending`, `map_red_window`, `map_window_with_parent`, `minimize`, `act`, `Capture`,
  `assert_accepted`, `assert_refused`, `assert_ready`, `assert_waiting`, `assert_failed`,
  `assert_untouched`, `first_pixel`, `secret_rule`, `scale_2`.

```rust
#[test] fn a_minimized_window_gets_a_session()
// as the test it replaces; the handle is not closed; a new session is accepted with size Some((100, 100))
#[test] fn a_pending_frame_is_served_at_the_minimize()
// set_up_pending, minimize, double_roundtrip, no commit: session not stopped, frame ready,
// first_pixel == RED_BYTES, session_count() == 1
#[test] fn a_minimized_window_is_captured_once()
// minimize, then open a session: accepted; frame 1 ready and red; frame 2 into a fresh buffer:
// failed Some(Stopped), session probe stopped, buffer untouched, session_count() == 0
#[test] fn a_session_served_while_visible_gets_one_more_picture_minimized()
// set_up_red; frame ready; minimize; frame ready with no commit; next frame failed Some(Stopped)
#[test] fn a_restored_window_returns_to_the_normal_pacing()
// minimize; frame ready; Action::RestoreWindow; frame: waiting after two roundtrips;
// commit green: ready, first_pixel == GREEN_BYTES
#[test] fn a_second_minimize_gives_a_second_picture()
// minimize; frame ready; restore; minimize (each through `act`, so niri refreshes); frame ready
#[test] fn a_wrong_buffer_for_a_minimized_window_can_be_retried()
// minimize; session; frame with a 99x100 buffer: failed Some(BufferConstraints);
// frame with a 100x100 buffer: ready (not stopped)
#[test] fn a_blocked_window_stays_refused_when_minimized()
// the two rules of a_blocked_window_gets_a_stopped_session (:560); minimize "secret" and "vault":
// both sessions refused; the plain one, minimized too, accepted
#[test] fn a_title_that_becomes_blocked_while_minimized_stops_and_refuses()
// secret_rule from the start; red window "plain"; minimize; session A with one frame ready;
// set_title("secret") + commit + double_roundtrip: A's probe stopped, session_count() == 0;
// a new session refused, its frame never ready, its buffer untouched
#[test] fn a_locked_session_refuses_a_minimized_window()
// minimize; session A accepted; lock_session: A's probe stopped; a new session refused
#[test] fn a_minimized_window_that_closes_is_refused()
// minimize; session A, one frame ready; attach_null + commit: A's probe stopped, the handle closed,
// session_count() == 0, a new session refused
#[test] fn a_minimized_window_is_captured_without_any_output()
// minimize; remove the only output (as :618 does); a new session accepted, size Some((100, 100));
// its frame ready and red
#[test] fn a_minimized_window_keeps_the_scale_it_left_with()
// scale_2() config; minimize; a new session announces Some((200, 200)); its 200x200 frame is ready
#[test] fn a_minimized_child_is_captured_with_its_parent()
// red parent, child through map_window_with_parent; minimize the parent; a session on the child is
// accepted and its frame ready
```

- [ ] **Step 2:** `cargo test window_capture` fails (the two replaced tests' successors and the new
  ones; the rest of the file passes).
- [ ] **Step 3:** implement the interfaces above. Reword the comment at `:85` and the doc of
  `refresh_window_capture`.
- [ ] **Step 4:** `cargo test window_capture` passes, the untouched tests included
  (`a_restored_parent_is_judged_by_the_reloaded_rules` and its three neighbours at `:1036-1133`
  guard `U05`'s review finding 1); then the three checks.
- [ ] **Step 5:** rewrite `MELIBEA-NATIVE-MINIMIZATION.md:40-42`: a minimized window gives one
  picture per capture session; the four rules; the lock and `block-out-from` refuse as for a visible
  window; the picture has the scale the tile last had.
- [ ] **Step 6:** commit (if authorized): `Capture a minimized window once per session`.

### Task 2 (U06.2): `falloff-from`

**Files:** modify `niri-config/src/appearance.rs:1058-1090`, `:1093-1146`, `:1148-1180` and its
tests (`:1184`); `niri-config/src/lib.rs:1044-1053` and the inline snapshot at `:2124`, `:2140`,
`:2199-2209`, `:2223`; `src/render_helpers/background_effect.rs:40-75`, `:150-160`, `:223-246`,
`:381-390`; `src/render_helpers/xray.rs:82`, `:106`, `:206`, `:258`, `:268-279`;
`src/render_helpers/framebuffer_effect.rs:41`, `:72`, `:94`, `:100-132`;
`src/render_helpers/shaders/mod.rs:133-142`; `src/render_helpers/shaders/postprocess.frag:4-5`,
`:36-47`; `docs/wiki/Configuration:-Layer-Rules.md:243-247`, `:276-289`;
`docs/wiki/Configuration:-Window-Rules.md:962-966`.

**Interfaces — produces:**
- `niri_config::FalloffFrom`:
  `#[derive(knuffel::DecodeScalar, Debug, Default, Clone, Copy, PartialEq, Eq)] pub enum FalloffFrom { #[default] Corner, Left }`
  (KDL `"corner"`, `"left"`; the same derive pair as `appearance.rs:112`).
- `BackgroundEffectRule::falloff_from: Option<FalloffFrom>` (`#[knuffel(child, unwrap(argument))]`),
  `BackgroundEffect::falloff_from: Option<FalloffFrom>`, merged by adding it to the
  `merge_clone_opt!` list at `:1150`, and
  `BackgroundEffect::falloff_shape(&self) -> FalloffFrom` (`unwrap_or_default`).
- `background_effect::Options::falloff_from: FalloffFrom`, set from `effect.falloff_shape()`.
- In `background_effect.rs`:
  `#[derive(Debug, Clone, Copy, PartialEq)] pub(super) struct FalloffUniform { pub radii: [f32; 2], pub from: f32 }`,
  `FalloffUniform::scaled(self, zoom: f32) -> Self` (radii times `zoom`, `from` kept) and
  `pub(super) fn falloff_uniform(falloff: Option<(f64, f64)>, from: FalloffFrom) -> FalloffUniform`.
  The radii are computed as today; `from` is `1.` for `Left`, else `0.`, and `0.` whenever the
  falloff is off.
- `Xray::render` and `FramebufferEffect::render` take `falloff: FalloffUniform`; the two elements
  store it. `xray.rs:206` passes it unscaled, `:258` passes `falloff.scaled(zoom as f32)`. Both
  `compute_uniforms` return `[Uniform<'static>; 9]` with
  `Uniform::new("falloff", self.falloff.radii)` and `Uniform::new("falloff_from", self.falloff.from)`.
- `postprocess_and_clip` declares `UniformName::new("falloff_from", UniformType::_1f)`.
- Shader, in `niri_effect_mask`, replacing the two lines at `postprocess.frag:45-46`:

```glsl
// 0: radial from the bottom-left corner. 1: along x from the left edge.
float d = falloff_from > 0.5 ? coords.x : distance(coords, vec2(0.0, size.y));
return 1.0 - smoothstep(falloff.x, falloff.y, d);
```

  with `uniform float falloff_from;` under `uniform vec2 falloff;`.
- `falloff-from` without both radii does nothing and warns of nothing; the existing warning for a
  half-set pair stays.

- [ ] **Step 1: write the failing tests.**

```rust
// niri-config/src/appearance.rs
#[test] fn falloff_from_defaults_to_the_corner_and_merges()
// BackgroundEffect::default().falloff_shape() == FalloffFrom::Corner; after merge_with a rule that
// has falloff_from Some(Left): Left; after a second merge_with a rule that has None: still Left
#[test] fn falloff_from_parses_both_words_and_refuses_others()
// layer-rule { background-effect { falloff-from "left" } } and "corner" parse to Some(Left) / Some(Corner);
// the same in a window-rule; "right" and a bare `falloff-from` are errors
// niri-config/src/lib.rs, test `parse`: add `falloff-from "left"` under `falloff-outer 156` (:1052)
// and `falloff_from: Some(Left),` / `falloff_from: None,` to the four snapshot blocks
// src/render_helpers/background_effect.rs: extend falloff_uniform_values (:382)
// falloff_uniform(None, Left) == FalloffUniform { radii: [0., 0.], from: 0. }
// falloff_uniform(Some((150., 250.)), Left) == FalloffUniform { radii: [150., 250.], from: 1. }
// falloff_uniform(Some((94., 156.)), Corner) == FalloffUniform { radii: [94., 156.], from: 0. }
// the three existing clamping cases, with Corner, on `.radii`
#[test] fn scaling_a_falloff_keeps_its_shape()
// falloff_uniform(Some((150., 250.)), Left).scaled(0.5) == FalloffUniform { radii: [75., 125.], from: 1. }
```

- [ ] **Step 2:** `cargo test -p niri-config falloff` and `cargo test falloff` fail to compile.
- [ ] **Step 3:** implement the interfaces above.
- [ ] **Step 4:** the tests pass; `cargo test -p niri-config` whole (the snapshot); the three checks.
- [ ] **Step 5:** wiki, both rule pages: add `falloff-from` after `falloff-outer` (`"corner"`, the
  default: the two distances are measured from the bottom-left corner of the clip geometry;
  `"left"`: from its left edge, so the blur is a band); reword the two `falloff-*` lines so they
  do not say "corner" unconditionally; keep the `xray false` advice as it is (it holds for both
  shapes); in the layer-rule page add a second example, a band full to 150 and gone at 250.
- [ ] **Step 6:** commit (if authorized): `Let a background effect fade from the left edge`.

### Task 3 (U06.3): the strip's occupancy

**Files:** create `niri-config/src/minimize_shelf.rs`, `src/layout/shelf_strip.rs`,
`src/tests/minimize_shelf.rs`, `docs/wiki/Configuration:-Minimize-Shelf.md`; modify
`niri-config/src/lib.rs:35`, `:52`, `:92`, `:256-259`, its tests (`:741-777`) and the snapshot
(`:1907`); `niri-ipc/src/lib.rs:1927` and its tests; `niri-ipc/src/state.rs:12`, `:34-59`,
`:117-141`, tests; `src/layout/mod.rs` (module list; a method beside `monitors()` `:2365`);
`src/layout/monitor.rs:2083`; `src/layout/workspace.rs:1775`; `src/layout/scrolling.rs:2414`;
`src/ipc/server.rs:176-215`, `:1188`; `src/ipc/client.rs:548`; `src/niri.rs:859`;
`src/tests/mod.rs`; `src/tests/drop_zone.rs` (visibility of helpers only); `docs/wiki/IPC.md:31`,
`docs/wiki/_Sidebar.md:38`, `docs/mkdocs.yaml:108`.

**Interfaces — produces:**
- Config:
  `#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)] pub struct MinimizeShelf { #[knuffel(child, unwrap(argument))] pub width: FloatOrInt<1, 65535> }`,
  `Config::minimize_shelf: Option<MinimizeShelf>`, decoded in its own `"minimize-shelf"` arm like
  `"minimize-drop-zone"`. `width` is required.
- `niri_ipc::Event::MinimizeShelfChanged { output: String, covered: bool }`, the last variant, with
  the doc "Only sent while the `minimize-shelf` config block is set".
- `niri_ipc::state::MinimizeShelfState { pub covered: BTreeMap<String, bool> }` (`Debug, Default`),
  field `EventStreamState::minimize_shelf`, replicated and applied last. `replicate()` gives one
  event per entry in key order; `apply` inserts.
- `shelf_strip::strip(width: f64, view_size: Size<f64, Logical>, working_area: Rectangle<f64, Logical>) -> Rectangle<f64, Logical>`:
  x `0`, y `working_area.loc.y`, width `min(width, view_size.w)`, down to `view_size.h`; never a
  negative size.
- `shelf_strip::covers(strip: Rectangle<f64, Logical>, tile: Rectangle<f64, Logical>) -> bool`: the
  two overlap in an area above zero; touching edges do not cover.
- `ScrollingSpace::settled_tile_rects(&self) -> impl Iterator<Item = Rectangle<f64, Logical>> + '_`
  (decision D5; the size is `Tile::tile_size()`), and
  `Workspace::settled_tile_rects(&self)` of the same type: floating
  (`tiles_with_offsets()`, `tile_size()`) chained with scrolling.
- `Monitor::minimize_shelf_covered(&self, width: f64) -> bool` and
  `Layout::minimize_shelf_covered(&self, width: f64) -> impl Iterator<Item = (String, bool)> + '_`
  (output name, value; empty without outputs).
- `State::ipc_refresh_minimize_shelf(&mut self)` (`pub`), called in `State::refresh` after
  `ipc_refresh_layout()`. Without the block it empties the state part and sends nothing. With it:
  entries of outputs that are gone are removed with no event; each new or changed value is applied
  to the state and sent.
- Test side: `#[cfg(test)] IpcServer::shelf_record(&self, output: &str) -> Option<bool>` and
  `IpcServer::replicated_for_test(&self) -> Vec<Event>`; in `src/tests/drop_zone.rs` make
  `fixture`, `map_window`, `visible_window`, `drag`, `release` and `Evs` `pub(super)`.
- `niri msg event-stream` prints `Minimize shelf on {output}: covered {covered}`; the `match` at
  `src/ipc/client.rs:485-560` is exhaustive.

- [ ] **Step 1: write the failing tests.** Headless outputs are named `headless-<n>`; mapped windows
  are 100×100 unless a size is given; the default gap is 16, so the first column of a non-centred
  layout has its tile at x 16.

```rust
// niri-config/src/lib.rs
#[test] fn minimize_shelf_block_parses()          // "minimize-shelf { width 250; }": Some, width.0 == 250.
#[test] fn an_absent_minimize_shelf_block_gives_none()
#[test] fn invalid_minimize_shelf_values_are_errors()
// width 0; width -1; width 70000; `minimize-shelf {}`; width "wide"; two minimize-shelf blocks
// test `parse`: add the block to the text and `minimize_shelf: Some(MinimizeShelf { width: FloatOrInt(250.0) })`
// to the snapshot after minimize_drop_zone

// niri-ipc/src/lib.rs
#[test] fn minimize_shelf_changed_uses_the_documented_wire_form()
// serializes to {"MinimizeShelfChanged":{"output":"DP-1","covered":true}} and parses back to the same fields
// niri-ipc/src/state.rs
#[test] fn the_shelf_state_keeps_one_value_per_output_and_replicates_by_name()
// apply DP-2 true, DP-1 false, DP-2 false (each returns None): replicate() is [DP-1 false, DP-2 false];
// EventStreamState::default().replicate() has no MinimizeShelfChanged

// src/layout/shelf_strip.rs
#[test] fn the_strip_runs_from_the_working_area_s_top_to_the_output_s_bottom()
// strip(250., (2560, 1440), working area (0, 40, 2560, 1400)) == (0, 40, 250, 1400)
#[test] fn a_strip_wider_than_the_output_is_the_whole_output()   // width 65535. on 1920x1080: w 1920
#[test] fn overlap_covers_and_touching_does_not()
// strip (0, 40, 250, 1400): tile (16, 56, 100, 100) covers; (250, 56, 100, 100) does not;
// (249.5, 56, 100, 100) covers; (-300, 56, 300, 100) does not; (16, 0, 100, 40) does not (under the bar);
// (0, 0, 2560, 1440) covers; a tile of zero size does not

// src/tests/minimize_shelf.rs — helpers: `shelf_config(extra: &str) -> Config` parsing
// "minimize-shelf { width 250; }" plus `extra`; `CENTRED` = r#"layout { center-focused-column "always"; }"#;
// `shelf_events_since(f, rx) -> Vec<Event>` (calls ipc_refresh_minimize_shelf, keeps MinimizeShelfChanged);
// `covered(f, output) -> Option<bool>` (refresh, then shelf_record)
#[test] fn without_the_block_nothing_is_sent_and_nothing_is_kept()
// Config::default(), one window: no event, covered == None, replicated_for_test() has no shelf event
#[test] fn an_empty_output_is_reported_free_once()
// events == [headless-1 false]; a second refresh sends nothing
#[test] fn a_window_at_the_left_edge_covers_the_strip()        // not centred: [headless-1 false], then after mapping [headless-1 true]
#[test] fn a_centred_column_leaves_the_strip_free()            // CENTRED: Some(false)
#[test] fn the_value_follows_the_view_s_target()
// CENTRED, two windows 800 wide, the second focused: Some(true) (the first reaches x 544);
// Action::FocusColumnLeft, then a refresh with no animation completed: Some(false)
#[test] fn a_floating_window_counts_like_a_tiled_one()
// CENTRED; toggle_window_floating(None): Some(false); MoveFloatingWindow x SetFixed(100.) y SetFixed(300.): Some(true);
// x SetFixed(250.): Some(false); x SetFixed(249.): Some(true)
#[test] fn a_fullscreen_window_covers_the_strip()
// CENTRED: Some(false); Action::FullscreenWindow and the configure dance of src/tests/fullscreen.rs: Some(true)
#[test] fn a_workspace_switch_reports_the_new_workspace_at_once()
// not centred: Some(true); Action::FocusWorkspaceDown: Some(false); FocusWorkspaceUp: Some(true)
#[test] fn the_moved_window_does_not_count()
// not centred: Some(true); drag (960, 540) -> (600, 300): Some(false); release: Some(true)
#[test] fn the_overview_does_not_change_the_value()            // Some(true); toggle_overview(): no event
#[test] fn each_output_has_its_own_value()
// outputs 1 and 2, a window on 1: events {headless-1 true, headless-2 false}
#[test] fn outputs_that_go_are_forgotten_and_new_ones_reported()
// remove output 2: no event, covered(headless-2) == None; remove output 1: no event, no panic,
// replicated_for_test() has no shelf event; add_output(3, ..): [headless-3 false]
#[test] fn a_reload_adds_changes_and_removes_the_block()
// start without the block, one window not centred; reload with it: [headless-1 true];
// reload with width 10: [headless-1 false]; reload without it: no event, covered == None
#[test] fn a_new_stream_client_gets_every_output()
// two outputs: replicated_for_test() holds exactly [headless-1 .., headless-2 ..] as shelf events, in that order
```

- [ ] **Step 2:** `cargo test -p niri-config minimize_shelf`, `cargo test -p niri-ipc shelf` and
  `cargo test shelf` fail to compile.
- [ ] **Step 3:** implement the interfaces above. If a fixture default makes one of the numbers
  above wrong (a gap, a column width), keep the scenario and its expected values of `covered`,
  change the size, and say so in the evidence.
- [ ] **Step 4:** the tests pass; the three checks.
- [ ] **Step 5:** wiki. New page `Configuration:-Minimize-Shelf.md`, in the shape of the drop-zone
  page: the block and `width` (required, 1 to 65535, logical pixels, off by default); what the strip
  is; the event with its JSON line; what counts (tiled, floating and fullscreen windows of the
  active workspace at the settled view) and what does not (the window being moved, the overview,
  layer surfaces); that it is sent for every output when a stream starts and on each change, never
  without the block, and that an output that goes sends nothing. Link it from `_Sidebar.md`,
  `mkdocs.yaml` and the sentence at `IPC.md:31`.
- [ ] **Step 6:** commit (if authorized): `Report whether a window covers the minimize shelf`.

### Task 4 (U06.4): the drop's destination

**Files:** modify `niri-ipc/src/lib.rs:343` (after `RestoreWindow`), `:1464-1478` and its tests;
`niri-config/src/binds.rs:234`, `:540`, test near `:1288`; `src/input/mod.rs:918-925`, `:944-946`,
`:1158`; `src/layout/mod.rs:350` (field), `:884-893` and `:910` (both constructors), `:1031`,
`:3634`, `:5292-5325`; `src/ipc/server.rs:785-808` and its test module (`:1366`);
`src/tests/drop_zone.rs`; `docs/wiki/Configuration:-Minimize-Drop-Zone.md` (the "Travel" section
and its last line, `:77`).

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces: `Action::SetMinimizeDropAnchor { #[cfg_attr(feature = "clap", command(flatten))] anchor: BubbleAnchor }`
  and `Action::ClearMinimizeDropAnchor { #[cfg_attr(feature = "clap", arg(long))] output: String }`.
  `BubbleAnchor` gains `#[cfg_attr(feature = "clap", derive(clap::Args))]` with
  `arg(long)` on each field and `allow_hyphen_values = true` on `x` and `y`. CLI:
  `niri msg action set-minimize-drop-anchor --output DP-1 --x 20 --y 300 --width 160 --height 108`.
- `niri_config::Action::SetMinimizeDropAnchor(niri_ipc::BubbleAnchor)` and
  `ClearMinimizeDropAnchor(String)`, both `#[knuffel(skip)]`, with their `From` arms.
- `Layout::set_minimize_drop_anchor(&mut self, anchor: &niri_ipc::BubbleAnchor) -> bool`: `false`,
  storing nothing, unless `anchor.is_well_formed()` and a monitor has that exact output name;
  otherwise it replaces the output's rectangle.
  `Layout::clear_minimize_drop_anchor(&mut self, output: &str)`.
  `#[cfg(test)] Layout::minimize_drop_anchor(&self, output: &str) -> Option<Rectangle<f64, Logical>>`.
- `interactive_move_drop_transition` uses the stored rectangle of the monitor under the pointer
  when there is one, else `drop_zone::anchor(zone, mon.view_size())`; the rest is unchanged.
- `Layout::remove_output` removes the output's entry; `Layout::update_config` clears all.
- `do_action`: the two variants join `EnterBindingMode | ExitBindingMode` in the `!matches!` at
  `:918-925`. `do_action_inner`: `touch.cancel(self)` (`:944-946`) is skipped for the two variants.
  While the session is locked they do nothing, as every action not in `allowed_when_locked`.
- `validate_action` returns `Err` for a `SetMinimizeDropAnchor` whose anchor is not well formed.
- The fork never clears an anchor when a move ends; the shell does.

- [ ] **Step 1: write the failing tests.** In `src/tests/drop_zone.rs` the zone is the file's
  `zone()` (anchor 40×40 at x 65, y -105), so on 1920×1080 the configured target is
  `Rectangle::new((65., 975.).into(), (40., 40.).into())`; a workspace at rest draws at the output's
  origin, so a resolved anchor equals the output-local rectangle. `SET` is
  `BubbleAnchor { output: "headless-1".into(), x: 20., y: 300., width: 160., height: 108. }`.

```rust
// niri-ipc/src/lib.rs
#[test] fn minimize_drop_anchor_actions_round_trip()
// {"SetMinimizeDropAnchor":{"anchor":{"output":"DP-1","x":20.0,"y":300.0,"width":160.0,"height":108.0}}}
// and {"ClearMinimizeDropAnchor":{"output":"DP-1"}}: exact strings, and from_str gives the same Action
// niri-config/src/binds.rs
#[test] fn the_drop_anchor_actions_convert_from_ipc()
// src/ipc/server.rs
#[test] fn an_ill_formed_drop_anchor_is_refused()
// validate_action is Err for width 0., for x NaN, for an empty output; Ok for a usable one and for
// ClearMinimizeDropAnchor { output: String::new() }

// src/tests/drop_zone.rs
#[test] fn a_drop_travels_to_the_anchor_the_shell_set()
// run_ipc_action(SetMinimizeDropAnchor { SET }); drag into the zone (50, 1060):
// interactive_move_drop_transition() == Anchored((20, 300) 160x108); release: minimized
#[test] fn after_a_clear_the_drop_travels_to_the_configured_anchor()   // Anchored((65, 975) 40x40)
#[test] fn the_anchor_stays_after_the_move_until_it_is_cleared()
// set; drag; release outside the zone: minimize_drop_anchor("headless-1") is still Some
#[test] fn an_anchor_for_another_output_is_not_used()
// outputs 1 and 2; set one for headless-2; a drop on output 1: Anchored((65, 975) 40x40)
#[test] fn an_anchor_for_an_unknown_output_is_not_stored()
// set for "DP-9": set_minimize_drop_anchor returns false; minimize_drop_anchor("DP-9") == None
#[test] fn an_ill_formed_anchor_is_not_stored()
// width 0., x NaN, empty output, through Layout::set_minimize_drop_anchor: false, nothing stored;
// an earlier good anchor of headless-1 is still there
#[test] fn an_anchor_outside_the_output_gives_the_generic_transition()
// set (5000, 300) 160x108; drag into the zone: Generic; release: minimized
#[test] fn removing_the_output_forgets_its_anchor()
// outputs 1 and 2; set for headless-2; remove output 2: None
#[test] fn a_reload_forgets_the_anchor_in_the_middle_of_a_move()
// set; drag into the zone; reload_config(Ok(config_with_zone())): the move goes on
// (interactive_move_pointer().is_some()), the transition is Anchored((65, 975) 40x40); release: minimized
#[test] fn setting_the_anchor_does_not_end_a_move()
// drag into the zone; run_ipc_action(set), then run_ipc_action(clear):
// interactive_move_pointer().is_some() and interactive_move_in_drop_zone() after each
#[test] fn an_anchor_action_does_not_leave_a_binding_mode()
// config_with_zone plus a binding mode "pick" with exit-on-action=true (syntax: niri-config/src/binds.rs:890-925);
// do_action(Action::EnterBindingMode(..), false); run_ipc_action(set): niri.binding_mode is still Some("pick")
```

- [ ] **Step 2:** the three `cargo test` runs fail to compile.
- [ ] **Step 3:** implement the interfaces above. The compiler names every other exhaustive `match`
  over the two `Action` enums; none was found beyond the ones listed.
- [ ] **Step 4:** the tests pass, with the whole of `drop_zone` and `window_transition`; the three
  checks.
- [ ] **Step 5:** wiki, drop-zone page: the two actions with their JSON and CLI forms; a drop on an
  output travels to the last rectangle set for it, else to `anchor`; the rectangle is forgotten when
  the output goes and when the configuration reloads, not when a move ends; an unusable rectangle is
  an error reply; replace "niri does not remember the zone's anchor".
- [ ] **Step 6:** commit (if authorized): `Let the shell set where a dropped window travels`.

### Task 5 (U06.5): nest checks and notes

**Files:** modify `MELIBEA-NATIVE-MINIMIZATION.md` ("Nested evidence", "Known gaps"); fill the
`## Evidence

Executed 2026-11-30 by one session (Fable 5.2, medium) with one subagent per task; no reviewer per
task, the session read each diff.

### Commits (`git log 616541b1..HEAD`, branch `u06-minimized-shelf`, local only)

| Commit | Subject | Written by |
|---|---|---|
| `84fe9eb8` | Capture a minimized window once per session | U06.1, Fable 5.2 |
| `df5ff1bd` | Let a background effect fade from the left edge | U06.2, Sonnet 5.5 |
| `fa5e3cba` | Report whether a window covers the minimize shelf | U06.3, Sonnet 5.5 high |
| `08485259` | Let the shell set where a dropped window travels | U06.4, Sonnet 5.5 |
| `47d9597e` | Note the nest evidence of the minimize shelf support | U06.5, Sonnet 5.5 |
| `6ee1dc46` | Tidy the minimize shelf support after the tasks | session, `/simplify` |
| `331b38fd` | Say what an anchor for an unknown output does | session |
| `0d4919ea` | Give a second minimize its picture with no refresh between | session, round 1 fixes |
| `2e55febc` | Correct two sentences of the minimize shelf page | session, round 2 fixes |

The commits of U06.2 to U06.4 were first made with a wrong co-author line (the session's
constraints file named Fable 5.2); the session rewrote the three messages on the local branch, same
trees (old ids `ea191850`, `54fac5c9`, `721b92e1`).

### Checks

Baseline on `616541b1`, clippy 0.1.98, cold target `~/.cache/melibea-u06-tgt` (no warm copy: the
author's word for it was not given): `cargo fmt --all --check` clean; `cargo clippy --all-targets
-- -D warnings` fails with 8 distinct upstream errors; `cargo test` 403 pass; `cargo test -p
niri-config` 34 + 1 (`wiki-parses`); `cargo test -p niri-ipc` 12.

| At | fmt | clippy | `cargo test` | `-p niri-config` | `-p niri-ipc` |
|---|---|---|---|---|---|
| U06.1 `84fe9eb8` | clean | errors = base | 415 | — | — |
| U06.2 `df5ff1bd` | clean | errors = base | 416 | 36 + 1 | — |
| U06.3 `fa5e3cba` | clean | errors = base | 433 | 39 + 1 | 14 |
| U06.4 `08485259` | clean | errors = base | 446 | 40 + 1 | 15 |
| after `/simplify` `6ee1dc46` | clean | errors = base | 446 | 40 + 1 | 15 |
| round 1 fixes `0d4919ea` | clean | errors = base | 447 | 40 + 1 | — |
| HEAD `2e55febc` (docs only since) | — | — | — | 40 + 1 | — |

"errors = base": the sorted `error` lines equal those of the baseline output. `cargo check -p
niri-ipc --features clap,json-schema` passes (U06.4).

### Nest runs

Release binary of `08485259`, four winit nests one at a time through the kit's `run.sh` (host-wide
lock, `env -i`, guard), kit copied to the session's scratchpad. Details in
`MELIBEA-NATIVE-MINIMIZATION.md` ("Nested evidence", "Known gaps").

- `niri validate`: the nest profile with `falloff-from "left"`, 150/250 and `minimize-shelf { width
  250 }` is valid; `falloff-from "right"` is refused ("expected one of `corner`, `left`").
- Capture: kitty, a GTK dialog and `glxgears` through xwayland-satellite served one picture right
  after the minimize and 10 s later; the four `hold` sessions ended `stopped`, none timed out; the
  blocked window refused visible and minimized; a capture after a restore worked; no panic; the
  only niri `WARN`s are the `login1`/`locale1` watchers of the scrubbed environment.
- Band, `xray false`: full blur to 150 logical px, none from 250; the gradient profile equals the
  spike's `q3-text-f2.png`.
- Occupancy: `MinimizeShelfChanged` in the first lines of the stream (`winit`, `false`), then
  `true` (terminal at the left edge), `false` (minimized), `true` (restored).
- Anchor: `--width 0` prints the error and exits 1; a real drag onto the zone left the window
  minimized.

### Not verified

- In a nest: the travel toward the rectangle set (the screenshots were too slow; the session looked
  at `mid-1.png`: inconclusive; two drag attempts, the first void by a probe script bug). The
  headless tests `a_drop_travels_to_the_anchor_the_shell_set` and its neighbours cover the target.
- `xray true`: the band shows blurred wallpaper instead of blurred window content, so the plan's
  expectation "the two `xray` values look alike at rest" was wrong over a window (it is what `xray`
  means). The falloff profile is the same. The overview pictures show the band over a flat
  backdrop and tell nothing: review focus 7 rests on the unit test `scaling_a_falloff_keeps_its_shape`
  and on reading `xray.rs`.
- The corner rule (`celestina-corner`) was not drawn in a nest: the spike shell has no corner
  surface. `falloff-from` absent takes the same shader branch as before (`falloff_from` 0).
- No test and no nest: a touch move that survives an anchor action; the anchor actions under a
  lock; a suspended (M12) window then minimized; a view gesture in progress; more than 56 outputs;
  an output scale change while a window is minimized; `is-active` rules on a minimized window.
- The release binary was rebuilt at HEAD after the review fixes; the nest runs were not repeated
  on it (the fix of round 1 is covered by a headless test).

### Final review (`U06.R`)

Opus 5.5, high, `/code-review`, security. Two rounds of the three allowed.

- Round 1 (`616541b1..331b38fd`): 0 critical, 0 important, 5 minor. Security of Task 1: no defect;
  the seven review-focus items hold. R1-1 a restore and a minimize in one dispatch left the
  session's flag set, so the second minimize gave `stopped` (proved by a throwaway test; the plan's
  reason for calling it unreachable was wrong: calloop runs every queued idle in one dispatch):
  fixed. R1-4, R1-5 wiki: fixed. R1-2, R1-3: by the plan, see Pending.
- Round 2 (`331b38fd..0d4919ea` only): 0 critical, 0 important, 2 minor, both sentences of the
  wiki page: fixed by the session in `2e55febc`. The fix of R1-1 holds: the rules still go first,
  one picture per minimize per session, the serial is given in one place and only grows; the new
  test fails on the old logic.

### Pending

- An anchor action while the session is locked is dropped and still answers `Handled` (R1-2).
- `SetMinimizeDropAnchor` for an output that is not connected stores nothing and answers
  `Handled` (R1-3); documented in the wiki.
- An exclusive layer surface on the left edge does not move the strip (R1-5): documented; whether
  the strip should start at the working area's left is a design question for the shell's units.
- A nest picture of the travel toward the set rectangle (a screen recording would show it).
- The scratchpad kit copy was not deleted (the subagent's `rm` was refused); it is session scratch.

### Decisions taken during execution

- Plan corrections, none to the cross-repository contract:
  - U06.2: `FalloffUniform` is `pub`, not `pub(super)`: `Xray::render` and
    `FramebufferEffect::render` are `pub` and clippy's `private_interfaces` refuses it otherwise.
    Single-line KDL blocks in tests need `;`.
  - U06.3: `PositionChange` is `niri_ipc::PositionChange`; the floating move is
    `niri_config::Action::MoveFloatingWindowById { id: None, x, y }` through `State::do_action`;
    `Evs`'s field is `pub(super)` too; `each_output_has_its_own_value` compares the last value per
    output, because mapping sends intermediate refreshes. No number changed.
  - U06.4: `niri_ipc::Action` has no `PartialEq`, so the round-trip test compares the JSON and
    matches the variants; the binding-mode test uses a KDL config; one more test parses the two CLI
    forms in process (`src/cli.rs`).
  - U06.1: the child test checks `ready` only (the child has no red buffer). Line anchors matched.
- Decision D2 changed by round 1: the session keeps `minimized_served: Option<u64>`, the serial of
  the minimize it had a picture of, and `Capturable::minimized` is that serial
  (`MinimizedTile::serial`, `Layout::minimize_serial`); `minimized_windows_with_scales` yields it
  as a third value. "A minimize, a restore and a minimize with no refresh between them" leaves "Not
  covered by a test": `a_second_minimize_with_no_refresh_between_gives_a_second_picture`.
- `/simplify` in the session: three comment lines wrapped; `shelf_record` and
  `replicated_for_test` are `#[cfg(test)]`, as the plan said.
- No per-task reviewer (the author's rule over the skill's).

### Landing

On the author's word in the session's chat ("Fusiona e instala", 2026-11-30): merged into `main`
as `07b682b5` (`git merge --no-ff`, tree equal to the branch) and installed with
`scripts/install.sh` into `~/.local/lib/celestina/niri` (`niri 26.04 (v26.04-80-g07b682b5)`); it
counts from the next login. The installed binary validates the three blocks of `CEL-D-031`. Not
pushed. `~/.config/niri/config.kdl` not edited: the author's. See `entrega-U06.md` in the session
notes.
