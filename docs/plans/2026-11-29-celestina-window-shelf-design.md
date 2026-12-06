# Design: the shelf of minimized windows

- **Date:** 2026-11-29
- **Units:** `U06` (Melibea's niri fork, `NIRI-MELIBEA`), then three Celestina units: a
  `celestina-style` row, `CEL-D-030` (toolkit and providers, nothing visible) and `CEL-D-031` (the
  shelf). The two `CEL-D` ids are the next free ones when the units open; `CEL-D-027` to `CEL-D-029` are other sessions'.
- **Status:** draft, waiting for the author's approval
- **Home:** `docs/superpowers/specs/` of the suite repository, added by the next free
  `CEL-TRACKS-DOCS` unit; a copy goes to `NIRI-MELIBEA/docs/plans/` beside the `U06` plan.
- **Replaces:** the look and the surface of
  [the corner of minimized windows](2026-11-28-celestina-corner-bubbles-design.md) (`CEL-D-019`).
  What that design says about minimizing stays: niri alone minimizes, by the bind or by a drop in
  the corner zone.

## 1. Intent

The author asked on 2026-11-29 to replace the radial of minimized windows with a visual organizer
like the one of macOS (Stage Manager), now that the compositor can hand out the picture of one
window. In his words and his screen recording of macOS:

- Minimizing does not change: the bind, or dragging a window to the bottom-left corner.
- A minimized window becomes a small picture of itself on the left edge, turned inwards in 3D.
- The last frame is enough. The picture is still; it is never refreshed.
- When a window needs that strip of the screen, the shelf hides, as macOS does.
- To see a hidden shelf the pointer goes to the bottom-left corner, as today; the shelf then stays
  while the pointer is on the strip it occupies.

The shelf shows minimized windows only. It does not group windows and a click does not put the
other windows away; that part of Stage Manager is not asked for (a call, see §11).

## 2. Approved look

Preview, version 2, approved by the author on 2026-11-29 with the choices A1, P1 and F2:
<https://claude.ai/artifact/EhVC1JkCinuveLXNmRd8Wj> (source
`/home/toni/CODIGO/previews/2026-11-29-organizador-visual/index.html`; version 1 is
`index-v1.html`). Nested niri captures of the throwaway prototype, 2026-11-29:
`/home/toni/CODIGO/previews/2026-11-29-organizador-visual/nest/` (contact sheet
`spike-shelf-captures.png`). The preview is the reference for behaviour, sizes and motion; the
captures are the reference for the perspective and the glass. The unit that commits this design
copies the contact sheet under `docs/evidence/`.

All sizes are logical pixels. The shell is dark only. No tooltips.

**The thumbnail (A1).** The window's picture, shrunk to fit a 160×108 box keeping the window's
proportion, opaque, with 8 px corners (`radius.sm`), a 1 px inner hairline (`dividerStrong`,
`#ffffff24`) and its own shadow (0 8 22 px, black at 45 %). It is drawn as the perspective
projection of that rectangle turned 22° about its left edge, the right edge going away, with the
eye 520 px in front of the left edge's middle. The application's icon, 30 px, sits on the
bottom-left corner, 9 px outside it on both axes. No title.

- Hover: the turn eases to 8°, the size to 1.06, and a `#ffffff14` veil lightens the picture.
  There is no keyboard focus state: the surface takes no keyboard (§8.1), so the focus ring the
  preview shows on Tab is not built.
- Pressed: size 0.96.
- A window with no picture (refused, failed, or not yet arrived): a box of the window's
  proportion, fitted to 160×108 as a picture would be, filled with `controlFill`, the icon 28 px
  in its centre. This is also the look of the gap kept for a window on its way in. The proportion
  is the last size the shell's niri model had for the window; a window the shell never saw on
  screen (minimized before the shell started) gets the full 160×108 until its picture arrives.

