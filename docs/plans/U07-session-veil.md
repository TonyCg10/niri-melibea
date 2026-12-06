# U07 · session veil (copy of the approved plan section, 2026-12-03)

Spec: /home/toni/.config/Claude/side-session-notes/local_c31537df-5b22-4e2f-a4f2-e77d53285ffa/sdd/spec.md

## U07 · Melibea: the veil and the synchronized wake

### Task 1: the veil's state machine (pure)

**Files:**
- Create: `src/ui/veil.rs` (register in `src/ui/mod.rs`)
- Test: in-module `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `pub struct Veil` with `pub fn new(config: VeilConfig, now: Duration) -> Veil` (starts in
    `Waiting`, `startup: true`)
  - `pub struct VeilConfig { pub enabled: bool, pub margin: Duration /*300 ms*/, pub wait_timeout:
    Duration /*6 s*/, pub black_cap: Duration /*8 s*/, pub startup_cap: Duration /*3 s*/, pub
    out: Duration /*350 ms*/, pub into: Duration /*500 ms*/ }` with `Default` giving those values
  - `pub enum VeilPhase { Clear, FadingOut { start: Duration }, Black { since: Duration }, Waiting
    { since: Duration, ready: HashSet<String>, shell_ready: bool, startup: bool }, FadingIn {
    start: Duration } }`
  - `pub fn fade_out(&mut self, now)` (Clear → FadingOut; no-op otherwise)
  - `pub fn sleep(&mut self, now)` (PrepareForSleep(true): same as `fade_out`)
  - `pub fn wake(&mut self, now)` (resume, session activate, `activate_monitors`: any phase →
    `Waiting { startup: false }`, ready emptied)
  - `pub fn output_ready(&mut self, name: &str, now)`, `pub fn shell_ready(&mut self, now)`,
    `pub fn fade_in_now(&mut self, now)` (`VeilIn`)
  - `pub fn advance(&mut self, now, outputs: &[String]) -> bool` (returns whether a redraw is
    needed; moves FadingOut→Black, Black→FadingIn after `black_cap`, Waiting→FadingIn when every
    name in `outputs` is ready and `margin` has passed since the last became ready (and, when
    `startup`, `shell_ready` or `startup_cap` after outputs ready), or after `wait_timeout`;
    FadingIn→Clear)
  - `pub fn alpha(&self, now) -> f32` (0 clear, 1 black, eased with `curveStandard`)
  - `pub fn reduced_motion` handling: when the config's animations are off, `out`/`into` are zero.

- [ ] **Step 1: Write the failing tests** — `fade_out_reaches_black_in_350ms`,
  `sleep_does_not_restart_a_fade_in_progress` (FadingOut at t=100, `sleep` at t=200 → alpha at
  t=450 is 1.0), `black_lifts_after_cap` (Black at t=0, `advance` at 8 s → FadingIn),
  `waiting_waits_for_every_output_then_margin` (outputs `["DP-1","DP-2","HDMI-A-1"]`, ready at
  0.9 s/1.6 s/3.2 s → still Waiting at 3.4 s, FadingIn at 3.5 s, alpha 0 at 4.0 s),
  `waiting_times_out` (one output never ready → FadingIn at 6 s), `unplugged_output_is_not_waited_for`
  (outputs list shrinks → fades), `startup_waits_for_shell_or_cap`, `veil_in_fades_now`,
  `lock_does_not_touch_veil` (no API for lock exists: assert `Black` survives `advance` calls with
  any lock state — documented by the absence of a lock hook), `disabled_veil_is_always_clear`.
- [ ] **Step 2:** `cargo test veil` → FAIL (module missing).
- [ ] **Step 3:** implement; bezier easing: reuse the crate's existing cubic-bezier helper if
  `src/animation` has one (it does for config curves), else a small solver in the module.
- [ ] **Step 4:** `cargo test veil` → PASS.
- [ ] **Step 5:** commit `Add the session veil's state machine`.

### Task 2: draw the veil and the IPC actions

**Files:**
- Modify: `niri-ipc/src/lib.rs` (new `Action::VeilOut {}` and `Action::VeilIn {}`, beside
  `SetMinimizeDropAnchor` at line ~352, with clap docs)
- Modify: `src/ipc/server.rs` (~813: fork actions handled; reply `Ok(Handled)`)
- Modify: `src/input/mod.rs` (~926/952/1167: dispatch to `Niri::veil_out()` / `veil_in()`)
- Modify: `src/niri.rs` (field `veil: Veil` beside `screen_transition` at ~512; render: one opaque
  `SolidColorRenderElement` black with `alpha` per output, placed above the session lock and the
  screen transition at ~4419-4424; `unfinished_animations_remain |= veil animating` at ~4815)
