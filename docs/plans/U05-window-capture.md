# U05 · Window capture for the shell's thumbnails — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use
> `- [ ]`. Read `AGENTS.md` and the spec first. Large unit, four tasks, no per-task reviewer (the
> session reads each diff; `U05.R` is the gate).

**Goal:** a Wayland client can take a picture of one window, hidden workspaces included, through
`ext-image-capture-source` (foreign toplevel) and `ext-image-copy-capture`.

**Architecture:** the fork serves the foreign-toplevel source manager itself, because it has its own
foreign-toplevel list, and uses smithay for the copy-capture protocol. One rule says which window
may be captured; it is applied when a session opens, at every frame and in a sweep after each
refresh. A frame renders the window's surface tree off screen and copies it into the client's
`wl_shm` buffer.

**Tech stack:** Rust, smithay `ff5fa7d` (`wayland::image_capture_source`,
`wayland::image_copy_capture`), GLES renderer.

**Spec:** `2026-11-29-window-thumbnails-design.md` (approved by the author on 2026-11-29), §3, §5
and §7. A working throwaway prototype is `spike/spike.diff` beside this plan: it shows the wiring;
its capture code lacks every check below and must not be copied as is.

## Global constraints

- Worktree `../NIRI-MELIBEA.worktrees/u05-window-capture`, branch `u05-window-capture` from `main`.
  Do not touch `main`'s working tree. The worktree `…/u05` holds the spike: leave it.
- Task 1 starts by copying this plan to `docs/plans/U05-window-capture.md` and the spec beside it, in
  the new worktree. `docs/plans/` stays untracked, as on `main`.
- Commits only if the author authorized them in chat when approving this plan; then English
  subjects on the unit's branch. Never push, merge, run `scripts/install.sh` or edit
  `~/.config/niri/config.kdl`.
- Cargo: `CARGO_TARGET_DIR=~/.cache/melibea-u05-tgt` (exists, release deps built). Never `/tmp`.
- Checks before a task is done: `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- New fork files start with a `//!` line. Upstream files gain only wiring; do not reformat them.
- Nested niri only. Never `niri msg` or `celestina` from a tool shell; never `pkill` by name.
- Globals: `ext_foreign_toplevel_image_capture_source_manager_v1` and
  `ext_image_copy_capture_manager_v1`, hidden from restricted clients. No output capture source.
- Capturable window, one function: session fully unlocked (`LockState::Unlocked` only), window in
  the layout (not closed, not minimized), on a monitor (an output exists), no `block-out-from` of
  either value, size above zero.
- Buffer: `wl_shm` `Argb8888` only; width and height exact; stride at least `4 * width`; transform
  normal; no DMA-BUF.
- Content: surface tree clipped to the window geometry, rendered for `RenderTarget::Screencast`, no
  popups, borders, shadows, rounding, opacity rule, background effect or cursor.
- No config option, no IPC change. No pixels, titles or app ids in any log line.

## Review focus

1. A title change that makes a block rule match, followed by a capture before the next refresh: no
   pixels (Task 3).
2. A buffer at a non-zero pool offset or with a wider stride: only its own bytes are written
   (Task 2).
3. Window size or output scale changed since the constraints: `buffer_constraints`, then new
   constraints (Task 2).
4. Session or client destroyed with a frame pending: state cleaned, no panic (Task 3).
5. The last output removed with a session open: stopped (Task 3).

## Files

| File | Responsibility |
|---|---|
| `src/protocols/toplevel_capture_source.rs` (new) | The source manager global and its dispatch |
| `src/handlers/window_capture.rs` (new) | State, smithay handlers, the rule, sessions, pacing, sweep |
| `src/render_helpers/window_capture.rs` (new) | Render one window and copy it into a `wl_shm` buffer |
| `src/tests/window_capture.rs` (new) | A capture test client and every headless test |
| `src/protocols/foreign_toplevel.rs`, `src/protocols/mod.rs`, `src/handlers/mod.rs`, `src/handlers/compositor.rs`, `src/render_helpers/mod.rs`, `src/niri.rs`, `src/tests/mod.rs`, `src/tests/fixture.rs` | Wiring |

