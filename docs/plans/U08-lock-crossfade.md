# U08 · lock and unlock crossfade (copy of the approved plan section, 2026-12-03)

Branch U08 from U07 d364565f (U07 not merged yet). Spec: /home/toni/.config/Claude/side-session-notes/local_c31537df-5b22-4e2f-a4f2-e77d53285ffa/sdd/spec.md

## U08 · Melibea: lock and unlock crossfade (variant C)

### Task 1: capture and fade at lock and unlock

**Files:**
- Modify: `src/niri.rs` `unlock` (~6157) and lock acquisition (`LockState::Locked` set at ~3025 and
  ~4877), `src/ui/screen_transition.rs` (add `blur_to: Option<f32>` and `delay: Duration` per
  transition; existing `do-screen-transition` keeps `None` and 250 ms)
- Test: `src/tests/veil.rs` or new `src/tests/lock_transition.rs`

**Interfaces:**
- Consumes: `screen_transition::ScreenTransition`, the blur path already used for glass.
- Produces: `ScreenTransition::new(textures, start_at, duration, blur_to)`.

- [ ] **Step 1: failing tests:** `lock_crossfades_from_the_desktop` (on Locked, a transition exists
  with 350 ms duration, blur_to = the lock backdrop's radius, zero delay),
  `unlock_fades_the_lock_frame_out` (500 ms, no blur), `unlock_input_is_immediate` (a key right
  after unlock reaches the desktop client), `no_crossfade_under_a_black_veil` (veil Black → no
  transition created), `reduced_motion_cuts`.
- [ ] **Step 2–4:** fail, implement, pass. Blur radius: measure the lock backdrop's look in a nest
  (one screenshot pair), record the number in the plan copy.
- [ ] **Step 5:** commit `Crossfade into the session lock and out of it`. **Exit:** as U07.


## Blur radius (recorded 2026-12-03, implementer)

- Source: Celestina's lock backdrop = `celestina/src/wallpaper/thumbnail.rs` (`MAX_SIDE` 640, `BLUR_RADIUS` 6, `BLUR_PASSES` 3) on an output-sized decode, stretched back over the output.
- Box of 13 px: variance 14; three passes: 42. Sigma = sqrt(42) = 6.48 thumbnail px.
- On the output: sigma = 6.48 × max(1, longest side / 640) buffer px. 1920×1080: 19.44 px. 3840×2160 (DP-1): 38.88 px. 1280×720: 12.96 px.
- Kawase mapping, measured on a CPU copy of `blur_down.frag`/`blur_up.frag` (script `side-session-notes/.../u08/kawase-sigma.py`): sigma ≈ 2^passes × (0.76 × offset + 0.12). 19.44 → passes 3, offset 3.04 (measured 3/3.0 = 19.17). 38.88 → passes 4, offset 3.04 (4/3.0 = 38.57).
- No nest used: number from code + simulation, not from a screenshot pair.
- Code: `src/ui/screen_transition.rs` `lock_backdrop_sigma`, `blur_options`.

## State 2026-12-03

Branch `U08` (worktree `NIRI-MELIBEA.worktrees/U08`), head `ef9cff8c`, on top of `U07` `d364565f`. Not merged, not installed, not pushed. Merge U07 first, then U08.
Reviews: r1 (Sonnet, high) 2 medium and 4 low, fixed; r2 spec met. Left: capture latency unmeasured; no failing test for the screenshot-UI exclusion; the real lock-surface commit path and an unlock from `Locking` have no test; the end of a user's `do-screen-transition` on wake is not named in the wiki.
Blur: sigma sqrt(42) px of the 640 px thumbnail, scaled to the output's long side (19.44 px at 1080p, 38.88 px at 2160p); Kawase passes and offset from a CPU copy of the shaders, not read back from the GPU.

## VAL-U08 (author, after merge, `scripts/install.sh` and a new login)

- Lock with the lock binding: the desktop blurs into the lock over 350 ms on the three monitors; typing works at once.
- Unlock: the lock fades out over 500 ms; the desktop takes keys and clicks from the first frame.
- Suspend from the menu: no blur crossfade, the veil's black covers it.
- Print or the colour picker during the 500 ms after unlock: the picture has no fade in it.
