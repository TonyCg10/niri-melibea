# U10 · Merge upstream niri into Melibea — design

Status: draft, 2026-12-04. Decisions marked **(author)** were taken by Toni in the planning
session; **(planner)** are the planner's calls, open to correction.

## Why

Melibea's niri fork sits on upstream `8ed0da4` (v26.04, 2026-04-25). Upstream has moved 351
commits since. On 2026-12-04 a suspend woke into the greeter because the fork lacked an upstream
vblank fix; U09 cherry-picked 27 fixes by hand. Cherry-picking does not scale: the fork drifts,
every fix gets harder to bring over, and the features the author wants never arrive. U10 merges
upstream so the fork stands on current niri again and future merges stay small.

Success: Melibea `main` contains upstream up to `81367d1c` (2026-12-03) plus
`grab-mouse-when-focused`, every Melibea feature still works, the author logs in on it and
suspends and wakes without trouble.

## What the author wants from upstream

Robustness on suspend/wake and inactive monitors (the 2026-11-27 vblank series); lock hardening
(`899462b1`, `f8b7b7fc`, `b4789ddb`, `886f4294`, popups on lock surfaces `2da4b28a`); the power key
press that wakes the system is ignored (`04e36733`); multi-monitor portal screenshot
(`ee8a04bb`); ext-image-copy-capture for outputs, cursor and windows, and the SHM screencast
fallback (Selenita records through it); keyboard LEDs updated on reload (`12de51d6`, numlock);
bare-modifier binds (`1b16c765`, `75db0a3c`); GlobalShortcuts portal (`518f8e87`); VRR
fullscreen-only and `grab-mouse-when-focused` (`531038d8`) for games; column/tile movement
animation between workspaces (`782f4590`); gamma CTM fallback for night light (`c7616326`).

## Goals