---

### Task 1 (U05.1): globals, source and sessions

**Files:** create `src/protocols/toplevel_capture_source.rs`, `src/handlers/window_capture.rs`,
`src/tests/window_capture.rs`; modify the wiring files (not `compositor.rs`).

**Interfaces — produces:**
- `ForeignToplevelManagerState::identifier_of(&self, handle: &ExtForeignToplevelHandleV1) -> Option<MappedId>`
- `pub struct CaptureWindow(pub MappedId)`, stored in the `ImageCaptureSource`'s user data; a source
  for an unknown handle carries none.
- `pub trait ToplevelCaptureSourceHandler { fn toplevel_window(&self, handle: &ExtForeignToplevelHandleV1) -> Option<MappedId>; }`
  and `ToplevelCaptureSourceState::new<D, F>(display: &DisplayHandle, filter: F)` with
  `F: Fn(&Client) -> bool + Send + Sync + 'static`.
- `pub struct WindowCapture { pub copy: ImageCopyCaptureState, sessions: Vec<CaptureSession> }`, field
  `Niri::window_capture`.
- `struct CaptureSession { session: Session, window: MappedId, pending: Option<Frame>, served: bool, dirty: bool }`.
  `session` stays declared before `pending`: dropping the entry then fails the pending frame with
  `stopped` instead of `unknown`.
- `State::capturable_window(&self, id: MappedId) -> Option<(Size<i32, Physical>, Scale<f64>)>`: the
  rule of the global constraints; size is the window geometry size at the monitor output's
  fractional scale (`to_physical_precise_round`).
- `capture_constraints` returns `None` (smithay then sends `stopped`) unless the source carries a
  capturable window; otherwise `{ size, shm: vec![Argb8888], dma: None }`. `new_session` stores the
  entry; `session_destroyed` drops it and calls `copy.cleanup()`. `frame` drops the frame for now.
- Both globals use `client_is_unrestricted` from `Niri::new`.
- Test side: `Fixture::add_restricted_client(&mut self) -> ClientId`; in the test file a `Capture`
  harness with its own registry binding (`display.get_registry` with its own user-data type, no
  change to `client::State`): foreign-toplevel handles by identifier, `session(identifier)` giving a
  probe `{ size: Option<(u32, u32)>, formats: Vec<wl_shm::Format>, done: u32, stopped: bool }`.

- [ ] **Step 1: write the failing tests** (headless output 1920×1080; a window of 100×100 mapped as in
  `src/tests/suspend.rs`):

```rust
#[test] fn the_capture_globals_are_hidden_from_restricted_clients()
// unrestricted client sees both interface names exactly once, version 1; restricted client sees neither;
// neither sees "ext_output_image_capture_source_manager_v1"
#[test] fn a_session_announces_the_window_s_size()
// size Some((100, 100)), formats [Argb8888], done 1, stopped false
#[test] fn the_size_follows_the_output_scale()
// config `output "headless-1" { scale 2.0 }`: size Some((200, 200))
#[test] fn a_blocked_window_gets_a_stopped_session()
// two rules: match title="secret" block-out-from "screencast"; match title="vault" block-out-from "screen-capture":
// both stopped true, size None; a third untitled window is not stopped
#[test] fn a_minimized_window_gets_a_stopped_session()
// minimize through State::run_ipc_action; the handle bound before still exists; its session is stopped
#[test] fn a_locked_session_refuses_capture()
// a test client calls ext_session_lock_manager_v1.lock; after the roundtrip a new session is stopped
#[test] fn a_window_without_an_output_gets_a_stopped_session()
// remove the only output (as src/tests/remove_output.rs does); stopped
#[test] fn a_closed_window_s_handle_gets_a_stopped_session()
```