**The column (P1).** One column on the left edge, 20 px from it, 18 px between thumbnails, centred
on the middle of the output's height below the bar (the preview's `(H + 40) / 2`). The most
recently minimized window is on top. The order never changes.

**Many windows.** Five thumbnails around the centre draw at full size. The next one on each side
draws at 70 % size, 60 % opacity and a 1.5 px blur; the one after at 45 %, 25 % and 4 px; further
ones are not drawn. Gaps shrink with their thumbnail. With five or fewer the centre is the middle of
the list; with more it starts on the third from the top, and one wheel step over the shelf moves it
by one window, between the third from the top and the third from the bottom. No scrollbar, no "+N".

**Hidden and shown.**

| State | When | What shows |
|---|---|---|
| Nothing | no minimized window and no drag | nothing; the surface draws no frame |
| Shown | the strip is free on this output | the column, no background |
| Hidden | a window occupies the strip | the concave scale of `CEL-D-019` in the bottom-left corner (48 px, `controlFill`, blurred) |
| Peek | hidden, and the pointer entered the scale | the column over the window, on the band (F2); it stays while the pointer is within 215 px of the left edge and hides when it leaves |
| Drag | an interactive move started on this output | the column with a gap on top for the dragged window |

**The band (F2).** While the column shows over a window (peek, or a drag over an occupied strip),
its only background is a band of compositor blur 250 px wide and as tall as the output: no tint, no
grain, no outline. The blur is full up to 150 px from the edge and fades to nothing at 250. Over a
free strip there is no band.

**Dragging a window.** As approved for `CEL-D-019`: the window shrinks and dims as it nears the
corner, and releasing it within 200 px of the corner minimizes it. New: when the move starts the
shelf shows on the output under the pointer with a gap on top, a `controlFill` box of the dragged
window's proportion with its icon at 45 % opacity, 85 % while the pointer is in the zone. On
release in the zone the window travels to that gap.

**Motion.** Celestina's tokens: `fast` 100, `normal` 200, `slow` 350 and `exit` 150 ms with the
`ONE_UI` curve.

- Show and hide: the column slides 230 px from and to the left and fades, `slow`. The band and the
  scale fade, `normal`.
- A thumbnail changing place or size, the turn and the size on hover: `normal`. Entering and
  leaving: a fade, `exit`.
- Minimize, by a drop or by the bind: the shelf shows on the window's output with a gap on top
  (over a covered strip, on the band) and the compositor's anchored travel (450 ms, the curve and
  blur approved as M1) ends on the gap's rectangle, flat. The gap stays for 450 ms from the moment
  the window enters the list, a timer in the shell that mirrors the travel; then the thumbnail
  takes the gap's place flat and turns to 22° in `normal`. The shelf stays 1200 ms from the
  minimize (the corner's hold today) and then hides if its strip is covered.
- Restore: the thumbnail leaves at once and the compositor's travel starts from its rectangle.
- Reduced motion: slides, turns and size changes are instant; fades stay.

## 3. Goals, non-goals, anti-goals

- **Goals:** the shelf replaces the radial; a still picture per minimized window; the shelf never
  covers a window unless asked through the corner or a drag; minimize and restore keep their
  anchored travel; on a compositor without `U06` the shell still works (§9).
- **Non-goals:** grouping, pinning or reordering; a click that swaps the stage; live or refreshed
  pictures; per-output lists (Melibea's projection names no output: every output shows the same
  list); keyboard navigation inside the shelf beyond Tab focus (the selector `Mod+B K` stays the
  keyboard path); a setting for the side, the size or the look; a light scheme.
- **Anti-goals:** a shell that decides compositor state (Celestina never minimizes because of a
  drop); pixels on disk, in a log or on the bus; a picture of a blocked window or of a locked
  session; a shelf that steals clicks from the window under it while hidden.

## 4. Facts the design rests on

Read-only study of both repositories and a throwaway prototype on 2026-11-29 (nested Melibea at
scale 1.5 on DP-1, AMD RX 9070; fork worktree `NIRI-MELIBEA.worktrees/spike-shelf` tip `fa347f17`,
shell worktree `CELESTINA.worktrees/spike-shelf` tip `91395c82`; facts file
`organizador/hechos-spike.md` in the session notes, not committed).

- A minimized window keeps its `Mapped` and its last buffer in `Layout.minimized`. With the capture
  rule widened, kitty, a GTK 4 dialog, LibreWolf and an Xwayland client each gave a picture right
  after minimizing, 65 s later, and to a client that connected after the minimize. Compositor time
  2.6 to 4.0 ms per capture of a 1884×2040 window.
- The picture is the last buffer the client committed. A client may commit once more after it is
  minimized (kitty did) and then stops, because minimized windows get no frame callbacks.
- A capture has alpha: a GTK dialog has transparent corners, kitty an alpha of 240.
- The shell's painter wraps femtovg 0.27: 2×3 affine transforms only, no textured triangles. A
  picture cut in vertical strips of 4 device px, each one affine fill, is indistinguishable at 1:1
  from a per-pixel warp and costs 0.14 ms for nine thumbnails, still or animating. The warp costs
  1.2 ms of CPU per animating thumbnail per frame.
- Nine blurred shadow layers per frame cost 0.18 ms and are the largest part of a frame.
- `Painter::blurred` does not nest, and femtovg has no group opacity.
- niri has no perspective transform; its anchored travel scales and moves only.
- niri's IPC gives no on-screen position for tiled windows (`tile_pos_in_workspace_view` is `Some`
  only for floating ones) and no view offset. The compositor has `tiles_with_render_positions()`.
