# U02 · Outputs survive a flaky resume

Approved approach 2026-11-26. Small unit, one file: `src/backend/tty.rs`.

> For agentic workers: use superpowers:executing-plans (inline) or
> superpowers:subagent-driven-development. Steps use `- [ ]`.

## Why

On 2026-11-26 21:43 a resume from S3 did an amdgpu MODE1 reset and the DP
links came back slowly. Three things broke, all seen in the journal and in
`modetest -M amdgpu -p`:

1. DP-1 came back for 1.3 s without EDID, offering only a 640x480 DRIVER mode
   (no PREFERRED flag). niri applied it, announced 640x480 to clients, then
   4K again. Android Studio (X11 through xwayland-satellite) was resized to
   639x480 and pinned min=max hints there, so it had to be reopened.
2. After those two mode changes DP-1's `GAMMA_LUT` was empty: the night light
   was gone. niri restores gamma only once, right after resume; smithay never
   touches `GAMMA_LUT`. Celestina did not resend because the `wl_output`
   never went away.
3. DP-2 stayed connected but its CRTC was disabled by the kernel after
   resume. smithay kept sending plain page flips and got EINVAL 582 times;
   niri only logs `error queueing frame` and never recovers. `niri msg output
   DP-2 off` then `on` fixed it by hand.

## Decisions

- **Hold a transient EDID loss.** In `on_output_config_changed`, when a mode
  change is due, no custom modeline is configured, and the connector's mode
  list has no PREFERRED mode and does not contain the surface's current
  `pending_mode()`, keep the current mode. Hold for at most 3 s from the first
  time it is seen; then apply the fallback as today, so a real EDID-less
  screen still works. A later hotplug that brings the modes back clears the
  hold and the same mode needs no modeset. Log one `warn!` when the hold
  starts and one when it times out.
- **Reapply gamma after a mode change.** After `use_mode` succeeds, call the
  surface's `GammaProps::restore_gamma`. Do nothing when the surface has no
  `gamma_props` (legacy gamma path) — that path is untouched.
- **Recover a surface whose flips keep failing.** Count consecutive
  `queue_frame` errors per surface; a success resets the count. At 3, call
  `compositor.reset_state()` and `compositor.reset_buffers()`, restore gamma,
  reset the count, `warn!` once, and `niri.queue_redraw(output)`. The next
  commit then does a full modeset. No backoff beyond the 3-failure count.
- Non-goals: restarting niri or Xwayland; fixing clients that already pinned
  a wrong size; the `165.06` vs `165.058` refresh rounding that logs
  "configured mode could not be found" (separate, harmless).

## Files

- `src/backend/tty.rs` only:
  - `struct Surface` (~line 373): two new fields.
  - `connector_connected` (~line 1530, where `Surface { .. }` is built):
    initialise them.
  - `on_output_config_changed` (~line 2362, mode-change block ~2470-2500).
  - `render`, `queue_frame` match (~line 1959-1985).
  - new free fn next to `pick_mode` (~line 3139) and its test in
    `mod tests` (~line 3432).

## Checks

```sh
cargo fmt --all --check
cargo test -p niri backend::tty
cargo test
cargo clippy --all-targets -- -D warnings   # fails on pre-existing lints (clippy 1.98) outside this unit; only new hits in tty.rs count
```