- [ ] **Step 2:** `cargo test window_capture` fails (compile errors, then assertions).
- [ ] **Step 3:** implement the interfaces above.
- [ ] **Step 4:** `cargo test window_capture` passes; then the three checks.
- [ ] **Step 5:** commit (if authorized): `Offer window capture sources and sessions`.

### Task 2 (U05.2): frames and pacing

**Files:** create `src/render_helpers/window_capture.rs`; modify `src/handlers/window_capture.rs`,
`src/handlers/compositor.rs`, `src/render_helpers/mod.rs`, tests.

**Interfaces:**
- Consumes: Task 1.
- Produces: `pub fn render_window_to_shm(renderer: &mut GlesRenderer, mapped: &Mapped, size: Size<i32, Physical>, scale: Scale<f64>, buffer: &WlBuffer) -> Result<(), CaptureError>`
  with `pub enum CaptureError { Buffer, Render(anyhow::Error) }`. Elements from
  `mapped.render_normal` at location `(0, 0)`, alpha 1, `xray: None`; `render_and_download` in
  `Argb8888`; drawn in reverse push order. `Buffer` when the buffer is not shm, not `Argb8888`, not
  exactly `size`, has `stride < 4 * width`, a negative offset, or
  `offset + stride * height > pool length` (computed with checked arithmetic). Copy row by row to
  `ptr + offset + y * stride`, `4 * width` bytes each; padding is left untouched.
- `State::window_capture_committed(&mut self, window: MappedId)`: marks the window's sessions dirty
  and serves their pending frames. Called in `CompositorHandler::commit` after
  `layout.update_window` on both paths of a mapped window (toplevel root; subsurface), not for
  popups.
- Frame handling, in order: unknown session → `fail(Stopped)`; window not capturable → drop the
  entry (stops the session); a frame already pending → fail the new one with `Unknown`; `served &&
  !dirty` → keep it pending; else serve.
- `frame_aborted` (the client destroyed a pending frame) clears that session's `pending`.
- Serving (from `frame` or from a commit) applies the rule first, dropping the entry if the window is
  no longer capturable. Then: current size differs from the session's constraints → `update_constraints` and
  `fail(BufferConstraints)`; `CaptureError::Buffer` → `fail(BufferConstraints)`; render error or no
  renderer → `fail(Unknown)`; success →
  `success(Transform::Normal, Some(vec![full buffer rectangle]), get_monotonic_time())`, then
  `served = true`, `dirty = false`.
- One `debug!` line per served frame: window id, width, height, microseconds.
- Test side: `ShmBuffer::new(width, height, stride, offset, format)` over a `libc::memfd_create`
  file, pool larger than the buffer allowed, `bytes()` reads the whole pool; a frame probe
  `{ ready: bool, failed: Option<FailureReason>, damage: Vec<(i32, i32, i32, i32)> }`; a helper that
  maps a window with a `create_u32_rgba_buffer` colour. Tests that render call
  `add_renderer()` as `src/tests/animations.rs` does.

- [ ] **Step 1: write the failing tests:**

```rust
#[test] fn a_frame_holds_the_window_s_pixels()
// opaque red 100x100: ready, damage [(0, 0, 100, 100)], first pixel bytes [0, 0, 255, 255], last pixel the same
#[test] fn a_wider_stride_and_an_offset_are_filled_row_by_row()
// stride 416, offset 64, pool 64 + 416*100 + 32, pool pre-filled 0xAA: ready; every row's first 400 bytes red;
// the 64 leading bytes, each row's 16 padding bytes and the 32 trailing bytes still 0xAA
#[test] fn a_wrong_buffer_fails_with_buffer_constraints()
// 101x100, 99x100, Xrgb8888: each failed Some(BufferConstraints), pool untouched
#[test] fn a_resized_window_sends_new_constraints()
// set_size(150, 100) and commit after the session opened; a 100x100 frame fails BufferConstraints;
// the probe's size becomes Some((150, 100)) and done 2
#[test] fn a_second_frame_waits_for_a_commit()
// first ready; second: neither ready nor failed after two roundtrips; attach a green buffer and commit: ready, first pixel [0, 255, 0, 255]
#[test] fn a_commit_before_the_request_serves_at_once()
// first ready; commit green; then request: ready without further commits
#[test] fn a_second_pending_frame_fails()
// served once; frame A pending; frame B (A not destroyed): B failed Some(Unknown), A still pending
#[test] fn a_destroyed_pending_frame_makes_room_for_another()
// frame A pending; destroy A; frame B: not failed, ready after the next commit
#[test] fn a_suspended_window_gives_its_last_frame()
// SetWindowSuspended true: ready, red pixels
```

