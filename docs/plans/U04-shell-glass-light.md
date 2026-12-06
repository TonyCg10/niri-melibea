# U04 · Shell glass: window shadows pass under it, and a specular edge

Large unit, three tasks. For the Celestina shell (design entry CEL-D-018): its glass
stops showing window shadows, and the compositor paints a "thick glass" light on the
edges of each glass shape.

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development.
> Steps use `- [ ]`. Read `AGENTS.md` first.

**Goal:** two per-rule `background-effect` options, `window-shadows false` and
`specular-top` / `specular-bottom`, working on layer surfaces and their pop-ups.

**Architecture:** window shadows are not drawn where a layer with `window-shadows false`
declares its blur region, so that layer's blur samples windows and wallpaper without
them. The specular edge is one extra render element above the layer's surface: a mask of
the blur region (one texel per logical pixel) drawn through a fragment shader that finds
the outline and lights it by the direction it faces.

**Tech stack:** Rust, Smithay GLES renderer, GLSL ES 1.0, knuffel (KDL), insta snapshots.

**Spec:** this file. The approved look is the nested prototype of 2026-11-28
(author: "Aprobado, plan"). Evidence, outside the repository:
`~/.config/Claude/side-session-notes/local_60bef531-f07c-4fb5-8e2a-134afbce5d25/d018-proto/`
(`1-…5-*.png` comparisons, `raw/`, `proto.diff`, `kit/`). `proto.diff` is throwaway:
its shadow part shows the mechanism, its specular part computes on the CPU and must not
be copied. It applies to `f3219392`.

## Global constraints

- Base: `main` at `f3219392`, in a worktree `../NIRI-MELIBEA.worktrees/u04` on branch
  `u04-shell-glass`. `main`'s working tree holds uncommitted U01–U03; do not touch it,
  never stash, reset or switch its branch.
- Private cargo target on disk: `CARGO_TARGET_DIR=~/.cache/melibea-u04-tgt` (`/tmp` is RAM).
- Keep the diff against upstream small. New fork files start with a `//!` line. No
  reformatting of upstream files.
