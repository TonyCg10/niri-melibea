# Minimize Shelf

A strip along the left edge of every output.
niri tells the shell whether a window covers it, so the shell can show its minimized windows there only when nothing is in the way.
niri draws nothing on the strip.

This block is off by default.

```kdl
minimize-shelf {
    width 250
}
```

### `width`

Required.
The width of the strip, in logical pixels, from 1 to 65535.
A width larger than the output covers the whole output.

## The strip

The strip starts at the left edge of the output.
It runs from the top of the working area, below any exclusive layer surface such as a bar, down to the bottom of the output.
An exclusive layer surface on the left edge does not move the strip: the strip still starts at the output's edge, under that surface.

## What counts

A window covers the strip when its tile overlaps the strip in an area above zero.
Touching edges do not count.

- Tiled, floating and fullscreen windows of the active workspace count.
- Positions are the settled ones: where the tiles rest once the view stops scrolling. An animated scroll reports its end from the start, and a workspace switch reports the new workspace at once. A scroll that follows the pointer or the fingers (a touchpad or touch gesture, a drag of the view) has no end yet, so the value follows it.
- A floating window counts whether or not floating windows are shown.
- The window you are moving does not count once it follows the pointer.
- The overview does not change the value.
- Layer surfaces do not count.

## IPC event

When `minimize-shelf` is set, niri sends `MinimizeShelfChanged { output, covered }` on the [event stream](./IPC.md).
`output` is the connector name.
`covered` is `true` when a window covers the strip of that output.

```json
{"MinimizeShelfChanged":{"output":"DP-1","covered":true}}
```

A new event stream client gets one event for every output at the start, then one whenever a value changes.
niri computes the values once per refresh, so a change that comes and goes within one refresh sends nothing.

Without the block niri sends no event.
An output that goes away sends nothing.
Removing the block from the config forgets the values and sends nothing.