- [ ] **Step 2:** run, see them fail. **Step 3:** implement. **Step 4:** tests and the three checks.
- [ ] **Step 5:** commit (if authorized): `Copy a window's picture into a capture frame`.

### Task 3 (U05.3): stop what stops being allowed

**Files:** modify `src/handlers/window_capture.rs`, `src/niri.rs`, tests.

**Interfaces:**
- Produces: `State::refresh_window_capture(&mut self)`, drops every entry whose window is not
  capturable; called in `State::refresh` right after `self.niri.refresh_window_rules()`. Returns at
  once when there is no session.
- `frame()` calls `self.niri.refresh_window_rules()` before applying the rule, and so does
  `capture_constraints` (`new` sessions must not see stale rules either); a commit that serves a
  pending frame does the same.

- [ ] **Step 1: write the failing tests** (each: a served session with a frame pending, then the
  event; expect session `stopped` and the pending frame `failed Some(Stopped)` with no commit and no
  new request):

```rust
#[test] fn minimizing_stops_the_session()
#[test] fn a_rule_that_starts_to_match_stops_the_session()   // set_title("secret") + commit
#[test] fn locking_stops_the_session()
#[test] fn unmapping_stops_the_session()
#[test] fn removing_the_last_output_stops_the_session()
#[test] fn a_title_blocked_a_moment_ago_yields_no_pixels()
// set_title("secret") and create_session + capture sent in one flush, no roundtrip between:
// never ready, pool untouched. `title_changed` already recomputes rules, so this guards it and may
// pass before step 3; the explicit refresh covers the triggers that only set a flag
#[test] fn destroying_the_session_or_the_client_with_a_pending_frame_cleans_up()
// destroy the session: Niri::window_capture holds no entry; drop a second client's connection: none either
```

Add `#[cfg(test)] pub fn session_count(&self) -> usize` on `WindowCapture` for the last test.

- [ ] **Step 2:** run, see them fail. **Step 3:** implement. **Step 4:** tests and the three checks.
- [ ] **Step 5:** commit (if authorized): `Stop captures of windows that may no longer be seen`.

### Task 4 (U05.4): nest check and notes

**Files:** modify `MELIBEA-NATIVE-MINIMIZATION.md` only if minimization behaviour needs a line;
append an `## Evidence` section to `docs/plans/U05-window-capture.md`.

- [ ] **Step 1:** `cargo build --release --locked`.
- [ ] **Step 2:** copy `spike/kit` and `spike/client` (beside this plan) into this session's
  scratchpad; point `S`, `CELESTINA_NEST_NIRI` at it and at the new binary; drop the scale-override
  steps; keep the guards, the host-wide nest lock, the short private runtime directory and `env -i`.
- [ ] **Step 3:** run once, in the background. Expected: both globals version 1; the eight unblocked
  windows (four kitty, three GTK, Zen) `ready`, also after more than 2 minutes hidden, with ages of
  at most about 2.5 s; `blk-cast` and `blk-capture` `session-stopped` (no black picture); after the
  minimize step that window `session-stopped`; no panic or `WARN` from niri's own targets in
  `niri.log`; the `debug!` timings within the spec's §3 range; no leftover process or `m5.*` runtime
  directory.
