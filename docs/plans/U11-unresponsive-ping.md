# U11 · unresponsive ping (copy of the approved plan section, 2026-12-04)

Spec: `/home/toni/CODIGO/CELESTINA/docs/superpowers/specs/2026-12-04-celestina-third-wave-design.md` (branch `unit/suite/CEL-TRACKS-DOCS-30`, commit `e1c99843`), section "Melibea U11". Plan: `docs/superpowers/plans/2026-12-04-celestina-unresponsive-windows-plan.md` there.

## U11 · Melibea: ping and the unresponsive flag

> The execution session copies this section, from this heading to "VAL-U11", unchanged to
> `NIRI-MELIBEA/docs/plans/U11-unresponsive-ping.md` (untracked, as U07), with the line
> `# U11 · unresponsive ping (copy of the approved plan section, 2026-12-04)` and the spec path on
> top, and later appends a "State" section as U07 did.

Checks (from the worktree): `cargo +nightly fmt --all --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo test`. Record any baseline failure of `main`
before the first change.

### Task 1 (U11.1): per-client ping state and the IPC field

**Files:**
- Create: `src/window/ping.rs` (starts with `//! Pings to xdg_wm_base clients and the unresponsive
  flag they produce.`; register `pub mod ping;` in `src/window/mod.rs`)
