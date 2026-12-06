# U01 · focus-follows-mouse min-visible

Approved 2026-11-26. Small unit.

## Decisions

- New property `focus-follows-mouse min-visible="30%"` (`Percent`, optional).
- Focus on pointer entry only if visible tile area / tile area >= threshold.
- Visible = inside the output view, at the view position the layout is heading to
  (end of any scroll animation), before any scroll the focus itself would cause.
- Independent of `max-scroll-amount`; both must pass when both are set.
- Floating windows measured the same way. A window being dragged counts as fully visible.

## Files

niri-config/src/input.rs (+ parse snapshot in lib.rs), src/layout/{scrolling,floating,workspace,mod}.rs
(`visible_fraction`), src/niri.rs `handle_focus_follows_mouse`, src/layout/tests.rs,
docs/wiki/Configuration:-Input.md.

## Checks

cargo fmt --all --check; cargo clippy --all-targets -- -D warnings; cargo test

## Models

Implementation: Sonnet, medium (this session). Final review: Opus, high.

## Result (2026-11-26)

Implemented, reviewed (Opus: no Critical/Important), installed. Not committed. Not tried with a real pointer.

Pending (minor):
- During a workspace-switch touchpad gesture the neighbour workspace is measured as if in place.
- A rejected window is not retried while the pointer stays inside it (upstream entry semantics).
- A tile larger than the output can never reach a high threshold.
- No range check on the percentage. No test of the threshold comparison in src/niri.rs.
- clippy -D warnings fails on lines that predate this unit.

## Follow-up (2026-11-26, same day)

The percentage failed with wide windows under `center-focused-column "always"`: next to a
centered 1466 px window, a 1500 px neighbour shows about 215 px, 14 % of its area. Replaced by
the author's choice:

- `min-visible-px=<u16>`: the shorter side of the visible part, in logical pixels
  (`visible_extent` replaces `visible_fraction`). `min-visible` is gone.
- `cooldown-ms=<u16>`: after focus-follows-mouse focuses a window, the pointer is ignored for
  that long, so the view's re-centering does not chain focus to the end of the row
  (`Niri::focus_follows_mouse_last`).

Installed with `min-visible-px=150 cooldown-ms=500` in the live config (backup
`config.kdl.bak-pre-min-visible-px-20261126`; old binary `niri.pre-min-visible-px-20261126`).
Not reviewed a second time. Not committed.