Real check (only the author's machine can do it): install, log in again,
suspend with the three monitors on, resume, then
`journalctl -b -t niri --since -5min | grep -E "holding|recovering|picking mode"`
and `modetest -M amdgpu -p` (every active CRTC has a `GAMMA_LUT` blob), and
`/sys/class/drm/card1-DP-2/enabled` is `enabled`.

## Review Focus

- A screen that genuinely has no EDID at first connection: `pending_mode()`
  is the initial mode picked from that same list, so the hold never starts.
- A user who changes the configured mode while the hold is active: the hold
  only applies when the list lacks a PREFERRED mode, so normal config edits
  are not delayed.
- Session inactive (VT switch): `render` returns early before `queue_frame`,
  so the failure counter does not grow.
- Failures that persist after recovery: count restarts, so recovery repeats
  every 3 failed frames; acceptable, logged.
- During a hold, flips on the held output may fail and trigger Task 2's
  recovery, whose modeset of the old mode can fail too; for up to 3 s that
  output may stay black. Acceptable: it was black or 640x480 before.
- The hold's timer must call back into `on_output_config_changed` even if no
  other hotplug arrives.

---

### Task 1: Hold a transient EDID loss

**Files:** Modify `src/backend/tty.rs` (Surface, connector_connected,
on_output_config_changed, new fn + test).

**Interfaces:**
- Produces: `fn is_transient_edid_loss(modes: &[control::Mode], current: control::Mode) -> bool`
- Produces: `Surface::edid_hold_since: Option<Instant>` (initialised `None`)

- [ ] **Step 1: Write the failing test** in `mod tests`:
  `transient_edid_loss_needs_no_preferred_mode_and_a_missing_current_mode`.
  Build modes from `drm_ffi::drm_mode_modeinfo` (`hdisplay`, `vdisplay`,
  `vrefresh`, `type_`) via `control::Mode::from`. Assertions:
  - list `[640x480 DRIVER]`, current `3840x2160@165 PREFERRED|DRIVER` → `true`
  - list `[3840x2160@165 PREFERRED|DRIVER, 640x480 DRIVER]`, same current → `false`
  - list `[640x480 DRIVER]`, current `640x480 DRIVER` → `false`
  - empty list, current 4K → `true`
- [ ] **Step 2:** `cargo test -p niri transient_edid_loss` → fails to compile (fn missing).
- [ ] **Step 3:** implement `is_transient_edid_loss` next to `pick_mode`:
  `!modes.iter().any(PREFERRED) && !modes.contains(&current)`.
- [ ] **Step 4:** add `edid_hold_since` to `Surface`, set `None` where the
  surface is built. In `on_output_config_changed`, inside `if change_mode`
  and before the fallback warning, when `config.modeline.is_none()` and
  `is_transient_edid_loss(connector.modes(), surface.compositor.pending_mode())`:
  - if `edid_hold_since` is `None`: set it to `Instant::now()`, `warn!("output {:?}: holding the current mode while its EDID is missing", ..)`,
    insert `Timer::from_duration(Duration::from_secs(3))` whose callback runs
    `state.backend.tty().on_output_config_changed(&mut state.niri)` and
    returns `TimeoutAction::Drop`; `continue`.
  - else if elapsed < 3 s: `continue`.
  - else: `warn!` that the EDID did not come back and fall through.
  Otherwise (not transient) set `edid_hold_since = None`. Also clear it
  after a successful `use_mode`.
  Borrow note: `niri.event_loop` is reachable inside the loop as
  `niri.event_loop.insert_source(..)`; if the borrow checker objects, collect
  a `needs_hold_timer` flag and insert the timer after the loop.
- [ ] **Step 5:** `cargo test -p niri backend::tty` → pass; `cargo fmt --all --check`.

### Task 2: Reapply gamma and recover failing flips

**Files:** Modify `src/backend/tty.rs` (Surface, connector_connected,
on_output_config_changed, render).

**Interfaces:**
- Consumes: `GammaProps::restore_gamma(&self, &DrmDevice) -> anyhow::Result<()>` (exists).
- Produces: `Surface::flip_failures: u8` (initialised `0`).

- [ ] **Step 1:** in `on_output_config_changed`, right after `use_mode`
  succeeds, `if let Some(g) = &surface.gamma_props { if let Err(err) = g.restore_gamma(&device.drm) { warn!("error restoring gamma after a mode change: {err:?}") } }`.
- [ ] **Step 2:** add `flip_failures`; in `render`, `Ok(())` of
  `queue_frame` sets it to 0; `Err` increments it and, at `>= 3`, runs
  `reset_state()` (warn on error), `reset_buffers()`, restore gamma as in
  step 1, sets it to 0, `warn!("output {:?}: page flips keep failing; recovering with a full modeset", ..)`,
  and `niri.queue_redraw(output)`.
- [ ] **Step 3:** `cargo build`, `cargo test`, `cargo fmt --all --check`, and
  `cargo clippy --all-targets -- -D warnings 2>&1 | grep tty.rs` shows nothing new.

### Final

- [ ] `/simplify` on the diff (in session, no subagents); `stop-slop` on this plan's Result.
- [ ] U02.R final review with `/code-review`, different model, high.
- [ ] Install (`scripts/install.sh`, back up the old binary as
  `niri.pre-u02-<date>`) only on the author's request; real suspend check above.
- [ ] Add a **Result** section here. No commit without the author's request.

## Models (heuristic estimate)

| Piece | Model | Effort | Why |
|---|---|---|---|
| U02.1 transient EDID hold | Opus (this session) | high | DRM state, timers and borrows in a 3500-line file; easy to get subtly wrong |
| U02.2 gamma + flip recovery | Opus (this session) | medium | small, but in the render hot path |
| U02.R final review | Sonnet | high | different from the implementer |

## Result (2026-11-26)

Implemented in `src/backend/tty.rs`. Not installed, not committed, not tried on a real resume.
`cargo fmt --check` and `cargo test` (267) pass; clippy shows no hit in `tty.rs` (10
pre-existing errors elsewhere).

The final review (Sonnet, high) found three real problems, fixed in one pass:

- The hold stayed set when the EDID came back with the same mode, so the next loss skipped it.
  Now cleared whenever no mode change is due.
- The redraw asked for after a recovery was undone by `Niri::redraw` on a skipped render, and a
  failed frame schedules no other redraw, so a still output never retried. The 3-failure
  counter became a streak: the first failure starts a 250 ms repeating redraw timer, and while
  flips keep failing the surface re-reads the kernel's state at most once per second.
- `use_mode` only stages the mode; the modeset happens at the next commit. Gamma is now put back
  after the next frame that reaches the screen (`gamma_restore_pending`), after a mode change
  or a recovery.

None of these three fixes has a test: they need DRM. Why `GAMMA_LUT` went empty is still not
known.

Pending (minor):
- A really replaced monitor whose modes have no PREFERRED flag waits 3 s before its mode
  changes.
- While a link stays dead, the output is redrawn every 250 ms and logs one warning per second.