- [ ] **Step 4:** read two dumped pictures to confirm they show the windows; write results, and what
  stayed unverified, in the evidence section. Pictures of test windows stay in the scratchpad.

## After the tasks

1. `/simplify` on the unit's diff, in the session, without subagents; rerun the three checks.
2. `U05.R · Revisión final`: `/code-review` high on the branch diff, on a model different from the
   implementers'. It exposes window content, so it counts as security: at most 3 rounds.
3. Report to the author what is ready to land. Install and merge wait for the author's word; the
   installed compositor counts from the next login.

## Model table (heuristic estimate)

| Chunk | Model / effort | Why |
|---|---|---|
| Session (controller, reads each diff) | Opus 5.5 / medium | Judges security-relevant diffs |
| U05.1 globals and sessions | Sonnet 5.5 / medium | Clear interfaces and tests |
| U05.2 frames and pacing | Opus 5.5 / medium | Shared memory writes, frame lifetimes |
| U05.3 stops | Sonnet 5.5 / medium | Small, tests pin each case |
| U05.4 nest check | Sonnet 5.5 / medium | Runs the existing kit |
| U05.R final review | Fable 5.2 / high | Not an implementer; security |

## Evidence

### Commits (`git log 84c63d84..HEAD`, branch `u05-window-capture`, local only)

| Commit | Subject |
|---|---|
| `cd7849ed` | Offer window capture sources and sessions |
| `be5e5966` | Copy a window's picture into a capture frame |
| `9158bbfa` | Stop captures of windows that may no longer be seen |
| `e9cf45a0` | Note that minimized windows cannot be captured |
| `9347d2c7` | Simplify the window capture rule and its tests |
| `8c7ae8f6` | Recompute the rules of minimized windows |
| `605fff86` | Send new capture constraints when only the scale changes |
| `7b32ba9a` | Test that a window capture keeps the picture's orientation |
| `46b078fa` | Serve the retry after new capture constraints at once |

### Checks at `46b078fa`

The first three results come from the controlling session; the nest task did not rerun them.

- `cargo fmt --all --check`: exit 0.
- `cargo test`: 403 passed.
- `cargo clippy --all-targets -- -D warnings`: **exit 101**, the 8 lints of the base only, on
  upstream lines (ledger ruling R5).
- `cargo build --release --locked` (nest task): exit 0, `niri 26.04 (v26.04-69-g46b078fa)`.

### Nest runs

Both runs of 2026-11-29: nested niri on `winit` at scale 1.5, release binary, spike kit and client
adapted, ten test windows, host-wide nest lock, private runtime directory, `env -i`, probe isolation
asserts passed. Ten capture passes: visible workspace, 4 passes after 5 to 11 s hidden, 4 passes
after more than 135 s hidden, one after minimizing `gtk-1` and suspending `plain-1`; a last pass
after all windows closed listed 0 toplevels.

The host compositor gave the nest window a different size in each run, so the window sizes differ and
the per-size timings of the two runs do not compare directly. Run 2 has the spike's sizes.

### First run, at `9158bbfa` (about 2 min 40 s)

All three globals (foreign toplevel list, source manager, copy manager) were version 1 in every pass.

| Window | Size | Result | Age in ms: visible / 5-11 s / 135 s+ / last |
|---|---|---|---|
| kitty `plain-1` (suspended before last pass) | 960x2004 | `ready` 10/10 | 900 / 200-800 / 300-1000 / 400 |
| kitty `plain-2` | 960x2004 | `ready` 10/10 | 800 / 200-800 / 300-1000 / 400 |
| kitty `plain-3` | 960x2004 | `ready` 10/10 | 800 / 200-800 / 300-1000 / 400 |
| kitty `plain-4` | 960x2004 | `ready` 10/10 | 900 / 200-800 / 300-1000 / 400 |
| GTK 4 `gtk-1` (minimized before last pass) | 960x2004 | `ready` 9/9, then `session-stopped` | 700 / 100-700 / 200-900 / none |
| GTK 4 `gtk-2` | 960x2004 | `ready` 10/10 | 700 / 100-700 / 200-900 / 300 |
| GTK 4 `gtk-3` | 960x2004 | `ready` 10/10 | 700 / 100-700 / 200-900 / 300 |
| Zen (kiosk) | 1893x2052 | `ready` 10/10 | 100 / 1200-1800 / 1300-2000 / 1300 |
| kitty `blk-cast` | none | `session-stopped` 10/10, no buffer | none |
| kitty `blk-capture` | none | `session-stopped` 10/10, no buffer | none |

