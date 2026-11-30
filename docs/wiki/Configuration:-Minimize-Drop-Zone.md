# Minimize Drop Zone

A corner of the screen where releasing a moved window minimizes it.
The window is not placed where you dropped it.

This block is off by default.

```kdl
minimize-drop-zone {
    corner "bottom-left"
    radius 200
    anchor x=65 y=-105 width=40 height=40
}
```

All three children are required.

### `corner`

The screen corner the zone sits in. Only `"bottom-left"` is accepted.

### `radius`

The size of the zone, in logical pixels. It must be greater than 0.
The zone is a quarter disc around the corner, on every output.

### `anchor`

The rectangle the minimizing window travels to, in logical pixels.
`x` and `y` are relative to the corner, and `y` grows downwards, so a negative `y` is above the bottom edge.
`width` and `height` must be greater than 0.

With the values above, the rectangle's centre is 85 pixels from the left edge and 85 pixels above the bottom edge.

## Behavior

Release an interactive move with the pointer inside the zone and niri minimizes the window, with the mouse or with touch.
The window's transient family goes with it, as with the minimize action.

- Restoring the window puts it back where you picked it up. A floating window comes back floating. If that workspace or its output is gone by then, the window returns to the active workspace.
- A drag that does not pass the drag threshold is not a drop.
- The zone is off while the overview is open, and for the whole of a move that started with the overview open.
- Inside the zone, the drag edge gestures (`dnd-edge-view-scroll` and `dnd-edge-workspace-switch`) do not start. A gesture already counting down is cancelled.
- If the anchor is outside the output, or animations are off, niri uses the ordinary minimize transition. It minimizes the window in either case.

### Pull cue

A window you are moving shrinks and dims as the pointer nears the zone's corner.
The cue is off while the overview is open and for a move that began in the overview.

With `d` the pointer's distance to the corner in logical pixels and `r` the zone's `radius`:

- `t = clamp((r + 240 - d) / 300, 0, 1)`
- scale: `1 - 0.6 t`
- opacity: `1 - 0.4 t`

With `radius 200`, the cue starts 440 pixels from the corner and is full at 140 pixels, where the scale is 0.4 and the opacity 0.6.

The scale is about the pointer, so the point you grabbed stays under it.
Leaving the range restores full size and opacity.

Releasing outside the zone grows the window back within the window-movement animation.
Releasing inside starts the minimize from the size and opacity the window has.

The range follows the radius. It has no setting of its own.

### Travel

An anchored minimize (the drop, or a `minimize-window` action with an anchored transition) and an anchored restore (`restore-window` with an anchored transition) travel for 450 ms on an ease-in-out curve, `cubic-bezier(0.4, 0, 0.2, 1)`.
The path bows 80 logical pixels off the straight line at its half-way point. Both directions follow the same physical curve.

The window blurs toward the anchor: sharp at the window end, fully blurred at the anchor end. It fades as before.

The travel has no config of its own. `animations { off }` and an off `window-close` or `window-open` switch it off.
A minimize or restore without an anchor, and the ordinary close and open animations, are unchanged.

A restore travels only when the client sends an anchor.

### Where a drop travels

By default a drop travels to the `anchor` of the block.
A shell that draws its own bubble can say where instead, per output, with two actions:

```
niri msg action set-minimize-drop-anchor --output DP-1 --x 20 --y 300 --width 160 --height 108
niri msg action clear-minimize-drop-anchor --output DP-1
```

Over the [IPC socket](./IPC.md) they are `{"SetMinimizeDropAnchor":{"anchor":{"output":"DP-1","x":20.0,"y":300.0,"width":160.0,"height":108.0}}}` and `{"ClearMinimizeDropAnchor":{"output":"DP-1"}}`.
The rectangle is in logical pixels, relative to the output's top-left corner.

- A drop on an output travels to the last rectangle set for that output, else to `anchor`.
- niri forgets the rectangle when the output goes away and when the configuration reloads. It does not forget it when a move ends: clear it yourself.
- An unusable rectangle (empty output name, a non-finite number, a width or height of 0 or less) gets an error reply and changes nothing. A rectangle for an output that is not connected is not stored, and the reply is still `Handled`.
- A rectangle that lies outside its output gives the ordinary minimize, with no travel.
- Neither action cancels a touch or ends a move in progress, and neither leaves a binding mode with `exit-on-action`.

## IPC events

When `minimize-drop-zone` is set, niri sends three events on the [event stream](./IPC.md).
Without the block, niri sends none of them.

- `InteractiveMoveStarted { window, output, in_zone }` when an interactive move starts.
- `InteractiveMoveChanged { window, output, in_zone }` when the output under the pointer or `in_zone` changes.
- `InteractiveMoveEnded { window, minimized }` when the move ends.

`output` is the connector name of the output under the pointer.
`in_zone` is `true` when releasing now would minimize the window.

```json
{"InteractiveMoveStarted":{"window":7,"output":"DP-1","in_zone":false}}
{"InteractiveMoveChanged":{"window":7,"output":"DP-1","in_zone":true}}
{"InteractiveMoveEnded":{"window":7,"minimized":true}}
```

A move that starts with the overview open sends no events.
Pointer positions are not sent.
niri computes the events once per refresh, so a move that starts and ends within one refresh sends none.
