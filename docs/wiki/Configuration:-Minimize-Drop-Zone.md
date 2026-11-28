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