- Upstream merged up to `81367d1c`, in real merge commits (no rebase, no squash).
- `531038d8` (grab-mouse-when-focused) cherry-picked with `-x` on top.
- Every Melibea feature kept: ffm (U01), output resume (U02), hold disconnects (U03), shell glass
  (U04), window capture rules (U05, now on upstream's code), minimized shelf (U06), session veil
  (U07), lock crossfade (U08), native minimization, focus-responsive widths, the ruler's support,
  M12 suspended windows, Melibea config nodes.
- Fork diff against upstream smaller than today (U05's own capture stack goes away).

## Non-goals

- The spawnserver (`e7b16514`, 2026-12-03) and what follows it (`6a6a6a79`, `fdc29c3c`) stay out
  **(author)**. They change how niri launches every process, including Celestina, and are two days
  old. They come in the next merge. Note for that merge: `fdc29c3c` renames spawned scopes from
  `app-niri-…` to `niri-spawn-…`; Melibea's standby (`MELIBEA/src/standby/process.rs::app_unit`)
  only accepts `app-…` units, so M12 standby would refuse every game started through Celestina.
  Melibea must accept `niri-spawn-…` scopes before that merge is installed.
- No new Melibea features, no reformatting of upstream files, no push (push only on the author's
  request).
- No change to `~/.config/niri/config.kdl` unless the new binary refuses it; then ask first.

## Anti-goals (failure even if it compiles)

- The author's session does not start, starts black, or the veil keeps a nest black (it happened
  once after U07: Celestina's smokes nest the installed niri).
- Suspend/wake or lock regresses against today's installed `v26.04-126`.
- Celestina's window thumbnails (shelf, mini mission control) stop working, or a window can be
  captured while the session is locked or the window is blocked, or the shelf loses its minimized-window pictures (U06).
- `main` left half-merged or the installed binary replaced without a backup.

## Constraints

- Repository rules in `AGENTS.md` (untracked, main checkout): nightly fmt, clippy `-D warnings`,
  `cargo test`; nested niri only; never restart the author's niri; never `pkill -f "niri -c"`
  (kill by recorded pid); `scripts/install.sh` installs to `~/.local/lib/celestina/niri`,
  effective next login.
- Upstream MSRV becomes 1.88; local stable is 1.98, fine.
- `install.sh` builds with `--locked`: `Cargo.lock` must be consistent after each merge.
- Celestina pins `niri-ipc = "=26.4.0"` from crates.io and tolerates unknown events
  (`celestina/src/providers/niri.rs::parse_event`) and unknown fields (serde default). Upstream's
  version is still `26.4.0`. No Celestina change needed for IPC.
- Celestina's window-shot client (`celestina/src/capture/windows/wayland.rs`) binds
  `ext-foreign-toplevel-list-v1`, the toplevel source manager and the copy-capture manager; takes
  the niri window id from the toplevel `identifier`; needs `shm_format` Argb8888; one frame per
  session; refuses a non-normal transform. Upstream's capture offers Argb8888 and Xrgb8888 for
  windows and uses the same identifier (`MappedId::to_protocol_identifier`).

## Measurements (2026-12-04, `main` = `9fe09aed`)

| Merge up to | Date | Upstream commits | Conflicting files | Conflict lines |
|---|---|---|---|---|
| `403b283d` (before ext-image-copy) | 2026-09-12 | 104 | 12 | 467 |
| `ef54ab54` (before Smithay MSRV 1.88 bump) | 2026-11-20 | 306 | 28 | 3,453 |
| `81367d1c` (before spawnserver) | 2026-12-03 | 347 | 32 | 4,080 |

At `81367d1c` the heaviest files are `src/layout/tests.rs` (1,749 lines, mostly both sides
appending tests), `src/input/mod.rs` (21 hunks), `src/niri.rs` (17), `src/backend/tty.rs`,
`niri-config/src/binds.rs`, `niri-ipc/src/state.rs`, `src/handlers/compositor.rs`.
`src/protocols/virtual_pointer.rs` is modify/delete (upstream moved to Smithay's implementation in
`7da6ae44`; Melibea's change there was the cherry-picked saturating-math fix).

Not flagged by git but certain to break the build: U05's capture stack
(`src/protocols/toplevel_capture_source.rs`, `src/handlers/window_capture.rs`,
`src/render_helpers/window_capture.rs`, ~2,150 lines with tests) and upstream's
`src/handlers/image_copy_capture.rs` both serve `ext_image_copy_capture_manager_v1` and the
foreign-toplevel source manager.

## Approaches

- **A. Three staged merges (chosen, author).** Merge `403b283d`, then `ef54ab54`, then `81367d1c`;
  each must build and pass fmt, clippy and tests before the next. Same total resolution work, but
  each step is a known slice: M1 the Dispatch2 Smithay refactor, M2 the capture switch and the
  layout/binds/lock work, M3 the two Smithay bumps and the vblank series against the veil. A break
  points at one slice; the work can pause between merges.
- B. One merge of `81367d1c`. Cleaner history, but nothing compiles until all 32 files and the
  capture port are done, and a failing test later cannot be traced to a slice.
- C. Rebase the fork's 126 commits onto upstream. Rejected: rewrites `main` already on GitHub,
  repeats resolution per commit, orphans U09's `-x` cherry-picks.

## Decided how

1. **Window capture: upstream's implementation stays (author).** U05's own stack is deleted. Its
   rules move onto upstream's handler (`capture_constraints`, `new_session`, the refresh in
   `State::refresh_image_copy_capture`, the frame path):
   - no window capture unless `LockState::Unlocked`;
   - minimized windows keep U06's rule **(author, 2026-12-04, corrected after planning)**: one
     picture per session of a minimized window, at the scale its tile left with, even with no
     output; a session open at the minimize is served then stopped; a closed one is refused. U06
     (`84fe9eb8`, `0d4919ea`) and its tests in `src/tests/window_capture.rs` are the contract.
     Upstream refuses minimized windows (they are not in `layout.windows()`), so this needs a
     session field, constraints from the retained tile scale and an offscreen render path for
     minimized windows on top of upstream's handler;
   - `block-out-from` screencast or screen-capture refused (upstream's `is-window-cast-target`
     `f68577de` arrives with it, which also closes U09's pending finding);
   - windows on hidden workspaces still capturable (the shelf and mini mission control need it);
   - restricted clients see neither global (upstream already filters).
   U05's headless tests (`src/tests/window_capture.rs`) are the acceptance suite: port them to
   upstream's globals and keep every one that states a rule above. Where upstream differs from
   U05 and no rule above is at stake (buffer size from `capture_bbox`, formats, dmabuf, damage
   pacing), upstream wins.
2. **Conflict rule (planner):** upstream's structure wins; Melibea's behaviour is re-expressed on
   top of it. Never revert an upstream change to make a Melibea patch apply. Hunks from U09
   cherry-picks resolve to upstream's version; `a6ca50da`'s hand-made `cancel_pointing_grabs()`
   is replaced by upstream's `4ad20379` (which also unsets tablet tool grabs).
   **Melibea's tests are the contract (planner).** Upstream's structure wins, but Melibea's own
   tests (`src/tests/{veil,lock_transition,suspend,minimize_shelf,drop_zone,window_capture}.rs`
   and Melibea's cases in `src/layout/tests.rs`) keep their assertions. A test may change only
   where it names an internal that upstream moved (a function, a field, a timer owner) and the
   behaviour asserted stays the same. If keeping upstream's change would require changing what a
   Melibea test asserts (an event order on wake or lock, a veil state, a frame being drawn), stop
   and ask the author. Every U07/U08 behaviour the author approved stays: fade to black on
   suspend/power/logout, synchronized wake, blur crossfade at lock/unlock, a nest never black.
   **Snapshots (planner):** upstream's snapshot changes in upstream's tests are accepted as they
   come; a changed snapshot in a Melibea test is checked by hand and listed in the merge's report.
3. **U05 at M1 (planner):** M1 brings the Dispatch2 refactor, which breaks U05's protocol code.
   Since U05's stack is deleted at M2, delete it at M1 instead of porting it, and park
   `src/tests/window_capture.rs` out of the build (not deleted) until M2 revives it on upstream's
   code. Intermediate merges are never installed, so the gap is invisible to the author.
4. **Where (planner):** worktree `../NIRI-MELIBEA.worktrees/u10-upstream-merge`, branch
   `u10-upstream-merge` from `main`; `CARGO_TARGET_DIR=~/.cache/melibea-u10-tgt`;
   `git config rerere.enabled true` in that worktree. `main` moves by fast-forward to the branch
   only after the final review. `AGENTS.md`, `.code-map.toml` and `docs/plans/` are untracked in
   the main checkout: copy them into the worktree at start (still untracked) so the builder reads
   the rules there; the docs update of point 5 is made in the main checkout after the
   fast-forward. The installed binary's version string (`v26.04-N`) changes with the merge and
   is not a signal for anything.
5. **Docs (planner):** after M3, update the fork base in `AGENTS.md` (prose) and `.code-map.toml`
   (`fork_base` = the new merge base with upstream, `81367d1c`), and the base mentioned in
   `../MELIBEA/AGENTS.md` / `ROADMAP.md` if they name `8ed0da4`.
6. **Verification (planner, proportional):** per merge, fmt + clippy + `cargo test`. At the end,
   once: `niri validate` on the author's live `config.kdl` with the new binary; one nested niri
   with the author's config, screenshot not black; Celestina's thumbnails served in that nest
   (one window on another workspace, one minimized captured once, nothing while locked); then install
   with a backup (`niri.pre-u10-20261204`) and check one nest of the installed binary is not black
   before any Celestina landing runs. Real suspend/wake, lock, numlock LED, games and night light
   stay as VAL rows for the author's next login.
7. **Review (author's global rules):** final review `U10.R` with `/code-review`, a model different
   from the implementers, high reasoning; scope is the fork's own resolution, not upstream's code.
   The unit touches lock and capture permission, so up to three review rounds.

## Left to the builder

- Exact resolution of each hunk under the conflict rule above.
- How U05's rules hook into upstream's handler (function placement, test harness changes).
- `Cargo.lock` resolution (upstream's, then the minimum to satisfy Melibea's crates).
- Order inside each merge (compile errors before tests, etc.).
