# U03 · Hold a monitor that vanishes for a moment

Small unit, one file: `src/backend/tty.rs`. Builds on U02 (uncommitted).

> For agentic workers: use superpowers:executing-plans. Steps use `- [ ]`.

## Why

- 2026-11-27 12:17, resume from S3: DP-1 disconnected at +0.3 s and returned at +0.7 s,
  HDMI-A-1 went at +0.5 s and returned at +1.0 s. niri removed each output at once, so
  windows moved to DP-2. Victoria 3 (Proton) kept the geometry of an intermediate state
  and read the pointer wrong until the author moved it to another monitor and back.
- 2026-11-26, same boot: HDMI-A-1 bounced twice, at +51 s and +60 s after a resume, each
  time back in under 1 s.

## Approaches

- **A, chosen by the author:** hold every disconnect for 2 s. Covers resume and later
  bounces. Cost: a real unplug moves windows 2 s later.
- B: hold only right after a resume. niri does not learn about S3 resume here (only udev
  events), and a short window misses the +60 s bounces.
- C: fix in apps or xwayland-satellite. Does not stop niri from moving windows.

## Decisions

- `const DISCONNECT_HOLD: Duration = 2 s`. Applies to a CRTC that has a `Surface`.
  Non-desktop or unused connectors disconnect at once, as today.
- `Surface` gets `gone_since: Option<Instant>`. A held disconnect sets it, keeps the
  surface, the `Output` and the `known_crtcs` entry, and starts a one-shot timer.
- Expiry: if `gone_since` is set and at least `DISCONNECT_HOLD` old, do the real removal
  (`connector_disconnected`, drop `known_crtcs`), then `on_output_config_changed`. An older
  timer finding a newer `gone_since` does nothing.
- Return: a Connected event on the held CRTC, for the same connector handle, with
  `same_monitor(old, new)` true, clears `gone_since`, calls `reset_state()` and
  `reset_buffers()`, sets `gamma_restore_pending`, queues a redraw. It is not added to
  `added`, so the duplicate make/model/serial check cannot unname it.
- `same_monitor(old: &OutputName, new: &OutputName) -> bool`: same connector name, and
  either `new` has no make, model and serial (EDID not read yet) or all three are equal.
- Real removal first, then normal handling, when: the held connector returns on another
  CRTC; another connector is given the held CRTC (the mapper frees a disconnected
  connector's CRTC); or the returning monitor is not the same.
- While held: `render` returns `Skipped` for that surface (no flip errors, no U02
  recovery); `on_output_config_changed` skips its mode/VRR handling, but a config that
  turns the output off still disconnects it.
- `device_removed` also disconnects held surfaces: the scanner no longer lists their CRTCs.
- Non-goals: fixing apps already holding wrong geometry; learning about suspend from
  logind; a config option for the 2 s.

## Review Focus

- Connector bounces twice inside 2 s: only the newest timer may remove it.
- Two monitors return in the other order and one is given the other's held CRTC.
- Session paused (VT switch) while a hold is open: expiry must not panic.
- `niri msg outputs` omits a held output for up to 2 s (the scanner has no CRTC for it);
  acceptable, `wl_output` stays.
- Resume with `cleanup = true` disables the held CRTC; the return path must bring it back
  with a full modeset.

## Task 1: `same_monitor`

- [ ] Failing test in `mod tests`, `same_monitor_accepts_a_missing_edid_only_on_the_same_connector`:
  identical names → true; same connector, new without make/model/serial → true; same
  connector, different serial → false; different connector, identical rest → false.
- [ ] `cargo test -p niri same_monitor` fails to compile.
- [ ] Implement next to `is_transient_edid_loss`; test passes.

## Task 2: hold, return, expiry

- [ ] Add `gone_since` to `Surface`, initialise `None`.
- [ ] `device_changed`: on `Disconnected` with a surface on that CRTC, hold instead of
  pushing to `removed`; on `Connected`, resolve holds (return or real removal) before
  building `added`.
- [ ] `fn on_disconnect_hold_expired(&mut self, niri, node, crtc)` and its timer.
- [ ] Skip held surfaces in `render` and in the per-surface loop of
  `on_output_config_changed` (after the `config.off` check).
- [ ] `device_removed`: also disconnect every held surface.
- [ ] One `debug!` when a hold starts, when it ends in a return, and when it expires.
- [ ] `cargo fmt --all --check`, `cargo test`, `cargo clippy --all-targets -- -D warnings`
  (10 pre-existing errors elsewhere; no new hit in `tty.rs`).

## Final

- [ ] `/simplify` on the diff (in session). U03.R with `/code-review`, different model, high.
- [ ] Install only on the author's request (back up the binary as `niri.pre-u03-<date>`).
- [ ] Real check: log in again, suspend with three monitors, then
  `journalctl -b -t niri --since -5min | grep -E "hold|disconnecting|new connector"`
  shows holds that end in returns and no `disconnecting connector` for them; windows stay.
  Unplug one monitor: windows move after about 2 s.
- [ ] Add a Result section. No commit without the author's request.

## Models (heuristic estimate)

| Piece | Model | Effort | Why |
|---|---|---|---|
| U03.1 `same_monitor` | Sonnet (this session) | medium | small pure rule with a test |
| U03.2 hold, return, expiry | Sonnet (this session) | high | DRM state, CRTC reuse, timers; no hardware tests |
| U03.R final review | Opus | high | different from the implementer |

## Result (2026-11-27)

Implemented in `src/backend/tty.rs`. Not installed, not committed, not tried on hardware.
`cargo fmt --check` and `cargo test` (268) pass; clippy shows no hit in `tty.rs` (10
pre-existing errors elsewhere). Only `same_monitor` has a test.

Changes beyond the plan, after the final review (Opus, high). Verified by build, suite and
reading; no second review round:

- A held output no longer skips its render: a skipped render while locking made niri give up on
  the lock. It now counts as drawn (`NoDamage` plus an estimated vblank), and is blanked
  first when the session is locked.
- The hold restarts the redraw state, so a lock does not wait for a vblank that never comes.
- A held output stays in the IPC and output management list as it last was (the plan accepted
  its absence).
- Removing a held output by config also drops its `known_crtcs` entry, so it does not come
  back unnamed.
- If `clear()` fails on return, the pending frame is dropped by hand.

Pending (minor):
- Two outputs held at once can come back on each other's CRTC if the kernel detached them
  (after a VT resume with cleanup, or monitors powered off); both are then recreated and
  windows move. A CRTC mapper that reserves held CRTCs would fix it.
- Lid closed: an external bouncing still turns the laptop panel on for a moment.
- A held monitor that was unnamed (twin serials) is recreated when it returns.
- A monitor moved to a port on another GPU within 2 s stays unnamed.