- Modify: `niri-ipc/src/lib.rs` (`Window` after `is_suspended` at `:1741`, `MinimizedWindow` after
  `:1774`: `#[serde(default)] pub is_unresponsive: bool` with a doc line "Whether the window's
  client has not answered a ping for 5 s. Absent from a niri without the flag, which reads as
  `false`."), `niri-ipc/src/state.rs:462` (test literal)
- Modify: `src/ipc/server.rs` `make_ipc_window` (`:861`) and `make_ipc_minimized_window` (`:881`):
  `is_unresponsive: mapped.is_unresponsive()`; `ipc_refresh_windows` change test (`:1083`): add
  `|| ipc_win.is_unresponsive != mapped.is_unresponsive()`
- Modify: `src/window/mapped.rs` (beside `is_suspended` at `:633`): `pub fn is_unresponsive(&self)
  -> bool { ping::is_unresponsive(self.toplevel()) }`

**Interfaces:**
- Produces (in `src/window/ping.rs`):
  - `pub const PING_INTERVAL: Duration = 2 s`, `pub const PING_TIMEOUT: Duration = 5 s`
  - `#[derive(Debug, Default)] pub struct PingState { pending_since: Option<Duration>, last_sent:
    Option<Duration>, unresponsive: bool }` with
    `pub fn due(&self, now: Duration) -> bool` (no pending ping and `last_sent` is `None` or
    `now - last_sent >= PING_INTERVAL`), `pub fn sent(&mut self, now: Duration)`,
    `pub fn pong(&mut self) -> bool` (clears pending and the flag; returns whether the flag
    changed), `pub fn check(&mut self, now: Duration) -> bool` (sets the flag when
    `now - pending_since >= PING_TIMEOUT`; returns whether it changed),
    `pub fn is_unresponsive(&self) -> bool`
  - `fn with_state<T>(client: &ShellClient, f: impl FnOnce(&mut PingState) -> T) -> Option<T>`
    (smithay `ShellClient::with_data`, `insert_if_missing(|| RefCell::new(PingState::default()))`;
    `None` for a dead client)
  - `pub fn ping(client: &ShellClient, now: Duration)` (sends with `SERIAL_COUNTER.next_serial()`;
    `PingError::PingAlreadyPending` keeps the older `pending_since`; `DeadSurface` is ignored)
  - `pub fn pong(client: &ShellClient) -> bool`, `pub fn check(client: &ShellClient, now: Duration)
    -> bool`, `pub fn is_unresponsive(toplevel: &ToplevelSurface) -> bool`
  - `pub fn request_close(toplevel: &ToplevelSurface, now: Duration)` (`send_close()` then
    `ping(&toplevel.client(), now)`, ignoring `due`)

- [ ] **Step 1: Write the failing tests** (in-module `#[cfg(test)] mod tests`, pure `PingState`):
  `first_ping_is_due_at_once`, `next_ping_is_due_after_2s` (sent at 0 → `due(1999 ms)` false after a
  pong, `due(2000 ms)` true), `no_ping_while_one_is_pending`, `unanswered_for_5s_is_unresponsive`
  (`check(4999 ms)` false, `check(5000 ms)` true and returns `true` once, then `false`),
  `pong_clears_the_flag` (returns `true`), `pong_without_flag_reports_no_change`. In
  `niri-ipc/src/lib.rs` tests: `a_window_from_an_older_niri_is_responsive` (the existing
  `WINDOW_JSON_WITHOUT_IS_SUSPENDED` → `!is_unresponsive`) and
  `minimized_window_without_the_flag_is_responsive`.
- [ ] **Step 2:** `cargo test ping:: && cargo test -p niri-ipc responsive` → FAIL (missing items).
- [ ] **Step 3:** implement the items above; `ipc_refresh_minimized_windows` needs no change (it
  compares whole records).
- [ ] **Step 4:** same commands → PASS.
- [ ] **Step 5:** commit `Track xdg_wm_base pings per client and report unresponsive windows`.

### Task 2 (U11.2): ping the focused client, pong, close requests

**Files:**
- Modify: `src/handlers/xdg_shell.rs` (`impl XdgShellHandler for State` at `:51`): add
  `fn client_pong(&mut self, client: ShellClient) { ping::pong(&client); }` (the IPC refresh after
  the dispatch reports the change)
- Modify: `src/niri.rs` beside the 1 s timer at `:3005`: a second `Timer::from_duration(1 s)`
  whose callback runs `state.ping_tick(get_monotonic_time())` and returns
  `TimeoutAction::ToDuration(1 s)`
- Modify: `src/window/ping.rs`: `impl State { pub fn ping_tick(&mut self, now: Duration) }`: ping
  the client of `self.niri.layout.focus()` when `due(now)`; then `check(now)` the client of every
  window in `self.niri.layout.windows()` and `minimized_windows()`
- Modify: close paths, `send_close()` → `ping::request_close(toplevel, get_monotonic_time())`:
  `src/input/mod.rs:1431`, `:1443`, `:1448`, `:3099`; `src/handlers/mod.rs:550`. Layer-surface
  closes stay as they are.
- Modify: `src/tests/client.rs`: `State` gains `pub hold_pings: bool`, `pub held_pings: Vec<u32>`,
  `pub pings_seen: usize`; the `XdgWmBase` dispatch (`:872-886`) counts each ping and holds its
  serial when `hold_pings`, else pongs; `Client::release_pings(&mut self)` pongs every held serial.
- Create: `src/tests/unresponsive.rs` (register in `src/tests/mod.rs`; reuse `map_window` and the
  `ipc_window` / `ipc_minimized_window` helpers of `src/tests/suspend.rs`, moving them to a shared
  place only if both files need them)

**Interfaces:**
- Consumes: Task 1's `ping::*`.
- Produces: `State::ping_tick(&mut self, now: Duration)` (tests call it with explicit times);
  IPC records with `is_unresponsive`, which CEL-I-045 reads from `WindowOpenedOrChanged`
  (`{"WindowOpenedOrChanged":{"window":{…,"is_unresponsive":true,…}}}`) and `WindowsChanged`.

- [ ] **Step 1: Write the failing tests** in `src/tests/unresponsive.rs` (time `t0 =
  get_monotonic_time()`, ticks at explicit offsets, `f.double_roundtrip(id)` after each tick,
  `f.niri_state().ipc_refresh_layout()` before reading records):
  - `focused_client_that_answers_stays_responsive` (ticks 0..10 s every 1 s → never flagged)
  - `focused_client_is_pinged_every_2s` (ticks at 0, 1, 2, 3, 4 s → `pings_seen == 3`)
  - `silent_focused_client_turns_unresponsive_after_5s` (`hold_pings`; tick 0 → flag false at
    4.9 s, true at 5 s; `ipc_window(id).is_unresponsive` true)
  - `late_pong_clears_the_flag` (then `release_pings()`, roundtrip, refresh → false)
  - `unfocused_client_is_not_pinged` (two clients, the second focused; the first's `pings_seen`
    stays 0 over 10 s)
  - `close_request_pings_an_unfocused_client` (`run_ipc_action(Action::CloseWindow { id:
    Some(first) })` → `pings_seen == 1`; held; tick at +5 s → flagged)
  - `minimized_window_reports_the_flag` (flag, then `Action::MinimizeWindow`, →
    `ipc_minimized_window(id).is_unresponsive`)
  - `every_window_of_a_client_shares_the_flag` (one client, two windows)
- [ ] **Step 2:** `cargo test unresponsive` → FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test` (whole suite) → PASS; `cargo +nightly fmt --all --check`, `cargo
  clippy --all-targets -- -D warnings` → 0 (or the recorded baseline).
- [ ] **Step 5:** add a paragraph to `MELIBEA-NATIVE-MINIMIZATION.md` after the suspended-window
  section (`:94-105`): the ping, its 2 s and 5 s, the flag, and that Melibea never kills. Commit
  `Ping the focused client and flag a window whose client stops answering`.

### Exit

- Nest: none by default; the fixture tests prove the logic. Run one only if a reviewer finds a path
  the fixture cannot reach (nested niri, `niri msg -s <nest socket> -j windows`, never the live
  socket).
- `/simplify`, then review rounds (Fable, high, `/code-review`; at most 2). Then ask the author to
  merge into `main`, run `scripts/install.sh` and log in again.

### VAL-U11 (author, after install and a new login)

- Open a `kitty`, run `kill -STOP <its pid>` from another terminal, focus the stopped window: about
  5 to 8 s later `niri msg -j windows` shows `"is_unresponsive": true` for it. `kill -CONT` →
  `false` within 2 s. Nothing is killed.

## State 2026-12-04

Branch `U11` (worktree `NIRI-MELIBEA.worktrees/U11`), base `913b9222`, head `de1b8284`. Not merged, not installed, not pushed.
Checks: `cargo +nightly fmt --all --check` 0, `cargo clippy --all-targets -- -D warnings` 0, `cargo test` 622 passed (baseline 603).
Deviations from the plan: the 1 s timer is `#[cfg(not(test))]` (tests tick at explicit times); `ping_tick` checks `minimized_windows_with_descendants()`; `request_close` takes the `Mapped` and reads the clock.
Added by the session and the reviews: a suspended window is neither pinged nor flagged and gets a fresh 5 s on resume; while the monitors are off, the session is inactive or locked no ping goes out and pending ones do not age (the flag stays).
Reviews (Fable, high, `/code-review`): r1 0C 3I 4M, I1–I3b fixed, I3a and M1 written as known limits in `MELIBEA-NATIVE-MINIMIZATION.md`, M4 (unused bool returns) kept; r2 0C 0I 3m, m1 and m3 fixed by the session, m2 left (resuming one window clears the flag of the whole client for 5 s, rare).
Left unseen: a real hung client in the live loop (fixture only); the lock and VT paths have no test.
