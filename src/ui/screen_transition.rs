use std::time::Duration;

use anyhow::Context as _;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::Offscreen as _;
use smithay::utils::{Physical, Scale, Size, Transform};

use crate::animation::{Clock, Curve};
use crate::render_helpers::blur::{Blur, BlurOptions};
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::render_helpers::RenderTarget;
use crate::ui::veil::CURVE_STANDARD;

pub const DELAY: Duration = Duration::from_millis(250);
pub const DURATION: Duration = Duration::from_millis(500);

/// When a transition starts, how long it runs, and how its alpha falls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub delay: Duration,
    pub duration: Duration,
    /// `curveStandard` instead of linear.
    pub eased: bool,
}

/// `do-screen-transition`.
pub const SCREEN: Timing = Timing {
    delay: DELAY,
    duration: DURATION,
    eased: false,
};

/// Into the session lock: leaving, `motion.slow`.
pub const LOCK: Timing = Timing {
    delay: Duration::ZERO,
    duration: Duration::from_millis(350),
    eased: true,
};

/// Out of the session lock: arriving, `motion.ceiling`.
pub const UNLOCK: Timing = Timing {
    delay: Duration::ZERO,
    duration: Duration::from_millis(500),
    eased: true,
};

/// The blur of the lock's backdrop, as a Gaussian sigma in thumbnail pixels.
///
/// Celestina's lock shows the wallpaper as a thumbnail of at most 640 px a side, blurred by three
/// box passes of radius 6 (`celestina/src/wallpaper/thumbnail.rs`: `MAX_SIDE`, `BLUR_RADIUS`,
/// `BLUR_PASSES`), then stretched over the output. A box of `2r + 1` pixels has a variance of
/// `r (r + 1) / 3`: 14 for `r = 6`, 42 for three passes.
const LOCK_BACKDROP_SIGMA: f64 = 6.480_740_698_407_86; // sqrt(42)
/// The thumbnail's longest side.
const LOCK_THUMBNAIL_SIDE: f64 = 640.;

/// The lock backdrop's blur on an output of `size` buffer pixels, as a sigma in those pixels.
pub fn lock_backdrop_sigma(size: Size<i32, Physical>) -> f32 {
    let long = f64::from(size.w.max(size.h));
    // A picture that already fits is not shrunk, so its blur is not stretched either.
    let stretch = (long / LOCK_THUMBNAIL_SIDE).max(1.);
    (LOCK_BACKDROP_SIGMA * stretch) as f32
}

/// Dual Kawase passes and offset whose blur has about this sigma.
///
/// Measured on a CPU copy of `blur_down.frag` and `blur_up.frag` (bilinear fetches, an impulse,
/// the spread of the result): with 2 passes or more and offsets from 2 to 5 the sigma is
/// `2^passes * (0.76 * offset + 0.12)` within 5 %. Picks the fewest passes that keep the offset at
/// 4 or under; the lock's sigma (6.5 px or more) always needs 2 passes or more.
pub fn blur_options(sigma: f32) -> BlurOptions {
    let sigma = f64::from(sigma).max(1.);
    let mut passes = 1u8;
    while passes < 8 && sigma / f64::from(1u16 << passes) > 0.76 * 4. + 0.12 {
        passes += 1;
    }
    let offset = (sigma / f64::from(1u16 << passes) - 0.12) / 0.76;
    BlurOptions {
        passes,
        offset: offset.max(0.),
    }
}

/// Blurs a whole texture with the glass blur; `None` without the blur program.
pub fn blur_texture(
    renderer: &mut GlesRenderer,
    texture: &GlesTexture,
    options: BlurOptions,
) -> anyhow::Result<Option<GlesTexture>> {
    let Some(mut blur) = Blur::new(renderer) else {
        return Ok(None);
    };
    blur.prepare_textures(
        |fourcc, size| renderer.create_buffer(fourcc, size),
        texture,
        options,
    )
    .context("error preparing blur textures")?;
    let blurred = blur
        .render(renderer, texture, options)
        .context("error rendering blur")?;
    Ok(Some(blurred))
}