Pictures: the test windows draw a red block top-left and a blue block bottom-right besides the
time stripes. The client found both blocks in place in every kitty and GTK frame. In Zen the blocks
sit at the corners of the page, right of the sidebar (checked on the 4 dumped frames), and the
sidebar text reads correctly. Pictures are upright and not mirrored; no `ready` picture was black.
The suspended kitty gave a sharp picture. Pictures stay in the session scratchpad.

Compositor time per frame, from the `debug!` line (79 frames):

| Size | Frames | min | median | p90 | max | Over 5 ms | Spec §3 median |
|---|---|---|---|---|---|---|---|
| 960x2004 (1.92 Mpx) | 69 | 1.52 ms | 1.77 ms | 10.4 ms | 12.7 ms | 16 | 1.5 ms at 1.9 Mpx |
| 1893x2052 (3.88 Mpx) | 10 | 3.75 ms | 4.13 ms | 12.8 ms | 13.0 ms | 3 | 8.0 ms at 3.8 Mpx |

Eight requests at once (17.35 Mpx) took 15.9 to 44.2 ms, median 33.8 ms, from the first frame's
start to the last frame's log line.

Against the expected results:

- Met: globals, the eight unblocked windows `ready` also after more than 2 minutes hidden, ages at
  most 2.0 s, blocked windows `session-stopped`, minimized window `session-stopped`, no panic, no
  `WARN` or `ERROR` from a niri target, no leftover process.
- **Timings, partly:** medians fit the spec, the tail does not match the spike. At 1.9 Mpx the spike
  had p90 1.8 ms and max 4.9 ms; here p90 10.4 ms and max 12.7 ms. The spec gives 28 to 33 ms for
  23.8 Mpx at once; here 17.35 Mpx took up to 44.2 ms. Cause not investigated. The load average just
  after the run was about 5 on 8 threads, with other sessions at work on the host.
- **One `WARN` outside niri:** `calloop::loop_logic: Received an event for non-existent source`, once,
  about 115 ms after the last frame of the first pass. Not seen after the other nine. Cause unknown.
  The nest logged all `WARN`s; the spike runs used the default filter, which hides this target.
- **Runtime directory left behind:** the kit's cleanup `rm -rf` failed on `m5.*/doc` ("Is a
  directory"), probably the document portal's mount still going away. Afterwards it was an empty,
  unmounted directory; removed by hand with `rmdir`.

### Second run, at `46b078fa`, the final code (13:41:41 to 13:44:20 local)

All three globals were version 1 in every pass. Same passes as the first run.

| Window | Size | Result | Age in ms: visible / 5-11 s / 135 s+ / last |
|---|---|---|---|
| kitty `plain-1` (suspended before last pass) | 960x960 | `ready` 10/10 | 900 / 300-1000 / 100-800 / 1100 |
| kitty `plain-2` | 960x960 | `ready` 10/10 | 1000 / 200-1000 / 0-800 / 1000 |
| kitty `plain-3` | 960x960 | `ready` 10/10 | 800 / 300-1000 / 0-800 / 1100 |
| kitty `plain-4` | 960x960 | `ready` 10/10 | 800 / 300-1000 / 0-800 / 1000 |
| GTK 4 `gtk-1` (minimized before last pass) | 960x960 | `ready` 9/9, then `session-stopped` | 700 / 200-900 / 0-700 / none |
| GTK 4 `gtk-2` | 960x960 | `ready` 10/10 | 700 / 200-900 / 0-700 / 1000 |
| GTK 4 `gtk-3` | 960x960 | `ready` 10/10 | 700 / 200-900 / 0-700 / 1000 |
| Zen (kiosk) | 942x1008 | `ready` 10/10 | 100 / 1300-2000 / 1100-1800 / 2100 |
| kitty `blk-cast` | none | `session-stopped` 10/10, no buffer | none |
| kitty `blk-capture` | none | `session-stopped` 10/10, no buffer | none |

