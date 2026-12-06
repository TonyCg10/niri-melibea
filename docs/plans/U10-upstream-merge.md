# U10 · Merge upstream niri into Melibea — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use
> `- [ ]`. Read `AGENTS.md` and the design first. Large unit, six tasks, no per-task reviewer: the
> session reads each diff; `U10.R` is the gate.

**Goal:** Melibea `main` contains upstream niri up to `81367d1c` (2026-12-03) in three merge
commits, plus `531038d8` (grab-mouse-when-focused), with every Melibea feature kept and U05's
window capture rules running on upstream's ext-image-copy implementation.

**Architecture:** three staged merges (`403b283d`, `ef54ab54`, `81367d1c`) on a unit branch in its
own worktree. Each merge builds and passes fmt, clippy and tests before the next. Upstream's
structure wins every conflict; Melibea's behaviour is re-expressed on top, and Melibea's tests are
the contract. `main` moves by fast-forward after the final review, then the binary is installed.

**Tech stack:** Rust (MSRV becomes 1.88; local stable 1.98, nightly for fmt), Smithay git
(`ff5fa7d` → `54cf9c1`), git merge with `rerere`.

**Spec:** `docs/plans/U10-upstream-merge-design.md` (approved by the author on 2026-12-04).

**Approval (2026-12-04):** the author approved this plan and the model table. That approval
authorizes commits on `u10-upstream-merge`, and after `U10.R`, the fast-forward of `main` and
`scripts/install.sh` with the backup of Task 6. No push.

| Chunk | Model | Reasoning |
|---|---|---|
| Execution session (coordinates, reads diffs, `/simplify`, Task 6) | Opus 5.5 | medium |
| U10.1 · M1 | Sonnet 5.5 | medium |
| U10.2 · M2 | Opus 5.5 | high |
| U10.3 · capture rules | Opus 5.5 | high |
| U10.4 · M3 | Opus 5.5 | high |
| U10.5 · grab-mouse and nest | Sonnet 5.5 | medium |
| U10.R · final review | Fable 5.2 | high |

## Global constraints

- Repository: `/home/toni/CODIGO/NIRI-MELIBEA`, `main` = `9fe09aed`. Remote `upstream` = niri
  (`git fetch upstream` once at start; the targets below are fixed hashes, never `upstream/main`).
- Worktree `../NIRI-MELIBEA.worktrees/u10-upstream-merge`, branch `u10-upstream-merge` from
  `main`. Never touch `main`'s working tree until Task 6. Leave the `U07` and `U08` worktrees.
- `AGENTS.md`, `.code-map.toml` and `docs/plans/` are untracked in the main checkout: copy them
  into the worktree at start (they stay untracked there; never `git add` them).
- `CARGO_TARGET_DIR=~/.cache/melibea-u10-tgt`. Never `/tmp` (RAM tmpfs shared by sessions). Build
  in the normal environment, never under `env -i` (rustup lives in `~/.local/share/rustup`).
- Checks that close every task: `cargo +nightly fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`. Baseline on `9fe09aed`: 513 tests pass.
- Conflict rule: upstream's structure wins; never revert an upstream change to make a Melibea patch
  apply. Hunks from U09 cherry-picks (`git log --grep='cherry picked from' main`, and `b4c806c3`)
  resolve to upstream's version. `a6ca50da`'s hand-made `cancel_pointing_grabs()` gives way to
  upstream's `4ad20379`.
- Melibea's tests are the contract: `src/tests/{veil,lock_transition,suspend,minimize_shelf,
  drop_zone,window_capture,floating,fullscreen,secondary}.rs` and Melibea's cases in
  `src/layout/tests.rs` keep their assertions. A test may change only where it names an internal
  upstream moved and the behaviour asserted stays the same. If keeping upstream's change would
  change what a Melibea test asserts, **stop and ask the author** (through the session that
  started you, or in chat).
- Snapshots: upstream's snapshot changes in upstream's tests are accepted; a changed snapshot in a
  Melibea test is checked by hand and listed in the task report.
- Upstream files gain only what the merge needs: no reformatting, no headers. A new fork file
  starts with a `//!` line.
- Nested niri only. Never restart the author's niri, never `niri msg` or `celestina` against the
  live session, never `pkill -f "niri -c"` (kill by recorded pid), never edit
  `~/.config/niri/config.kdl` without asking.