/// The picture a transition fades from.
#[derive(Debug)]
pub enum Frozen {
    /// One texture for each render target.
    EveryTarget([TextureBuffer<GlesTexture>; 3]),
    /// Only the screen; screencasts and screenshots see the new picture at once.
    ScreenOnly {
        sharp: TextureBuffer<GlesTexture>,
        /// The same picture blurred to `blur_to`; the fade blends into it as it runs.
        blurred: Option<(TextureBuffer<GlesTexture>, f32)>,
    },
}

#[derive(Debug)]
pub struct ScreenTransition {
    /// Texture to crossfade from.
    from: Frozen,
    timing: Timing,
    /// Monotonic time when to start the crossfade.
    start_at: Duration,
    /// Clock to drive animations.
    clock: Clock,
}

impl ScreenTransition {
    pub fn new(from: Frozen, timing: Timing, clock: Clock) -> Self {
        Self {
            from,
            timing,
            start_at: clock.now_unadjusted() + timing.delay,
            clock,
        }
    }

    pub fn delay(&self) -> Duration {
        self.timing.delay
    }

    pub fn duration(&self) -> Duration {
        self.timing.duration
    }

    /// The blur the picture reaches at the end, in buffer pixels (a Gaussian sigma).
    pub fn blur_to(&self) -> Option<f32> {
        match &self.from {
            Frozen::ScreenOnly {
                blurred: Some((_, sigma)),
                ..
            } => Some(*sigma),
            _ => None,
        }
    }

    /// Whether only the screen draws it (the lock's fades).
    pub fn is_screen_only(&self) -> bool {
        matches!(self.from, Frozen::ScreenOnly { .. })
    }

    pub fn is_done(&self) -> bool {
        self.start_at + self.timing.duration <= self.clock.now_unadjusted()
    }

    pub fn update_render_elements(&mut self, scale: Scale<f64>, transform: Transform) {
        // These textures should remain full-screen, even if scale or transform changes.
        let buffers: Vec<&mut TextureBuffer<GlesTexture>> = match &mut self.from {
            Frozen::EveryTarget(textures) => textures.iter_mut().collect(),
            Frozen::ScreenOnly { sharp, blurred } => {
                let mut v = vec![sharp];
                v.extend(blurred.as_mut().map(|(b, _)| b));
                v
            }
        };
        for buffer in buffers {
            buffer.set_texture_scale(scale);
            buffer.set_texture_transform(transform);
        }
    }

    /// Linear progress from 0 to 1, eased when the timing asks for it.
    fn progress(&self) -> f32 {
        // Screen transition ignores animation slowdown.
        let now = self.clock.now_unadjusted();
        let Timing {
            duration, eased, ..
        } = self.timing;

        let t = if self.start_at + duration <= now {
            1.
        } else if self.start_at <= now {
            (now - self.start_at).as_secs_f64() / duration.as_secs_f64()
        } else {
            0.
        };

        if eased {
            let (x1, y1, x2, y2) = CURVE_STANDARD;
            let curve = Curve::from(niri_config::animations::Curve::CubicBezier(x1, y1, x2, y2));
            curve.y(t).clamp(0., 1.) as f32
        } else {
            t as f32
        }
    }