- Checks before each commit: `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- Commit subjects in English, on the unit's branch only. No push, no merge into `main`,
  no `scripts/install.sh`, no edit of `~/.config/niri/config.kdl`: each needs the
  author's word.
- Nested niri only. Never `niri msg` or `celestina` from a tool shell; never `pkill` by
  name. One nest at a time on the machine: start it through the kit's `run.sh`, which
  takes Celestina's host-wide lock (`celestina/scripts/nest-run.sh`).
- Both options default to today's behaviour. A config without them renders exactly as
  before.

## Decisions

- **KDL**, inside any `background-effect {}`:
  - `window-shadows false`: window shadows are not drawn under this surface's blur region.
    `true` or absent: as today.
  - `specular-top 0.55`, `specular-bottom 0.22`: opacity (0 to 1) of the white edge light
    on top-facing and bottom-facing edges. Absent or `0`: none. The edge is drawn when
    either is above 0.
  - They take effect on layer surfaces and, through `popups { background-effect {} }`,
    on their pop-ups. Window rules parse them and ignore them (non-goal).
- **Shadows.** "The blur does not see shadows" is done by not drawing tile shadows inside
  the blur region rectangles of those surfaces. The glass is opaque blurred backdrop, so
  nothing else changes on screen. Known limit, accepted in the prototype: the blur kernel
  still picks a little shadow from just outside the glass edge.
  - Only tile (window) shadows are cut. A layer's own `shadow {}` and the overview's
    workspace shadows are not.
  - The cutout reaches the shadow element through a scoped thread-local set in
    `Niri::render` and read where `Tile` pushes its shadow. Reason: `RenderCtx` is built
    in about twenty places and `Shadow::render` has four callers; a field would touch all
    of them in upstream files. The guard clears it on drop.
  - Renders that do not go through `Niri::render` (a window screencast) get no cutout.
- **Specular.** Constants in the fork's file, not options: line width `1.2` logical px,
  inner stroke; smoothing Gaussian sigma `1.6` logical px over a 7×7 kernel; top falloff
  `up²`; bottom ramp `clamp((down − 0.5) / 0.5, 0, 1)`. `up` is the y component of the
  mask's normalised gradient (1 on a top edge, −1 on a bottom edge), `down = −up`.
  - Shader, per fragment, with `B` the smoothed mask and `g` its gradient, both from one
    kernel loop over the mask texture (LINEAR filter, clamp to edge):
    `d = (B − 0.5) / |g|` (logical px inside the outline);
    `cov = clamp(d·s + 0.5, 0, 1) · clamp((1.2 − d)·s + 0.5, 0, 1)` with `s` the output
    scale; `a = up > 0 ? top·up² : bottom·ramp(−up)`; output premultiplied white
    `vec4(cov·a)`. Discard where `|g| < 1e-4`.
  - The mask is RGBA8, one texel per logical pixel, cropped to the region's bounding box
    plus 6 px of padding, uploaded with `TextureBuffer::from_memory` at scale 1 only when
    the region or the bounding box changes (key: hash of the rectangles). At rest it
    costs nothing per frame.
  - The element sits above the surface's own elements, so the shell's tint does not dim
    it. It is skipped when the layer is blocked out.
  - No blur region, or an empty one: no edge. Straight vertical sides get no light; the
    light fades around corners (seen and accepted in the prototype).
- **Non-goals:** the wallpaper spotlight (Celestina's CEL-D-018); specular on windows;
  a geometry-shaped fallback without a blur region; tinting the light; changing
  `~/.config/niri/config.kdl` or Celestina's packaged profiles (follow-ups below).

## File structure

| File | Role |
|---|---|
| `niri-config/src/appearance.rs` | the three fields in `BackgroundEffectRule` and `BackgroundEffect`, merge |
| `niri-config/src/lib.rs` | parse test snapshot |
| `docs/wiki/Configuration:-Layer-Rules.md` | the options, marked as fork additions |
| `src/render_helpers/shadow_cutout.rs` (new) | cutout type, thread-local guard, damage subtraction |
| `src/render_helpers/shadow.rs` | `ShadowRenderElement` carries a cutout and applies it in `draw` |
| `src/layout/tile.rs` | attaches the current cutout to the tile's shadow elements |
| `src/niri.rs` | collects the cutout for an output, sets the guard around `render_inner` |
| `src/render_helpers/background_effect.rs` | `Options` carries the new fields so a change damages |
| `src/render_helpers/specular.rs` (new) | mask building, cache, `SpecularRenderElement` |
| `src/render_helpers/shaders/specular.frag` (new), `shaders/mod.rs` | the program |
| `src/layer/mapped.rs` | pushes the specular element for the layer and its pop-ups |

## Review focus

- Region changes every frame (menu opening, the liquid drop): no stale shadow strip left
  behind and no hole where the glass was. Pinned by the nest check in Task 2.
- Layer unmapped, or the rule turned off by a config reload: shadows come back in the
  same frame. Pinned by `Options` equality (Task 1 test) and the nest check.
- Fractional scale 1.5: cutout rectangles of adjacent 2 px bands stay adjacent (no
  1-physical-pixel shadow lines). Pinned by `cutout_rects_stay_adjacent_at_fractional_scale`.
- A panic or early return between setting and clearing the thread-local must not leak a
  cutout into the next output's render. Pinned by `guard_clears_on_drop`.
- Shader fails to compile on a driver: no edge, one warning, nothing else breaks (same
  pattern as `gradient_fade`).
- Cost: mask upload per frame while a menu animates. Measure in the nest (Task 3) and
  report; no optimisation without a number.

## Task 1: the options

**Files:** `niri-config/src/appearance.rs`, `niri-config/src/lib.rs`,
`src/render_helpers/background_effect.rs`, `docs/wiki/Configuration:-Layer-Rules.md`.

**Produces:** in both `BackgroundEffectRule` and `BackgroundEffect`:
`window_shadows: Option<bool>`, and `specular_top` / `specular_bottom`
(`Option<FloatOrInt<0, 1>>` in the rule, `Option<f64>` resolved, merged like `noise`).
On `BackgroundEffect`: `pub fn specular(&self) -> Option<(f32, f32)>`, `Some((top, bottom))`
when either is above 0.

- [ ] Failing tests in `appearance.rs` `mod tests`:
  `background_effect_shell_glass_options_parse` (a `layer-rule` with
  `window-shadows false`, `specular-top 0.55`, `specular-bottom 0.22` resolves to
  `Some(false)`, `Some(0.55)`, `Some(0.22)`; `specular-top 1.5` is a parse error);
  `background_effect_specular_is_none_without_light` (`specular()` is `None` for default
  and for both `0`, `Some((0.55, 0.))` for top only); merge keeps an earlier rule's value
  when a later rule does not set it.
- [ ] `cargo test -p niri-config background_effect` fails to compile.
- [ ] Add the fields, the merge and `specular()`. Update the struct literals and the
  inline snapshot in `niri-config/src/lib.rs` by hand (`cargo-insta` is not installed;
  the new fields print as `None`).
- [ ] `background_effect.rs`: add `window_shadows: bool` (default `true`) and
  `specular: Option<(f32, f32)>` to `Options`, filled in `update_render_elements`, so the
  existing comparison damages the effect when they change. `is_visible` unchanged.
- [ ] Wiki: under `#### background-effect` of the layer rules page, the three options
  with one example, each marked "Melibea fork".