Pictures: upright and not mirrored, checked as in the first run (corner blocks found by the client in
every kitty and GTK frame; Zen's blocks at the page corners on the 4 dumped frames, sidebar text
readable). No `ready` picture was black.

Compositor time per frame (79 frames), with the spike at the same sizes:

| Size | Frames | min | median | p90 | max | Over 5 ms | Spike median / p90 / max |
|---|---|---|---|---|---|---|---|
| 960x960 (0.92 Mpx) | 69 | 0.75 ms | 0.89 ms | 9.3 ms | 16.8 ms | 11 | 0.78 / 0.99 / 3.1 ms |
| 942x1008 (0.95 Mpx) | 10 | 0.85 ms | 1.00 ms | 2.6 ms | 10.6 ms | 1 | 0.89 / 2.1 / 3.6 ms |

Eight requests at once (7.40 Mpx) took 9.1 to 31.8 ms, median 16.1 ms. The last pass (7 windows,
6.48 Mpx) took 47.0 ms: three of its frames took 16.8, 15.4 and 10.6 ms.

Time the client waited for a whole pass: spike 8.2 to 11.3 ms (10 pictures, 9.24 Mpx, two of them
black), first run 16.1 to 44.5 ms, second run 9.3 to 47.2 ms.

Load average (1 / 5 / 15 min, 8 threads):

| | Before | After |
|---|---|---|
| First run | not recorded | 5.20 / 5.81 / 5.05, about 48 s after the nest ended |
| Second run | 8.79 / 7.60 / 7.03, as the nest started | 5.64 / 6.69 / 6.78, as it ended |

In the second run the 1-minute load after each pass was between 5.2 and 8.5. The spike's load is not
recorded.

Against the expected results:

- Met: globals, the eight unblocked windows `ready` also after more than 2 minutes hidden, ages at
  most 2.1 s, blocked and minimized windows `session-stopped`, no panic, no `WARN` or `ERROR` from a
  niri target, no leftover process or runtime directory.
- **Timings, partly, again:** medians fit the spec §3 range, the tail is still far above the spike's
  (max 16.8 ms for 0.92 Mpx, against 3.1 ms). Cause not investigated. These runs cannot tell host
  load from a change in the code: the load was high in the second run, unknown during the first and
  in the spike.
- **The `calloop` `WARN` appeared again,** once, about 65 ms after the last frame of the first pass,
  as in the first run. Cause unknown.
- **Cleanup:** the kit now waits for mounts under its own runtime directory before removing it. It
  waited about 0.1 s for one, then `rm -rf` succeeded and the directory was gone. This supports the
  explanation of the first run's leftover.

### Not verified

- A locked session in a nest (headless test only, right after the lock request).
- Restricted visibility with a real security-context client (headless flag only).
- In a nest: an already open session being stopped (minimize, rule change, close, output removal),
  new constraints after a resize or scale change, the wait of a second frame for a commit, a wider
  stride or pool offset. The nest client opens a new session per picture and takes one frame.
- Restore after minimize followed by a capture, in a nest.
- Real 4K, several monitors, mixed scales (the nest had one `winit` output).
- Chromium or Electron, games, Xwayland windows, fullscreen and translucent windows, popups, a
  window whose process is frozen.