- A drop minimizes towards the static `anchor` of `minimize-drop-zone`; a minimize or restore asked
  over IPC carries its own rectangle (`WindowTransition::Anchored`).
- The blur falloff of M13 is radial from the bottom-left corner
  (`niri_effect_mask`, `postprocess.frag`); a variant measured from the left edge is a few lines of
  shader plus the plumbing of one more uniform. The prototype's band looks like the preview's.
- Layers: windows draw over Bottom and Background, which move with the workspace and shrink in the
  overview; Top draws over windows and under a fullscreen window.
- The toolkit has no anchoring to the whole left edge; the prototype added one.
- Not verified: the lock refusal for a minimized window (code path unchanged); a Chromium-family or
  Electron client; a game; a suspended (M12) window; a window minimized for longer than 65 s; a
  minimized window whose output changed scale or went away; the band over a window narrower than
  250 px, in the overview and during a workspace switch; real three-monitor use.

## 5. Approaches

Each row was put to the author on 2026-11-29 with the first option recommended; he answered by
choosing to prototype before the plan and corrected none.

| Question | Picked | Not picked |
|---|---|---|
| Where the picture comes from | The fork lets a minimized window be captured; the shell asks once and keeps the picture | Keeping the fork's unmap snapshot: it is the tile with its decorations, rendered for the output, and does not exist when the animation is off |
| Who knows the strip is occupied | The fork computes it per output and sends an event | The shelf on the Bottom layer, covered by windows: it would move with a workspace switch, shrink in the overview and could not show over a window. Computing it in the shell: IPC has no position for tiled windows |
| The 3D turn | The window travels flat; the shell's picture turns on arrival | Turning the live window in niri: a new render path in the compositor for one transition |
| How the shell draws the turn | Affine vertical strips in the painter | A CPU warp (7 ms per frame with nine animating); femtovg's triangles (private; needs a fork of femtovg); raw GL beside femtovg (`unsafe` outside `egl.rs`) |
| Where a dropped window travels | The shell tells the fork the gap's rectangle for each output | The static config anchor: the gap moves with the number of windows, so the window would land beside it |
| The band | A falloff measured from the left edge, beside the radial one | No band (F1): the author chose F2 |

## 6. Compositor (`U06`)

Four additions. None changes the behaviour of a session whose configuration and clients do not use
them.

### 6.1 Capture of a minimized window