- Test: `src/tests/veil.rs` (register in `src/tests/mod.rs`), using `src/tests/fixture.rs`

**Interfaces:**
- Consumes: Task 1's `Veil`.
- Produces: IPC JSON lines `{"Action":{"VeilOut":{}}}` and `{"Action":{"VeilIn":{}}}` (exact text
  CEL-D-040 sends); `pub fn veil_out(&mut self)`, `pub fn veil_in(&mut self)` on `Niri`.

- [ ] **Step 1: failing tests** in `src/tests/veil.rs`: `veil_out_action_blacks_every_output`
  (fixture with two outputs; after 350 ms the rendered elements of each output start with an
  opaque black element), `veil_draws_above_session_lock`, `veil_in_clears`,
  `ipc_parses_veil_actions` (`niri-ipc` round trip of both lines).
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `Draw the session veil and let a client ask for it`.

### Task 3: triggers and readiness

**Files:**
- Modify: `src/dbus/freedesktop_login1.rs` (subscribe to `org.freedesktop.login1.Manager`
  `PrepareForSleep`; new variant `Login1ToNiri::PrepareForSleep(bool)`), `src/niri.rs` ~2256
  (handle it: `true` → `veil.sleep`, `false` → `veil.wake` + `queue_redraw_all`)
- Modify: `src/niri.rs` `activate_monitors` (~3107: `veil.wake` + `queue_redraw_all`)
- Modify: `src/backend/tty.rs` session `Activate` branch (~718-783: `veil.wake`), the flip path
  (`on_vblank` ~1757 / `frame_submitted` ~1884: call `niri.veil.output_ready(name, now)` on a
  completed flip) and `src/backend/winit.rs` / headless (ready on first submitted frame) so nests
  and tests behave
- Modify: `src/niri.rs` startup (`Veil::new` at construction, ~2950)
- Test: `src/tests/veil.rs`, `src/tests/suspend.rs` (existing file: extend)

- [ ] **Step 1: failing tests:** `prepare_for_sleep_true_fades_out`, `resume_waits_for_flips`
  (headless outputs report ready only after their first frame post-wake),
  `idle_power_on_waits_for_every_output`, `input_passes_while_waiting` (a key while `Waiting`
  reaches the focused test client), `redraw_all_on_wake` (every output gets a frame queued even
  with no damage).
- [ ] **Step 2–4:** fail, implement, pass.
- [ ] **Step 5:** commit `Hold the veil black until every output flips after a wake`.

### Task 4: config, nest check, docs

**Files:**
- Modify: the fork's config (`niri-config`): block `veil { off; margin-ms 300; wait-timeout-ms 6000;
  black-cap-ms 8000; startup-cap-ms 3000 }`, all optional; animations-off → reduced motion
- Create: `docs/wiki/Veil.md` (or the fork's page convention used by U06)
- [ ] **Step 1:** config parse tests (`veil_block_defaults`, `veil_off`).
- [ ] **Step 2:** nest check (one run, narrowest proof): nested niri with two outputs, `niri msg
  -s <nest socket> action veil-out` then `veil-in`; one screenshot pair. Never the live socket.
- [ ] **Step 3:** commit `Configure the session veil`.
- **Exit:** review rounds (Sonnet, high, `/code-review`), then ask the author to merge, install
  (`scripts/install.sh`) and log in again; VAL in the fork's notes: suspend and idle wake with the
  three monitors.


## State 2026-12-03

Branch `U07` (worktree `NIRI-MELIBEA.worktrees/U07`), head `d364565f`, base `be860333`. Not merged, not installed, not pushed.
Reviews: r1 (Sonnet, high) 0C 2I 6M, fixed; r2 spec met, N1 fixed by the controller, N2 (a flip of a frame from before the wake counts as ready) left. Left: DISCONNECT_HOLD may add up to 2 s of black after a wake; I1 and the transition capture have no automated test (need DRM).
Report, rulings and reviews: `/home/toni/.config/Claude/side-session-notes/local_c31537df-5b22-4e2f-a4f2-e77d53285ffa/sdd/U07-*.md`.

## VAL-U07 (author, after merge, `scripts/install.sh` and a new login)

- Suspend from the menu and wake: the three monitors stay black until the last one is ready, then fade in together; no monitor shows the desktop or the lock before the others.
- Idle power-off and wake with a key: same; the key reaches the focused window.
- Until CEL-D-040 lands, each login waits about 3 s of black (startup cap) because the shell does not send `VeilIn` yet; `veil { startup-cap-ms 0; }` avoids it.