- [ ] All three checks pass. Commit: `Add window-shadows and specular options to background-effect`.

## Task 2: window shadows pass under the glass

**Files:** `src/render_helpers/shadow_cutout.rs` (new), `src/render_helpers/mod.rs`,
`src/render_helpers/shadow.rs`, `src/layout/tile.rs`, `src/niri.rs`.

**Consumes:** `BackgroundEffect::window_shadows`; `get_cached_blur_region`
(`src/handlers/background_effect.rs`).

**Produces**, in `shadow_cutout.rs`:

```rust
pub type ShadowCutout = Arc<Vec<Rectangle<i32, Physical>>>;
/// Logical rects at `offset`, to output-physical, rounding extremities.
pub fn push_rects(out: &mut Vec<Rectangle<i32, Physical>>, rects: &[Rectangle<i32, Logical>],
                  offset: Point<f64, Logical>, scale: f64);
/// `damage` (relative to `dst.loc`) minus the cutout.
pub fn cut_damage(damage: &[Rectangle<i32, Physical>], dst: Rectangle<i32, Physical>,
                  cutout: &[Rectangle<i32, Physical>]) -> Vec<Rectangle<i32, Physical>>;
pub struct CutoutGuard;                       // clears the thread-local on drop
pub fn set_current(cutout: Option<ShadowCutout>) -> CutoutGuard;
pub fn current() -> Option<ShadowCutout>;
```

and `ShadowRenderElement::with_cutout(self, Option<ShadowCutout>) -> Self`.

- [ ] Failing tests in `shadow_cutout.rs`:
  `cutout_rects_stay_adjacent_at_fractional_scale` (bands `(0,0,10,2)` and `(0,2,10,2)`
  at offset `(0.0, 8.0)`, scale 1.5: first ends at the y where the second starts, for
  every band of a 20-band column); `cut_damage_removes_the_cutout` (damage `0,0 100×100`,
  dst at `(10,10)`, cutout `30,30 20×20` output coords: no result rect intersects
  `20,20 20×20`, total area `10000 − 400`); `cut_damage_without_overlap_is_identity`;
  `guard_clears_on_drop` (`current()` is `Some` inside the scope, `None` after).
- [ ] Run them: fail to compile.
- [ ] Implement the module (`Rectangle::subtract_rects_many_in_place` does the cut).
- [ ] `shadow.rs`: field `cutout: Option<ShadowCutout>` (`None` in `new` and `empty`),
  `with_cutout`, and in the GLES `draw` pass `cut_damage(..)` instead of `damage` when
  it is set.
- [ ] `tile.rs` (the `self.shadow.render(...)` call near line 1579): map each element
  through `.with_cutout(shadow_cutout::current())`.
- [ ] `niri.rs`: `fn shadow_cutout_for_output(&self, output: &Output) -> Option<ShadowCutout>`
  walks `layer_map_for_output(output).layers()` (after review: a layer's own region only
  on Overlay, or Top unless `render_above_top_layer()`, with `blur != Some(false)`,
  clipped to the surface; pop-ups of every layer); for a mapped layer whose
  `rules().background_effect.window_shadows == Some(false)` adds its blur region at
  `layer_geometry.loc`; for its pop-ups, when
  `rules().popups.background_effect.window_shadows == Some(false)`, adds each pop-up's
  region at `loc + offset − popup.geometry().loc`. `None` when nothing was added. In
  `Niri::render`, `let _cutout = set_current(...)` just before `render_inner`.
- [ ] Checks pass. Commit: `Draw no window shadow under layers that ask for it`.
- [ ] Nest check with the kit (`run.sh after p1.sh`; point `NIRI` and
  `CELESTINA_NEST_NIRI` at this build, rewrite the kit's `N=` paths, set
  `window-shadows false` in `shadows.kdl`/`after.kdl`): compare with
  `raw/shadows-rest.png`; capsule glass over the shadow reads about 42/255 where
  "before" reads about 37. Add four shots during the menu opening (0.1 s apart): no
  shadow strip inside the glass, none missing outside. Save the shots in the notes
  folder under `u04/`.