    /// Pushes the frozen picture's elements, topmost first.
    pub fn render(
        &self,
        target: RenderTarget,
        push: &mut dyn FnMut(PrimaryGpuTextureRenderElement),
    ) {
        let progress = self.progress();
        let alpha = 1. - progress;

        let element = |buffer: &TextureBuffer<GlesTexture>, alpha: f32| {
            PrimaryGpuTextureRenderElement(TextureRenderElement::from_texture_buffer(
                buffer.clone(),
                (0., 0.),
                alpha,
                None,
                None,
                Kind::Unspecified,
            ))
        };

        match &self.from {
            Frozen::EveryTarget(textures) => {
                let idx = match target {
                    RenderTarget::Output => 0,
                    RenderTarget::Screencast => 1,
                    RenderTarget::ScreenCapture => 2,
                };
                push(element(&textures[idx], alpha));
            }
            Frozen::ScreenOnly { sharp, blurred } => {
                if target != RenderTarget::Output {
                    return;
                }
                let Some((blurred, _)) = blurred else {
                    push(element(sharp, alpha));
                    return;
                };
                // The picture is mix(sharp, blurred, progress) at `alpha`: the blurred copy on top
                // at `alpha * progress`, the sharp one under it at what makes up the rest.
                let (top, under) = blend_alphas(alpha, progress);
                push(element(blurred, top));
                push(element(sharp, under));
            }
        }
    }
}

/// Alphas for two layers, `b` over `s`, so that together they are
/// `alpha * (mix * b + (1 - mix) * s)` over what lies below.
fn blend_alphas(alpha: f32, mix: f32) -> (f32, f32) {
    let top = alpha * mix;
    let under = if top >= 1. {
        0.
    } else {
        alpha * (1. - mix) / (1. - top)
    };
    (top, under.clamp(0., 1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two premultiplied layers of one colour channel, `top` over `under` over `below`.
    fn composite(top: (f32, f32), under: (f32, f32), below: f32) -> f32 {
        let under = under.0 * under.1 + (1. - under.1) * below;
        top.0 * top.1 + (1. - top.1) * under
    }

    #[test]
    fn blending_two_layers_is_a_mix_at_the_alpha() {
        let (b, s, below) = (0.9, 0.2, 0.5);
        for alpha in [0., 0.3, 0.7, 1.] {
            for mix in [0., 0.25, 0.5, 1.] {
                let (top, under) = blend_alphas(alpha, mix);
                let got = composite((b, top), (s, under), below);
                let want = alpha * (mix * b + (1. - mix) * s) + (1. - alpha) * below;
                assert!(
                    (got - want).abs() < 1e-5,
                    "alpha {alpha} mix {mix}: {got} != {want}"
                );
            }
        }
    }

    #[test]
    fn the_lock_backdrop_blur_follows_the_output() {
        let sigma = |w, h| lock_backdrop_sigma(Size::from((w, h)));
        assert!((sigma(1920, 1080) - 19.442).abs() < 0.01);
        assert!((sigma(3840, 2160) - 38.884).abs() < 0.01);
        assert!((sigma(1080, 1920) - 19.442).abs() < 0.01);
        // Small outputs keep the thumbnail's own blur.
        assert!((sigma(640, 480) - 6.481).abs() < 0.01);
        assert!((sigma(320, 200) - 6.481).abs() < 0.01);
    }

    #[test]
    fn blur_options_match_the_measured_kawase() {
        // Measured: passes 3 offset 3 gives 19.17; passes 4 offset 3 gives 38.57.
        let o = blur_options(19.442);
        assert_eq!(o.passes, 3);
        assert!((o.offset - 3.04).abs() < 0.02, "{o:?}");
        let o = blur_options(38.884);
        assert_eq!(o.passes, 4);
        assert!((o.offset - 3.04).abs() < 0.02, "{o:?}");
        // Measured: passes 2 offset 2 gives 6.44.
        let o = blur_options(6.481);
        assert_eq!(o.passes, 2);
        assert!((o.offset - 1.97).abs() < 0.02, "{o:?}");
        // Never a negative offset, never too many passes.
        assert!(blur_options(0.).offset >= 0.);
        assert!(blur_options(10_000.).passes <= 8);
    }

    #[test]
    fn timings() {
        let ms = Duration::from_millis;
        let timing = |delay, duration, eased| Timing {
            delay: ms(delay),
            duration: ms(duration),
            eased,
        };
        assert_eq!(SCREEN, timing(250, 500, false));
        assert_eq!(LOCK, timing(0, 350, true));
        assert_eq!(UNLOCK, timing(0, 500, true));
    }
}