- Commits: English subjects, on the unit branch; merge commits keep git's default message with
  the date added (`Merge commit '403b283d' (upstream 2026-09-12)`); cherry-pick with `-x`. No push.
  `scripts/install.sh` only in Task 6.
- Out of scope: the spawnserver (`e7b16514`, `6a6a6a79`, `fdc29c3c`); no new features.

## Review focus

1. Wake from suspend with one monitor inactive while the veil is up: upstream now queues the
   estimated vblank on `Niri` even for inactive monitors (`00ba46c5`, `f693a784`); the veil must
   still lift and no timer may fire twice. Pinned by `veil.rs`, `suspend.rs` unchanged plus the
   test added in Task 4.
2. A capture asked during the lock transition (lock requested, not yet confirmed, U08's
   crossfade): refused. Test in Task 3.
3. A window on a hidden workspace: still captured (the shelf and mini mission control need it);
   a minimized window: one picture per session (U06), then stopped. Tests in Task 3.
4. The author's live `config.kdl` (binding modes, `bubbles` mode, Melibea's veil and window-rule
   nodes) still parses with the merged binary after the binds rework. Check in Task 5.
5. Binding modes after the bare-modifier binds (`1b16c765`, `75db0a3c`): `Mod+B` then `S` still
   enters and fires the mode's bind; a bare `Mod` press inside a mode fires nothing unbound.
   Test in Task 2.

## Files

| Area | Files |
|---|---|
| Deleted (U05 stack) | `src/protocols/toplevel_capture_source.rs`, `src/handlers/window_capture.rs`, `src/render_helpers/window_capture.rs` |
| Kept, ported | `src/tests/window_capture.rs` (acceptance suite on upstream's globals) |
| Capture rules | `src/handlers/image_copy_capture.rs`, `src/niri.rs` (`State::refresh_image_copy_capture`) |
| Conflicts | the 32 files of the design's measurement, resolved per merge |
| Docs (Task 6, main checkout, untracked) | `AGENTS.md`, `.code-map.toml`; `../MELIBEA/AGENTS.md`, `../MELIBEA/ROADMAP.md` if they name `8ed0da4` |

---

### Task 1 (U10.1): worktree and merge M1 (`403b283d`, 2026-09-12)

12 files in conflict, ~467 lines; brings Smithay's Dispatch2 refactor (`d989e372`) and MSRV 1.87.

**Produces:** branch `u10-upstream-merge` with merge M1; U05's stack deleted; the U05 test file
parked.

- [ ] **Step 1:** create the worktree and branch, copy the untracked files, enable rerere:
  `git worktree add ../NIRI-MELIBEA.worktrees/u10-upstream-merge -b u10-upstream-merge main`;
  `cp -r AGENTS.md .code-map.toml docs ../NIRI-MELIBEA.worktrees/u10-upstream-merge/`;
  `git -C ../NIRI-MELIBEA.worktrees/u10-upstream-merge config rerere.enabled true`.
- [ ] **Step 2:** `git merge --no-ff 403b283d`. Resolve every conflict under the conflict rule.
- [ ] **Step 3:** delete U05's three implementation files and their wiring (`mod` lines, globals
  in `Niri::new`, the `Niri::window_capture` field, delegates, `identifier_of`). Park the test file:
  remove `mod window_capture;` from `src/tests/mod.rs`, keep the file untouched.
- [ ] **Step 4:** checks. Expected: fmt clean, clippy clean, `cargo test` green; the count is
  513 minus U05's tests plus upstream's new tests (write the numbers in the report).
- [ ] **Step 5:** commit the merge (`git commit` with the subject above; the U05 deletion goes in
  the merge commit, since it is part of resolving it).

### Task 2 (U10.2): merge M2 (`ef54ab54`, 2026-11-20)

