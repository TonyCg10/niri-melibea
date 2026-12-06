# Design: window thumbnails in the mini mission control

- **Date:** 2026-11-29
- **Units:** `U05` (Melibea, `NIRI-MELIBEA`) and `CEL-D-023` (Celestina shell)
- **Status:** draft, waiting for the author's approval
- **Home:** this file lives outside both repositories until the units open their worktrees

## 1. Intent

A right click on the Celestina workspaces piece opens a mini mission control (`CEL-D-022`, built by
another session): one row per workspace, one tile per window, each tile an icon and a title. The
author asked on 2026-11-28 for each tile to show a picture of its window, including windows on
workspaces that are not on screen, done as two pieces of work: the compositor hands out the picture
of one window, and the shell asks for it and paints it.

This reopens, for this menu only, the author's decision of 2026-10-17 against per-window capture
(`docs/superpowers/specs/2026-10-17-cel-2-l-see-the-desktop-design.md` in Celestina).
`CEL-D-023` records the new decision. The overview panel of that design does not change.

## 2. Goals, non-goals, anti-goals

- **Goals:** a still picture per tile, taken when the menu opens; hidden workspaces included; the
  menu opens at once with icons and pictures arrive one by one; a tile without a picture looks as
  it does today; `block-out-from` rules are honoured; on a compositor without the protocol the shell
  behaves as before.
- **Non-goals:** live video or refresh while the menu is open; minimized windows (the menu does not
  list them); capturing outputs through this protocol; cursor capture; DMA-BUF; thumbnails in the
  overview panel, the minimized corner or anywhere else; a setting to switch them on or off.
- **Anti-goals:** pixels on disk or in a log; a picture kept after the menu closes; a visible hitch
  while the menu opens; a picture of a blocked window or of a locked session.

## 3. Facts the design rests on

From a throwaway spike on 2026-11-29 (nested Melibea, `winit` at scale 1.5, AMD RX 9070, ten
windows). Evidence: `spike/` beside this file; worktree `../NIRI-MELIBEA.worktrees/u05`.

- The pinned smithay (`ff5fa7d`) provides `image_capture_source` and `image_copy_capture`. The fork
  has its own foreign-toplevel code, so it must serve
  `ext_foreign_toplevel_image_capture_source_manager_v1` itself.
- The foreign-toplevel `identifier` equals the window id of niri's IPC.
- Hidden windows stay fresh: after up to 135 s on a hidden workspace, kitty and GTK 4 pictures were
  at most 1.1 s old, Zen at most 2.1 s.
- Compositor main-thread time per capture (render, read back, copy; median): 0.27 Mpx 0.3 ms,
  1.07 Mpx 0.9 ms, 1.9 Mpx 1.5 ms, 3.8 Mpx 8.0 ms, 6.75 Mpx 13.6 ms. A 4K window (8.3 Mpx) is about
  17 ms by extrapolation. Ten requests at once (23.8 Mpx) took 28 to 33 ms in one go.
- Rendering with `RenderTarget::Screencast` paints both kinds of `block-out-from` black.
- A minimized window's session is `stopped`.
- Celestina's locked `wayland-protocols` 0.32.13 (features `client`, `staging`) has the client side.
- Not verified: a locked session, security-context clients, real 4K and several monitors (the spike
  forced the scale), Chromium or Electron, games, fullscreen and translucent windows, a window whose
  process is really frozen.

## 4. Approaches: how pixels travel

| | What | Trade-off |
|---|---|---|
| **A (picked by the author, 2026-11-29)** | Standard protocol, shared memory, native size; the shell asks one window at a time and shrinks on a worker thread | Least code, a pattern the shell already has; the compositor pauses once per window, up to about 17 ms for a 4K one |
| B | DMA-BUF: the compositor draws into a GPU buffer | Little compositor pause (not measured); much more code, and the shell's painter would have to import DMA-BUFs |
| C | The compositor hands out an already reduced picture | Cheap; any other capture program would receive small windows |

## 5. Compositor (`U05`)

- **Globals:** `ext_foreign_toplevel_image_capture_source_manager_v1` and
  `ext_image_copy_capture_manager_v1`, both hidden from clients niri marks as restricted, the same
  filter `wlr-screencopy` uses. No output capture source.
- **What is newly exposed:** any unrestricted client can read, with no notice, the content of
  windows on hidden workspaces. Today it can already read the visible outputs through
  `wlr-screencopy`, and any program with the niri socket can run `screenshot-window --id`, which
  writes the clipboard and notifies.
- **Allowed window,** one rule used everywhere: it is in the layout (so not closed, not minimized),
  at least one output exists, no `block-out-from` rule applies to it (either value), and the session
  is fully unlocked (any other lock state refuses). The `block-out-from` part is stricter than
  `wlr-screencopy`, which ignores `"screencast"`.