## Task 3: the specular edge

**Files:** `src/render_helpers/specular.rs` (new), `src/render_helpers/shaders/specular.frag`
(new), `src/render_helpers/shaders/mod.rs`, `src/render_helpers/mod.rs`,
`src/layer/mapped.rs`.

**Consumes:** `BackgroundEffect::specular()`.

**Produces**, in `specular.rs`:

```rust
pub struct Mask { pub origin: Point<i32, Logical>, pub size: Size<i32, Logical>, pub data: Vec<u8> }
/// RGBA8, 255 inside the rects, 6 px padding; `None` for no rects or more than 16 M texels.
pub fn build_mask(rects: &[Rectangle<i32, Logical>]) -> Option<Mask>;
pub fn region_key(rects: &[Rectangle<i32, Logical>]) -> u64;
pub struct SpecularRenderElement { /* mask texture element, program, top, bottom, scale */ }
pub fn render_for_surface(renderer: &mut GlesRenderer, surface: &WlSurface,
    loc: Point<f64, Logical>, scale: f64, light: (f32, f32),
    push: &mut dyn FnMut(SpecularRenderElement));
```

`Shaders` gets `pub specular: Option<GlesTexProgram>`, compiled like `gradient_fade` with
uniforms `light` (`_2f`: top, bottom), `texel` (`_2f`: 1/mask size) and `out_scale` (`_1f`).

- [ ] Failing tests in `specular.rs`: `mask_covers_rects_with_padding` (rects
  `(10,8,100,2)` and `(12,10,96,2)`: origin `(4,2)`, size `112×16`, texel at logical
  `(10,8)` is 255, at `(9,8)` and `(10,12)` is 0); `mask_is_none_for_empty_region`;
  `region_key_changes_with_any_rect` and is equal for equal input.
- [ ] Run them: fail to compile.
- [ ] Implement `build_mask` and `region_key`.
- [ ] `specular.frag` and its compilation, as in Decisions. Follow
  `gradient_fade.frag` for the texture-shader preamble and `v_coords`.
- [ ] `SpecularRenderElement`: model it on `GradientFadeTextureRenderElement` (wraps a
  `TextureRenderElement<GlesTexture>`, draws with `render_texture_from_to` and the
  program; without the program it draws nothing). The texture buffer is created at
  scale 1 so one texel is one logical pixel; the element is placed at `loc + mask.origin`.
- [ ] `render_for_surface`: cache `(key, TextureBuffer)` in the surface's `data_map`
  (see `SurfaceBackgroundEffect` in `background_effect.rs`); rebuild only when the key
  changes.
- [ ] `layer/mapped.rs`: add `Specular = SpecularRenderElement` to
  `LayerSurfaceRenderElement`; in `render_normal`, before the surface's elements and only
  when not blocked out, and in `render_popups` with the pop-up's rules and `surface_loc`,
  call `render_for_surface` when `specular()` is `Some`. Location rounded to physical
  pixels like the surface's.
- [ ] Checks pass. Commit: `Paint a specular edge on a layer's blur region`.
- [ ] Nest check with the kit (`after.kdl` with `specular-top 0.55`,
  `specular-bottom 0.22`): compare rest and menu shots with `raw/after-rest.png` and
  `raw/after-menu.png` at ×4; the line must be as crisp and sit on the same outline.
  Also: one shot at `--scale 1`; one with the volume pop-up open; the metrics of a menu
  opening (run the shell with `--metrics`, report frame times before and with the edge).
  Save under `u04/` in the notes folder.

## After the tasks

`/simplify` in the session, then the final review `U04.R` (`/code-review`, high), at
most two rounds. Then the author decides on merging into `main` (where U01–U03 wait
uncommitted; `src/niri.rs` and `niri-config/src/lib.rs` overlap) and on installing.

## Follow-ups, each needs the author's word

- `~/.config/niri/config.kdl`: add the three lines to the `celestina-…` layer rule and
  its `popups`, only after the new binary is the running one (an older niri rejects them).
- Celestina: the same in `packaging/niri/` and `celestina/scripts/dev-session.kdl`, and
  its strip list in `dev-session.sh` for a niri without the options.
- Melibea `ROADMAP.md`: one line for this fork change.