16 more files in conflict (~3,000 lines): upstream's ext-image-copy (outputs, cursor, windows),
SHM screencast fallback, binds rework and bare-modifier binds, lock hardening, layout refactors
(move to workspace, column IDs, animation between workspaces), Smithay's virtual pointer
(`src/protocols/virtual_pointer.rs`: take upstream's deletion), gamma CTM fallback, GlobalShortcuts.

**Consumes:** Task 1's branch. **Produces:** merge M2, building, with upstream's capture serving
both capture globals and no Melibea rule yet.

- [ ] **Step 1:** `git merge --no-ff ef54ab54`; resolve. Binds: Melibea's binding modes
  (`niri-config/src/binds.rs`, `src/input/mod.rs`, `src/ui/binding_mode_indicator.rs`) re-expressed
  on upstream's new bind matching. Layout: the shelf, minimization and focus-responsive widths on
  upstream's refactored move-to-workspace and column IDs.
- [ ] **Step 2: write the binding-mode test** in `src/input/mod.rs`'s test module (or beside
  Melibea's existing binding-mode tests, wherever they live):

```rust
#[test] fn a_binding_mode_survives_bare_modifier_binds()
// config: a bare `Mod` bind (spawn "true") at top level, and mode "bubbles" entered by Mod+B
// holding bind S. Press Mod+B, release, press S: the mode's S action fires, the bare Mod bind
// does not fire while entering the mode. Inside the mode a bare Mod press fires nothing.
```

- [ ] **Step 3:** checks, all green (test count in the report). Changed snapshots of Melibea
  tests listed.
- [ ] **Step 4:** commit the merge.

### Task 3 (U10.3): U05's rules on upstream's capture

**Consumes:** upstream's `src/handlers/image_copy_capture.rs` (`capture_constraints`,
`new_session`, `frame`, `source_mapped_id`, `source_session_output`) and
`State::refresh_image_copy_capture` in `src/niri.rs`. **Produces:**
`State::window_capture_allowed(&self, id: MappedId) -> bool` in `image_copy_capture.rs`, used by
`capture_constraints` (returns `None` → smithay sends `stopped`), by the refresh (a session whose
window stops being allowed is stopped) and by `frame` (fail with `Stopped` when not allowed).

Rule: allowed only when `self.niri.lock_state` is `LockState::Unlocked`, the window is in the
layout (or minimized, under U06's rule below), on a monitor with an output in `output_state`
(minimized: no output needed), and no
`block-out-from` (screencast or screen-capture) matches. Windows on inactive workspaces are
allowed. Minimized windows follow U06 (author, 2026-12-04): one picture per session at the scale
the tile left with, even with no output; port U06's session field, retained scale and offscreen
render onto upstream's handler; U06's 15 tests in `src/tests/window_capture.rs` stay. Upstream's `is-window-cast-target` handling (`f68577de`) stays as upstream wrote it.

- [ ] **Step 1:** revive `mod window_capture;` in `src/tests/mod.rs` and port the harness to
  upstream's globals (same interface names; sessions from upstream's handler). Drop tests that
  only pin U05 internals upstream does differently (buffer size from `capture_bbox`, Xrgb8888 also
  offered, dmabuf, damage pacing); keep every test that states a rule. List dropped tests and why.
- [ ] **Step 2: write the failing tests** (beside the ported ones):

```rust
#[test] fn a_locking_session_refuses_capture()
// lock requested by a client, before the lock is confirmed (U08 crossfade state): new session stopped.
#[test] fn a_window_on_a_hidden_workspace_is_captured()
// two workspaces, window on the inactive one: session not stopped, one frame ready with the window's pixels non-zero.
#[test] fn a_window_minimized_mid_session_gets_one_picture_then_stops()
// session open, then minimize through State::run_ipc_action, refresh: one frame served, then stopped.
#[test] fn a_frame_while_locked_fails()
// session open, lock confirmed, frame requested: frame failed or session stopped, no pixels written.
```

- [ ] **Step 3:** run them; expected FAIL where upstream lacks the rule (locking, U06's minimized captures,
  locked frame). Write in the report which passed already.
- [ ] **Step 4:** implement `window_capture_allowed` and its three call sites.
- [ ] **Step 5:** checks, all green.
- [ ] **Step 6:** commit: `Apply Melibea's window capture rules to upstream's ext-image-copy`.

### Task 4 (U10.4): merge M3 (`81367d1c`, 2026-12-03)

4 more files in conflict (~630 lines): Smithay `5f503eec` and `ee50accd` (MSRV 1.88), the
2026-11-27 vblank series (`00ba46c5`, `902dc26d`, `f693a784`, `835d6be8`, `e057f86b`, `8cace164`,
`478daa84`), IME on lock, popups on lock surfaces, power key on wake.