- **Session:** a source for a window that is not allowed gets a `stopped` session. A running session
  whose window stops being allowed (closed, minimized, rule change, lock) is stopped and its pending
  frame fails; this must happen without waiting for the client to ask again.
- **Buffer:** `wl_shm` ARGB8888 only, the window geometry times its output's fractional scale,
  transform normal. Width and height must be exactly that size (smithay only checks "at least", so
  the fork checks); any stride of at least four times the width is accepted and copied row by row,
  because the protocol has no way to announce a stride. Otherwise the frame fails with
  `buffer_constraints`; when the size has changed the session sends new constraints.
- **Content:** the window's surface tree, clipped to its geometry. No popups, borders, shadows,
  corner rounding, opacity rule or background effect, and no cursor, also when `paint_cursors` is
  asked (a known limit). Rendered for the screencast target, so a rule missed by the check still
  paints black. A suspended window (M12) gives its last frame, sharp, although on screen it is
  blurred.
- **Pacing:** the first frame of a session is served at once. A later frame of the same session
  waits until the window commits new content, as the protocol allows, so an ordinary recorder does
  not copy an unchanged window over and over. A session holds at most one pending frame (smithay
  does not raise `duplicate_frame`; a second one fails). Damage is reported as the whole buffer.
- **No rate limit (accepted risk):** a client that opens a new session for every picture can make
  the compositor spend its main thread on captures, as it can today by looping on
  `wlr-screencopy`. Only unrestricted clients can.
- **Known smithay limits (pinned revision, not patched):** a frame created before its session
  stopped and captured afterwards gets no answer, and a frame created on an already stopped session
  fails with `buffer_constraints` instead of `stopped`. Clients need their own timeout.
- **Code:** new fork files with a `//!` header; upstream files only gain the wiring. No config
  option and no IPC change.
- **Tests:** headless tests for visibility to restricted clients, the id mapping, each refusal and
  the stop of a running session. Pictures themselves are checked in a nest.

## 6. Shell (`CEL-D-023`)

Starts only when `CEL-D-022` is on `main`. It fills that unit's picture area (`picture_key`) and
changes nothing else about the menu.

- **When:** one capture per window per opening of the menu, starting once the motion that brings
  the menu in has ended (its entry, or the travel from the workspaces list), in the order the tiles
  are shown. A window that appears while the menu is open is captured once. A window that changes
  title, focus or size is not captured again. Travelling to the list ends the opening; travelling
  back is a new one.
- **How:** a worker thread with its own Wayland connection for the length of one opening. It binds
  the foreign-toplevel list, matches identifiers to the niri ids of the tiles, and captures **one
  window at a time**: session, constraints, memfd, frame, read, shrink, release, publish. At most
  one such worker in the process.
- **Bounds:** the compositor's numbers are hostile input. One frame and its read-back copy stay
  within the 128 MiB the overview's capture already allows; a larger window keeps its icon. Each
  window has 400 ms; a failure, a `stopped` session or a timeout leaves that tile as it is and the
  next window goes on. At most the menu's 64 tiles.
- **Picture:** the whole window, shrunk with the existing box filter just enough to cover its tile
  in device pixels (longer side at most 640), opaque. A translucent window therefore looks darker.
- **Drawing:** as the approved preview M1 with thumbnails: the picture replaces the fill and the
  24 px icon, covers the tile keeping its proportions, anchored top-left, and is clipped to the
  8 px radius. A tile that changes shape while the menu is open crops the same picture again. Hover
  lightens it and the focused window keeps its 1.5 px accent outline **above** the picture. It
  appears with no animation. The caption does not change. The toolkit's image gains a corner radius
  and this cover placement.
- **Privacy:** pixels only in memory; `Debug` prints sizes. When the menu starts to close or to
  travel away, the worker is cancelled; the pictures stay drawn while the menu is still on screen
  (no flash back to icons) and every picture and texture is released as soon as it is gone, or at
  once if the session locks. A reply for an earlier opening is dropped.
- **Without the protocol:** one debug line, icons as today.

## 7. Order and landing

1. `U05` in `NIRI-MELIBEA`, checked in a nest. Installing (`scripts/install.sh`) and committing wait
   for the author; the installed compositor counts from the next login.
2. `CEL-D-023`, planned after `CEL-D-022` lands (its plan needs that code), checked in a nest against
   the `U05` binary, landed with `scripts/land-unit.py` only on the author's word.

The shell can land before or after the compositor is installed.

Both units expose window content, so their final review counts as security: another model than the
implementer's, at most three rounds.

## 8. Left to the builder

Module and file names, how pending frames are stored and where the sweep over sessions runs, the
exact shape of the shell's worker messages, and how the tile's picture area layers picture, hover
and outline.
