# Session Veil

One black layer over every output.
It hides sleep and wake, so the monitors go dark together and come back together.
niri draws it above everything: windows, layer surfaces, the pointer and the session lock.

The veil is on by default.
Every setting is optional.

```kdl
veil {
    // off
    margin-ms 300
    wait-timeout-ms 6000
    black-cap-ms 8000
    startup-cap-ms 3000
}
```

### `off`

Never draw the veil.
`veil-out` and `veil-in` then do nothing.

### `margin-ms`

How long to wait after the last output is ready before fading in.
From 0 to 65535 milliseconds; 300 by default.

### `wait-timeout-ms`

After a wake, fade in whatever is ready this long after the wake, even if an output never answers.
From 0 to 65535 milliseconds; 6000 by default.

### `black-cap-ms`

The longest the veil stays black without a wake or `veil-in`.
Time asleep does not count.
From 0 to 65535 milliseconds; 8000 by default.

### `startup-cap-ms`

At startup, the longest niri waits for the shell's `veil-in` once every output is ready.
From 0 to 65535 milliseconds; 3000 by default.

## Behavior

- **Fade out.** `veil-out` fades every output to black over 350 ms and keeps it black. A second request while black or fading out does nothing. Before the system sleeps, logind's `PrepareForSleep` does the same, so a fade the shell already asked for is never restarted. niri takes no sleep inhibitor of its own.
- **Wake.** Resuming from sleep, switching back to niri's VT and powering the monitors on after `power-off-monitors` hold every output black. niri queues a frame on every output, even one with nothing new to show. An output is ready at its first completed page flip after the wake. When every enabled output is ready, niri waits `margin-ms` and fades all of them in together over 500 ms. An output that never flips does not keep the others black past `wait-timeout-ms`. An output unplugged during the wait is no longer waited for.
- **Startup.** On a TTY, niri starts black and waits for every output, then for the shell's `veil-in`, at most `startup-cap-ms` after the outputs are ready. A nested (winit) or headless niri starts clear.
- **Black never lasts.** Without a wake, the veil fades in after `black-cap-ms`. This covers a refused suspend, a failed power off or log out, and a shell that died after `veil-out`.
- **Input passes.** The veil holds no input. The key or click that wakes the screen reaches the focused window.
- **The lock.** Locking the session does not touch the veil. A lock taken while the veil is black stays hidden until the veil fades in.
- **Captures.** Screenshots and screencasts show the veil too. `do-screen-transition` leaves it out of the picture it fades from.
- **Clients under a black veil.** While the veil is fully black, niri draws nothing under it. Surfaces under it get no presentation feedback for those frames and get frame callbacks only from niri's one-second fallback, not at the output's refresh rate. A client therefore cannot learn from `wp_presentation` or frame callbacks that it is on screen while the veil is black. The shell should send `veil-in` once it has committed its first buffer on every output, and leave the rest to the startup cap.
- **Reduced motion.** With `animations { off; }` both fades are cuts. The wait for every output stays.

The fades use the curve `cubic-bezier(0.22, 0.25, 0, 1)`.

## The lock's crossfade

Taking and releasing the session lock fade instead of cutting.

- **Lock.** When the lock surfaces are ready, niri captures each output and draws that picture over the lock. Over 350 ms it fades out and blurs towards the lock's own backdrop. The blur matches Celestina's lock: a Gaussian of about 1 % of the output's longest side, 19 px on a 1920×1080 output and 39 px on a 3840×2160 one.
- **Unlock.** niri captures the lock's last frame and fades it out over the desktop in 500 ms, without blur.
- **Not hidden yet on the first frame.** niri still confirms the lock (`locked`, logind's `LockedHint`) on its first frame, but that frame shows the desktop picture almost opaque over the lock, and the picture takes up to 350 ms to fade. A client that reads `locked` as "the lock is visible" is wrong for those 350 ms. Before sleep the veil covers this: see below.
- **Never in the way.** The lock and the unlock are not delayed. The captured picture holds no input: the lock's prompt, and after an unlock the desktop, take keys and clicks from the first frame of the fade.
- **Only on the screen.** Screenshots, screencasts, the screenshot UI and the colour picker never see the captured picture. They show the lock, or the desktop, at once.
- **Under the veil.** No crossfade starts while the veil is fading out, black, waiting or fading in, or while the monitors are off. `veil-out` and logind's `PrepareForSleep` end a crossfade at once. So do a wake (resume, switching back to niri's VT, powering the monitors on) and powering the monitors off, even with the veil `off`, so a frozen picture never comes back after a sleep. If niri handles `PrepareForSleep` only after the system has slept, the wake ends it.
- **Reduced motion.** With `animations { off; }` both are cuts.

Both fades use the curve above. `do-screen-transition` keeps its own timing: a 250 ms freeze, then a linear 500 ms fade.

## IPC actions

```sh
niri msg action veil-out
niri msg action veil-in
```

Over the [IPC socket](./IPC.md) they are these lines, and niri answers `{"Ok":"Handled"}`:

```json
{"Action":{"VeilOut":{}}}
{"Action":{"VeilIn":{}}}
```

`veil-in` fades the veil in at once.
During the startup wait it is the shell's word that its bar is on every output, and niri still waits for every output to be ready.
Both actions work while the session is locked.