**Consumes:** Task 3's branch. **Produces:** merge M3.

- [ ] **Step 1:** `git merge --no-ff 81367d1c`; resolve. The estimated vblank now lives on `Niri`:
  the veil (U07), output resume (U02) and hold disconnects (U03) read and arm it there; delete
  their Tty-side copies. U09's `b4c806c3` and `e729958c` resolve to upstream.
- [ ] **Step 2: write the failing test** in `src/tests/veil.rs`:

```rust
#[test] fn the_veil_lifts_on_wake_with_an_inactive_output()
// two headless outputs, one powered off (inactive); suspend with the veil up, resume:
// the veil reaches clear on the active output, the inactive output gets no redraw, no panic.
```

  Run it; if it passes already, keep it as a guard and say so.
- [ ] **Step 3:** checks, all green; `cargo build --release --locked` succeeds (install.sh uses
  `--locked`).
- [ ] **Step 4:** commit the merge.

### Task 5 (U10.5): grab-mouse, cleanup, live checks

- [ ] **Step 1:** `git cherry-pick -x 531038d8` (applies clean on `81367d1c`, checked). Checks green.
- [ ] **Step 2:** `/simplify` over the fork's own resolution diff only
  (`git diff 81367d1c HEAD -- ':!*/snapshots/*'` restricted to fork code), in the session, no
  subagents; commit fixes separately.
- [ ] **Step 3:** build release in the unit target; validate the live config without touching it:
  `~/.cache/melibea-u10-tgt/release/niri validate -c ~/.config/niri/config.kdl`. Expected: valid.
  If not, stop and ask the author.
- [ ] **Step 4:** one nested niri (recipe in the author's notes: `niri -c <scratch>/nested.kdl`
  with a copy of the live config, `spawn-at-startup` lines removed, `screenshot-path` set; find its
  socket among `/run/user/1000/niri.wayland-*.sock`, the host's is the lowest pid; spawn `kitty`
  through that socket only; `screenshot-screen`; read the PNG). Expected: kitty visible, not black.
  Kill the nest by its recorded pid.

### U10.R · Final review (before Task 6)

`/code-review` at high effort on `git diff main u10-upstream-merge`, scope the fork's resolution
and Task 3/5 commits, not upstream's own code. Reviewer model differs from the implementers. Up to
three rounds (lock and capture permission); round 2+ only re-reads round 1's fixes. After the last
round the session fixes and checks unit defects itself; the rest goes to pending.

### Task 6 (U10.6): land, install, docs

Requires the author's go-ahead for landing in chat (the plan's approval covers it if stated).

- [ ] **Step 1:** in the main checkout: `git merge --ff-only u10-upstream-merge`.
- [ ] **Step 2:** back up and install:
  `cp ~/.local/lib/celestina/niri ~/.local/lib/celestina/niri.pre-u10-20261204` (use the real date),
  then `scripts/install.sh`. Effective at the next login; the running niri is untouched.
- [ ] **Step 3:** before any Celestina landing runs, check one nest of the **installed** binary is
  not black: Celestina's `overview` smoke phase
  (`celestina/scripts/smoke.sh --binary <release celestina> --only overview` from
  `/home/toni/CODIGO/CELESTINA`, built in a private target `~/.cache/u10-celestina-tgt`, deleted
  afterwards; never two smokes at once). It also checks a `block-out-from "screen-capture"` window
  shows black in a capture. Expected: pass.
- [ ] **Step 4:** docs, untracked, main checkout: `AGENTS.md` base → "upstream `81367d1c`
  (2026-12-03) merged in U10, plus `531038d8`"; `.code-map.toml` `fork_base` = full hash of
  `81367d1c`; `../MELIBEA` docs that name `8ed0da4`. `stop-slop` on the changed prose.
- [ ] **Step 5:** report: commits, test counts per merge, dropped/changed tests, snapshots, VAL rows
  for the author's next login (suspend/wake with both monitors, lock and unlock with the
  crossfade, power key on wake, numlock LED after a config reload, Celestina thumbnails in the
  shelf and mini mission control, Selenita recording, a game with VRR and grab-mouse, night
  light), and the note for the next merge: Melibea's `app_unit` must accept `niri-spawn-…` scopes
  before the spawnserver lands. No push.