- The single rule (`capturable_window`) also finds a window among the minimized tiles, with the
  scale its tile last had. The lock refusal and the `block-out-from` refusal apply to it unchanged.
  A closed window stays refused.
- One picture per session while the window stays minimized: the first frame request of a session is
  served at once; a frame pending when the window is minimized is served at once; a later request
  while it stays minimized stops the session (`stopped`), so no client waits for a commit that will
  not come. Restoring the window returns the session to the normal pacing.
- Size: the window's geometry times the scale its tile last had. If the output changed scale or
  went away meanwhile the picture keeps the old scale (accepted).
- What is newly exposed: an unrestricted client can read the last content of a minimized window.
  It could already read it until the instant it was minimized, and any hidden workspace (`U05`).
- Tests (headless): a minimized window is captured once; a pending frame is served at the minimize;
  the second request stops; `block-out-from` and a lock refuse; a closed window refuses.

### 6.2 The strip's occupancy

- A top-level block, off by default:

  ```kdl
  minimize-shelf {
      width 250
  }
  ```

  The strip of an output is the rectangle `width` wide along its left edge, from the top of the
  working area (below the bar's exclusive zone) to the bottom of the output.
- An IPC event, sent only while the block is present: `MinimizeShelfChanged { output, covered }`.
  `covered` is true when a tile of the output's active workspace, tiled or floating, would
  intersect the strip once the view has settled (the target view position, not each animation
  frame), not counting a window in an interactive move. The event is sent for every output when a
  client starts the event stream and whenever the value changes, including after a workspace
  switch, an output change and a configuration reload.
- A fullscreen window covers the strip like any other; the Top layer is under it anyway.
- The overview does not change the value (a call).
- Tests: tiled and floating windows in and out of the strip, a scroll of the view, a workspace
  switch, the moved window ignored, no event without the block.

### 6.3 The drop's destination

- An IPC action: `SetMinimizeDropAnchor { anchor }` with the existing `BubbleAnchor`
  (`output`, `x`, `y`, `width`, `height`, output-local logical pixels), and
  `ClearMinimizeDropAnchor { output }`. A drop on that output travels to the last rectangle set;
  with none set, to the configured `anchor` as today. The value is forgotten when the output goes
  and when the configuration reloads. The fork does not track which client set it: the shell
  clears it itself when a move ends (a call), so a shell that dies mid-move leaves it until the
  next set, clear or reload.
- An ill-formed rectangle is refused as `BubbleAnchor::is_well_formed` already refuses one.
- The zone itself (`corner`, `radius`) stays configuration.
- Tests: a drop travels to the set rectangle, to the configured one after a clear, and a rectangle
  for another output is ignored.

### 6.4 A falloff from the left edge

- `background-effect {}` gains `falloff-from`, `"corner"` (the default, M13's radial from the
  bottom-left corner) or `"left"`: the blurred backdrop is multiplied by
  `1 - smoothstep(falloff-inner, falloff-outer, x)`, `x` the logical distance from the left edge of
  the effect's clip geometry.
- It must be right with `xray` on and off (the prototype ran `xray false` only).
- Documented in the wiki's layer-rule and window-rule pages; covered by the config tests.

### 6.5 Code and review

New fork files start with a `//!` line; upstream files only gain the wiring. `Celestina` parses the
new event and writes the new actions by hand, since it pins `niri-ipc` 26.4.0. §6.1 exposes window
content: the final review counts as security, another model than the implementer's, at most three
rounds. Installing (`scripts/install.sh`) and committing wait for the author; an installed
compositor counts from his next login.

## 7. Shell, nothing visible (`CEL-D-030`)

The seams the shelf needs, each with its tests, landed before it so the shelf's own diff is the
shelf.

- **Painter:** `Painter::picture_tilted`: a pixmap drawn as the perspective projection of a
  rectangle turned about its left edge (angle, eye distance, size factor), in vertical strips of 4
  to 8 device px with no antialiasing between strips. Tests on the strip geometry (the projected
  corners, monotonic edges, strips that tile the quad with no gap).
- **Toolkit:** an anchoring to the whole left edge (left, top and bottom; the height comes from the
  configure) in `celestina-wayland`.
- **Capture worker:** today one worker serves one "opening" of the mini mission control and a new
  opening supersedes the old. It becomes one worker with two askers, the menu and the shelf: a
  request of one never cancels the other's, the menu's go first, and still one window at a time and
  one worker in the process. The bounds of decision record 0027 stay (400 ms per window, 128 MiB,
  hostile numbers). A shelf request carries the box the picture must fit in (160×108 times 1.06 in
  device pixels); the picture is fitted, never cropped and never magnified.
- **The bake:** the worker shrinks the captured frame (with its alpha; the menu's `Thumb` has
  none) with the existing box filter to the thumbnail's
  device size times 1.06 (so hover never magnifies), composites it over the `card` colour so it is
  opaque, and writes the 8 px corners, the hairline and a 2 texel transparent border into the
  texels; the border gives the strips an antialiased outline with no clip. Pure, in
  `celestina-shell`, with tests.
- **Providers:** the niri provider parses `MinimizeShelfChanged` (as it parses the move events) and
  can send the two drop-anchor actions as hand-written requests.

Kind `maintenance`: nothing a person sees changes. The mini mission control's pictures behave as
before; its tests stay green.

## 8. Shell, the shelf (`CEL-D-031`)

### 8.1 The surface

One layer surface per output: namespace `celestina-shelf`, layer Top (under a fullscreen window, as
the corner is), anchored to the whole left edge, 250 px wide, exclusive zone -1, keyboard interactivity none (as
the corner: a layer surface that takes the keyboard would take the focus from the window). It
replaces `celestina-corner`; `celestina/src/corner` is removed with it (the radial, the arc, the
carousel), and the concave scale's geometry moves to the new module.

| State | Input region | Blur region |
|---|---|---|
| Nothing | empty | empty |
| Shown (free strip) | each thumbnail's rectangle | empty |
| Hidden | the scale's bands | the scale's bands |
| Peek | the strip, 215 px wide, the output's height | the band, 250 px wide |
| Drag, and the hold after a minimize | each thumbnail's rectangle | the band if the strip is covered, else empty |

A click that reaches the strip during a peek and hits no thumbnail does nothing; it does not pass
to the window. Without compositor blur the band paints nothing (the shelf then looks like F1) and
the scale paints the opaque glass fallback, as today.

### 8.2 State

- **Covered:** per output, from `MinimizeShelfChanged`. Until the first event for an output, and on
  a compositor that never sends one, the strip counts as covered: the shelf stays hidden until
  asked. The duty `duties.bubbles` gates the shelf as it gates the corner.
- **Peek:** opens when the pointer enters the scale; closes when the pointer leaves the strip or
  the surface, and when the list empties.
- **Drag:** from the move events of `CEL-D-019`, unchanged; the gap takes the dragged window's
  proportion from the shell's niri model (`tile_size`) and its icon from its `app_id`.
- **Landing:** when a window enters the list, by a drop or by the bind, the shelf of its output
  holds as §2 says: the gap for 450 ms, the shelf for 1200 ms. The shell has no event for the end
  of the compositor's travel and does not need one.
- **Sizes:** the shell remembers the last `tile_size` its niri model had for every window, so a
  window that enters the list has a proportion at once; the gap, the box and the rectangles sent
  to the compositor use it. When the picture arrives its own proportion (the window's geometry,
  without the tile's border) replaces it; the difference is the border's.
- **The list** is the one the corner reads today (Melibea's projection). The newest is the last one
  that entered it.

### 8.3 Pictures

- When a window enters the list the shell asks the worker for its picture, once. Until it arrives,
  and if it never does, the thumbnail is the plain box with the icon.
- A picture is kept in memory, already baked, until its window leaves the list, the duty goes off
  or the session locks; then it and its textures are released. After an unlock, and when the shell
  starts with windows already minimized, the shell asks again (the fork serves a minimized window
  at any time).
- At most 64 pictures; a longer list keeps boxes for the rest. `Debug` prints sizes only.
- One bake serves every output: it is made for the highest scale among the outputs present when
  it is asked, and is not asked again when outputs change (a later output of a higher scale shows
  it a little soft).
- The mini mission control still shows no minimized window; nothing of it changes.

### 8.4 Layout and drawing

- The layout of §2, as the preview's `slots()` computes it, is a pure function of the list, the
  centre, the output's size and the drag; it has the tests.
- Each thumbnail: its shadow, then the picture with `picture_tilted`, then the icon. The shadow is
  one pre-blurred pixmap per thumbnail size, drawn under the same projection, not a blur layer per
  frame. The far thumbnails draw inside `Painter::blurred` at their blur and opacity.
- A fade of a whole thumbnail (entering, leaving) draws it in a layer, because the painter has no
  group opacity.
- The surface redraws only while something animates.

### 8.5 Minimize, restore and the anchors

- Whenever the gap's rectangle on an output changes while a move is on that output, and when the
  move starts, the shell sends `SetMinimizeDropAnchor` with it; when the move ends it clears it.
- The minimize bind: today the shell's request carries no rectangle
  (`bubbles::minimize_action` sends a transition only to disable it under reduced motion). New:
  it carries the gap's rectangle on the focused window's output, from the shell's niri model
  (focused window, its output, its `tile_size`). If the model names no focused window or output,
  it sends none and the compositor's generic close visual runs, as today.
- A click on a thumbnail restores its window with the thumbnail's flat rectangle in the output's
  coordinates, as the corner does with its plate.
- The rectangles sent are the flat, unturned boxes.

### 8.6 What else changes

- `celestina/scripts/dev-session.kdl`: the layer rule's namespace becomes `celestina-shelf`
  (`xray false`, `noise 0.0`, `saturation 1.0`, `falloff-from "left"`, `falloff-inner 150`,
  `falloff-outer 250`); the `minimize-shelf` block is added; `minimize-drop-zone` stays.
  `dev-session.sh` strips the new words for a niri without `U06`, as it does for M13. The `phone`
  smoke phase follows the new namespace and log lines. Scripts are a sensitive path: three review
  rounds.
- `README.md` (the niri configuration the shelf needs), `STATUS.md`, `VALIDATION.md` (a row for the
  real session: three outputs, drop and restore on each, the look over light and dark windows, a
  browser and a game).
- Accessible names stay `"Restaurar {title}"` (the constant in `celestina/src/copy.rs`; "Restore
  {title}").

## 9. Without `U06`, and order

- A compositor without `U06`: no picture of a minimized window (boxes with icons), no occupancy
  event (the shelf stays hidden until the corner is touched), a drop travels to the configured
  anchor (the window lands beside its gap), and a band with `falloff-from` unknown is refused by
  the configuration. So, as for `CEL-D-019`, `CEL-D-031` lands only after the fork with `U06` is
  installed and the author's live niri configuration carries the new layer rule and block; both
  live edits are the author's.
- Order: `U06`; the `celestina-style` row; `CEL-D-030`; `CEL-D-031`. `CEL-D-030` may land before `U06`
  is installed.
- `CEL-D-031`'s final review counts as security (window content kept in memory): another model than
  the implementer's, at most three rounds.

## 10. Decisions and contracts to record

- **A new decision record** (the next free number, 0028 today): the shelf is the second surface
  that captures windows, which record 0027 says needs its own decision. A picture of a minimized
  window is taken once, kept in memory while the window stays minimized and released at a lock; the
  rest of 0027 holds.
- **Decision record 0003** (no dock) is amended again: the shelf is on an edge of the screen and is
  still not a dock; it shows native minimized state only and never gains launching, pinning,
  grouping or reordering without a new discussion.
- **`celestina-style/DESIGN.md`:** the named exception for the corner of minimized windows is
  rewritten for the shelf: blur-only glass with no tint for the band of `celestina-shelf`, 250 px,
  fading from 150 to 250, and the scale as before. It lands as a `celestina-style` row before
  `CEL-D-031`.
- **The window thumbnails design** (2026-11-29) listed the minimized corner as a non-goal; this
  design reopens that for the shelf only.
- **Melibea's `ROADMAP.md`** (repository `MELIBEA`) gets the milestone that names `U06` and the
  shelf; the daemon's code does not change.

## 11. Calls

Made by the writer; the author may overturn any of them.

1. The shelf shows minimized windows only; no groups and no swapping of the stage.
2. The concave scale stays as the sign that a hidden shelf has windows.
3. The thumbnail has its own shadow although window shadows are off in the author's niri.
4. A window with no picture shows a plain box with its icon.
5. Without compositor blur the band paints nothing.
6. During a peek the whole strip takes the pointer, so a click beside a thumbnail does not reach
   the window under it.
7. The strip counts as covered until the compositor says otherwise.
8. Occupancy looks at the settled view and ignores the overview.
9. Pictures are released at a lock and asked again at the unlock.
10. A picture is composited over the `card` colour (the preview used `#15171c`).
11. No keyboard focus on the shelf: the surface takes no keyboard, so the preview's focus ring is
    not built. The selector stays the keyboard path.
12. Namespace `celestina-shelf`; module name `shelf`.
13. The falloff of the band is a `smoothstep`, softer at both ends than the preview's straight
    gradient, as in the prototype's captures.
14. Over a white page the two farthest thumbnails (25 % opacity) are hard to see, with or without
    the band; left as it is.

15. A minimize by the bind shows the shelf for the landing, as a drop does, and it hides again
    after the hold if its strip is covered. The preview only showed the drop.
16. The gap and the hold are shell timers (450 ms and 1200 ms), not compositor events.
17. A box takes the proportion the window last had on screen; one bake at the highest output scale.

## 12. Settled while the plans were written (2026-11-29)

The three plans were written from the code after this design; where they and the text above
disagree, these lines win.

- **The preview's stage is a crop.** DP-1 is 3840×2160 at scale 1.5, so 2560×1440 logical; the
  preview drew 1100×960 of it and called it the whole height. Every size in logical pixels holds;
  on the real output the column takes less of the height than the preview suggests. The nested
  captures show the real proportion.
- **The centre** is the middle of the height below the bar's exclusive zone, 48 px in the shell
  (the preview used 40).
- **The gap** kept for a window on its way in is flat, not turned; a listed window with no picture
  is a turned box. The preview turned both.
- **The band does not fade.** It is the compositor's blur region, present while the column shows
  over a covered strip and is not fully faded; only the column and the scale fade.
- **Without compositor blur** the scale paints `controlFill` alone, as it does today (the opaque
  fallback was the radial's), and the band paints nothing.
- **The hold** of 1200 ms counts from the moment the window enters the list; a gap opened by a
  drop or a bind waits at most 1200 ms for that.
- **A peek** opens when the pointer enters the scale's own shape, not its 58 px square.
- **The picture is fitted** into the box, never cropped, and a side never goes under 16 px.
- **The painter gains a group layer** (`Painter::layer`) and the role `DividerStrong`; both are in
  the shelf's unit, its first task.
- **A niri with M13 and without `U06`** keeps the radial falloff, so the band's radii would draw a
  quarter disc; the nest profile strips them and says so.
- **Over the fork's capture rule:** a second minimize of the same window gives its session a new
  picture; the anchor actions do not cancel a touch move or leave a binding mode.

## 13. Left to the builder

Module and file names; how the worker's queue orders two askers; where the pre-blurred shadow is
cached; the strip width between 4 and 8 device px; how the fork stores the per-output drop anchor
and where the occupancy is recomputed; test names.