- The alpha channel of the pictures (the dumps drop it).
- The Celestina shell as client, and the installed compositor.
- The fixes after the first run, in a nest: rules recomputed for minimized windows, new constraints
  on a change of scale alone, the retry after new constraints served at once (the nest client does
  none of these; see the tests).

### Final review (`U05.R`, Fable 5.2 high, another model than the implementers')

Closed after 2 of at most 3 rounds. Reports in `.superpowers/sdd/U05-window-capture/review-1.md` and
`review-2.md`.

| # | Round | Severity | Finding | Outcome |
|---|---|---|---|---|
| 1 | 1 | important, confirmed | Minimized windows kept stale window rules: after a config reload or the end of startup, a restored `block-out-from` window could be captured | fixed `8c7ae8f6`, verified in round 2 |
| 2 | 1 | nit, confirmed | A change of scale without a commit sent no new constraints and left the frame waiting | fixed `605fff86`, verified in round 2 |
| 5 | 1 | nit, confirmed | No test noticed a flipped picture | fixed `7b32ba9a`, `46b078fa` |
| N1 | 2 | nit, confirmed | After the new constraints, the retry waited for a commit | fixed `46b078fa` by the controlling session, test seen failing first, no further reviewer |
| N4 | 2 | nit, confirmed | The orientation pattern let a transposed picture pass | fixed `46b078fa`, same |

### Pending

- **3 (nit):** any commit serves a pending frame, also one without new content (spec §5 says "commits
  new content"). Needs per-surface content tracking.
- **4 (nit, not measured):** a client that always keeps a frame pending makes niri render in the
  commit handler on every commit of that window. Unrestricted clients only.
- **N2 (nit):** a second frame with a wrong-sized buffer and unchanged constraints is answered only
  at the next commit.
- **N3 (nit, confirmed):** with a block rule on `is-focused`, `is-active` or `is-active-in-column`,
  a restore and a capture read in the same loop iteration (needs the IPC socket) yield one frame
  before the next refresh stops the session. Rules on title or app id are not affected.
- **N5 (nit):** the sweep clones the constraints of every pending session at each refresh.
- A minimized window whose `open-floating` rule changes is not moved between floating and tiling.
- Smithay limits of spec §5; a client destroying its own session with a frame pending gets
  `unknown`.
- `cargo clippy -D warnings` fails on 8 upstream lines with clippy 0.1.98 (5 of them with 0.1.97).

### Decisions taken during execution

| Ruling | What | Cost if wrong |
|---|---|---|
| R1 | `CaptureSession` gained its pacing fields in the task that reads them | none |
| R2 | A frame whose window may not be captured ends `stopped`, never `unknown` | wrong failure reason |
| R3 | Any commit of the surface tree marks the sessions dirty | finding 3 |
| R4 | Rules are refreshed at session, frame and commit, plus the sweep; no other hook | finding N3 |
| R5 | The clippy gate is "no lint beyond the base's 8" | the check is not green on this toolchain |
| R6 | Minimized windows are recomputed through a new iterator, outside the floating relayer | `open-floating` changes ignored while minimized |
| R7 | Findings 3 and 4 deferred | a recorder may copy unchanged pictures and load the main thread |
| (cleanup) | The rule is the free function `capturable_window(lock_state, layout, id)`, not `State::capturable_window` | none, internal |

The controlling session ran on Sonnet 5.5, not the Opus 5.5 of the model table.

### Landing

Merged into `main` on 2026-11-29 as `616541b1`, local only, on the author's word. On the merged
tree: `cargo fmt --all --check` exit 0, `cargo test` 403 passed. Not pushed, not installed.

Installed on 2026-11-29 16:45 (local), on the author's word: `niri 26.04 (v26.04-70-g616541b1)` in
`~/.local/lib/celestina/niri`, previous binary kept as `niri.pre-u05-20261129`. The new binary
accepts the live config (`niri validate`). It takes effect at the next login; not yet seen in a
live session.
