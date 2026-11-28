use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Context as _;
use glam::{Mat3, Vec2};
use smithay::backend::renderer::element::utils::{
    Relocate, RelocateRenderElement, RescaleRenderElement,
};
use smithay::backend::renderer::element::{Element as _, Kind, RenderElement};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture, Uniform};
use smithay::backend::renderer::{ContextId, Renderer as _, Texture};
use smithay::utils::{Logical, Point, Rectangle, Scale, Size};

use super::travel::{travel_blur_mix, travel_cross_fade, travel_point, TRAVEL_BLUR};
use crate::animation::Animation;
use crate::niri_render_elements;
use crate::render_helpers::blur::blur_with_margin;
use crate::render_helpers::offscreen::{OffscreenBuffer, OffscreenData, OffscreenRenderElement};
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::shader_element::ShaderRenderElement;
use crate::render_helpers::shaders::{mat3_uniform, ProgramType, Shaders};
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::render_helpers::RenderTarget;

#[derive(Debug)]
pub struct OpenAnimation {
    anim: Animation,

    /// Where the window should travel from, in the same space as the render `location`.
    ///
    /// `None` keeps niri's ordinary in-place open visual. `Some` starts the window at a
    /// shell-owned bubble rectangle and grows it into its real tile geometry.
    travel_from: Option<Rectangle<f64, Logical>>,
    random_seed: f32,
    buffer: OffscreenBuffer,

    /// The first travelling frame blurred, per render target, so a picture rendered for one
    /// target never stands in for another, where the window may be blocked out.
    blurred: RefCell<[TravelBlur; 3]>,
}

/// The blurred first frame of a travelling window for one render target.
#[derive(Debug, Default)]
enum TravelBlur {
    #[default]
    NotTried,
    /// No blur program, blurring failed, or the renderer changed; the window is drawn sharp.
    Unavailable,
    Kept {
        buffer: TextureBuffer<GlesTexture>,
        renderer_context_id: ContextId<GlesTexture>,
        /// Where the blurred picture's top-left corner lies relative to the frame's.
        loc: Point<f64, Logical>,
        /// Size of the frame that was blurred.
        frame_size: Size<f64, Logical>,
    },
}

niri_render_elements! {
    OpeningWindowRenderElement => {
        Offscreen = RelocateRenderElement<RescaleRenderElement<OffscreenRenderElement>>,
        Blurred = RelocateRenderElement<RescaleRenderElement<PrimaryGpuTextureRenderElement>>,
        Shader = ShaderRenderElement,
    }
}

impl OpenAnimation {
    pub fn new(anim: Animation) -> Self {
        Self::with_travel(anim, None)
    }

    /// Creates an open animation that grows out of `travel_from`.
    pub fn with_travel(anim: Animation, travel_from: Option<Rectangle<f64, Logical>>) -> Self {
        Self {
            anim,
            travel_from,
            random_seed: fastrand::f32(),
            buffer: OffscreenBuffer::default(),
            blurred: RefCell::default(),
        }
    }

    pub fn is_done(&self) -> bool {
        self.anim.is_done()
    }

    /// Whether the window grows out of a bubble elsewhere rather than appearing in place.
    pub fn travels(&self) -> bool {
        self.travel_from.is_some()
    }

    /// Renders the opening window: its element, and for an anchored restore the blurred picture
    /// to draw over it.
    // We can't depend on view_rect here, because the result of window opening can be snapshot and
    // then rendered elsewhere.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub fn render(
        &self,
        renderer: &mut GlesRenderer,
        target: RenderTarget,
        elements: &[impl RenderElement<GlesRenderer>],
        geo_size: Size<f64, Logical>,
        location: Point<f64, Logical>,
        scale: Scale<f64>,
        alpha: f32,
        // The scale rule's factor, which only the travelling path applies itself. See
        // `travel_transform()`.
        render_scale: f64,
        // Whether the travelling path may draw its blurred picture. Snapshots pass `false`: the
        // cache below is per target, and a snapshot variant must not read or fill it.
        travel_blur: bool,
    ) -> anyhow::Result<(
        OpeningWindowRenderElement,
        Option<OpeningWindowRenderElement>,
        OffscreenData,
    )> {
        let progress = self.anim.value();
        let clamped_progress = self.anim.clamped_value().clamp(0., 1.);

        let (elem, _sync_point, mut data) = self
            .buffer
            .render(renderer, scale, elements)
            .context("error rendering to offscreen buffer")?;

        // An anchored restore grows out of the shell's bubble rectangle. Like the anchored close,
        // it skips the open shader, whose effect assumes a window appearing in place.
        if let Some(origin) = self.travel_from {
            let travel_alpha = clamped_progress * f64::from(alpha);
            // The window sharpens as it leaves the anchor.
            let mix = travel_blur_mix(1. - clamped_progress);
            let blurred = travel_blur
                .then(|| self.blurred(renderer, target, &elem, scale))
                .flatten();
            let (sharp_alpha, blurred_alpha) = match blurred {
                Some(_) => travel_cross_fade(travel_alpha, mix),
                None => (travel_alpha, 0.),
            };

            let center = geo_size.to_point().downscale(2.);
            let (current_center, factor) =
                travel_transform(origin, geo_size, location, clamped_progress, render_scale);
            let rescale_origin = center.to_physical_precise_round(scale);
            let location = (current_center - center).to_physical_precise_round(scale);

            let blurred = blurred.map(|(buffer, rect)| {
                let elem = TextureRenderElement::from_texture_buffer(
                    buffer,
                    rect.loc,
                    blurred_alpha as f32,
                    None,
                    Some(rect.size),
                    Kind::Unspecified,
                );
                let elem = PrimaryGpuTextureRenderElement(elem);
                let elem = RescaleRenderElement::from_element(elem, rescale_origin, factor);
                let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                OpeningWindowRenderElement::from(elem)
            });

            let elem = elem.with_alpha(sharp_alpha as f32);
            let elem = RescaleRenderElement::from_element(elem, rescale_origin, factor);
            let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);

            return Ok((elem.into(), blurred, data));
        }

        if Shaders::get(renderer).program(ProgramType::Open).is_some() {
            // OffscreenBuffer renders with Transform::Normal and the scale that we passed, so we
            // can assume that below.
            let offset = elem.offset();
            let texture = elem.texture();
            let texture_size = elem.logical_size();

            let mut area = Rectangle::new(location + offset, texture_size);

            // Expand the area a bit to allow for more varied effects.
            let mut target_size = area.size.upscale(1.5);
            target_size.w = f64::max(area.size.w + 1000., target_size.w);
            target_size.h = f64::max(area.size.h + 1000., target_size.h);
            let diff = (target_size.to_point() - area.size.to_point()).downscale(2.);
            let diff = diff.to_physical_precise_round(scale).to_logical(scale);
            area.loc -= diff;
            area.size += diff.upscale(2.).to_size();

            let area_loc = Vec2::new(area.loc.x as f32, area.loc.y as f32);
            let area_size = Vec2::new(area.size.w as f32, area.size.h as f32);

            let geo_loc = Vec2::new(location.x as f32, location.y as f32);
            let geo_size = Vec2::new(geo_size.w as f32, geo_size.h as f32);

            let input_to_geo = Mat3::from_scale(area_size / geo_size)
                * Mat3::from_translation((area_loc - geo_loc) / area_size);

            let tex_scale = Vec2::new(scale.x as f32, scale.y as f32);
            let tex_loc = Vec2::new(offset.x as f32, offset.y as f32);
            let tex_size = Vec2::new(texture.width() as f32, texture.height() as f32) / tex_scale;

            let geo_to_tex =
                Mat3::from_translation(-tex_loc / tex_size) * Mat3::from_scale(geo_size / tex_size);

            let elem = ShaderRenderElement::new(
                ProgramType::Open,
                area.size,
                None,
                scale.x as f32,
                alpha,
                Rc::new([
                    mat3_uniform("niri_input_to_geo", input_to_geo),
                    Uniform::new("niri_geo_size", geo_size.to_array()),
                    mat3_uniform("niri_geo_to_tex", geo_to_tex),
                    Uniform::new("niri_progress", progress as f32),
                    Uniform::new("niri_clamped_progress", clamped_progress as f32),
                    Uniform::new("niri_random_seed", self.random_seed),
                ]),
                HashMap::from([(String::from("niri_tex"), texture.clone())]),
                Kind::Unspecified,
            )
            .with_location(area.loc);

            // We're drawing the shader, not the offscreen itself.
            data.id = elem.id().clone();

            return Ok((elem.into(), None, data));
        }

        let elem = elem.with_alpha(clamped_progress as f32 * alpha);

        let center = geo_size.to_point().downscale(2.);
        let elem = RescaleRenderElement::from_element(
            elem,
            center.to_physical_precise_round(scale),
            (progress / 2. + 0.5).max(0.),
        );

        let elem = RelocateRenderElement::from_element(
            elem,
            location.to_physical_precise_round(scale),
            Relocate::Relative,
        );

        Ok((elem.into(), None, data))
    }

    /// The blurred picture for `target` and where to draw it, relative to the same origin as
    /// `frame`, blurring `frame` if this is the first travelling frame for `target`.
    ///
    /// The first frame is blurred once and kept: blurring every frame would cost a blur per frame
    /// for a picture that mostly changes in place. If the window resizes mid-travel, the kept
    /// picture is stretched over the new frame, which keeps the cross-fade continuous; it is only
    /// ever shown fading out.
    fn blurred(
        &self,
        renderer: &mut GlesRenderer,
        target: RenderTarget,
        frame: &OffscreenRenderElement,
        scale: Scale<f64>,
    ) -> Option<(TextureBuffer<GlesTexture>, Rectangle<f64, Logical>)> {
        let mut blurred = self.blurred.borrow_mut();
        let slot = &mut blurred[target as usize];

        if matches!(slot, TravelBlur::NotTried) {
            *slot = blur_frame(renderer, frame, scale);
        }

        let TravelBlur::Kept {
            buffer,
            renderer_context_id,
            loc,
            frame_size,
        } = slot
        else {
            return None;
        };
        if *renderer_context_id != renderer.context_id() {
            *slot = TravelBlur::Unavailable;
            return None;
        }

        let frame_rect = Rectangle::new(frame.offset(), frame.logical_size());
        let rect = blurred_rect(frame_rect, *frame_size, *loc, buffer.logical_size());
        Some((buffer.clone(), rect))
    }
}

/// Blurs `frame` for a travel to cross-fade out of. `Unavailable`, after a warning, when blurring
/// fails, and silently when there is no blur program, whose absence niri already reported.
fn blur_frame(
    renderer: &mut GlesRenderer,
    frame: &OffscreenRenderElement,
    scale: Scale<f64>,
) -> TravelBlur {
    let elem = frame.clone().with_offset(Point::new(0., 0.)).with_alpha(1.);
    match blur_with_margin(renderer, &elem, scale, TRAVEL_BLUR) {
        Ok(Some((buffer, loc))) => TravelBlur::Kept {
            buffer,
            renderer_context_id: renderer.context_id(),
            loc,
            frame_size: frame.logical_size(),
        },
        Ok(None) => TravelBlur::Unavailable,
        Err(err) => {
            warn!("error blurring a travelling window, drawing it sharp: {err:?}");
            TravelBlur::Unavailable
        }
    }
}

/// Where to draw a blurred picture of `size`, whose top-left lies at `loc` relative to the
/// `frame_size` frame it was blurred from, over the current `frame`: stretched by however much
/// the frame has grown or shrunk since.
fn blurred_rect(
    frame: Rectangle<f64, Logical>,
    frame_size: Size<f64, Logical>,
    loc: Point<f64, Logical>,
    size: Size<f64, Logical>,
) -> Rectangle<f64, Logical> {
    let sx = frame.size.w / frame_size.w;
    let sy = frame.size.h / frame_size.h;
    Rectangle::new(
        frame.loc + Point::new(loc.x * sx, loc.y * sy),
        Size::new(size.w * sx, size.h * sy),
    )
}

/// Where an anchored restore draws the tile at `progress`: the centre it is drawn about and the
/// factor it is drawn at.
///
/// The factor runs from fitting the bubble to `render_scale` rather than to 1, so the window lands
/// on exactly the size the scale rule draws it at once the animation is over. Shrinking the
/// travelling window about its slot's centre from outside instead would pull the whole path
/// towards the slot.
fn travel_transform(
    from: Rectangle<f64, Logical>,
    geo_size: Size<f64, Logical>,
    location: Point<f64, Logical>,
    progress: f64,
    render_scale: f64,
) -> (Point<f64, Logical>, f64) {
    let end_center = location + geo_size.to_point().downscale(2.);
    let start_center = from.loc + from.size.to_point().downscale(2.);
    // The minimize's curve between the slot and the anchor, walked backwards.
    let current_center = travel_point(end_center, start_center, 1. - progress);

    let grow = f64::min(from.size.w / geo_size.w, from.size.h / geo_size.h);
    let factor = (grow + (render_scale - grow) * progress).max(0.);

    (current_center, factor)
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    /// The centre and size a tile of `geo_size` covers when drawn at `factor` about `center`.
    fn drawn(
        geo_size: Size<f64, Logical>,
        (center, factor): (Point<f64, Logical>, f64),
    ) -> (Point<f64, Logical>, Size<f64, Logical>) {
        (center, geo_size.upscale(factor))
    }

    fn assert_close(
        (center, size): (Point<f64, Logical>, Size<f64, Logical>),
        expected: (Point<f64, Logical>, Size<f64, Logical>),
        render_scale: f64,
    ) {
        let msg =
            format!("render_scale: {render_scale}, got {center:?} {size:?}, want {expected:?}");
        assert_abs_diff_eq!(center.x, expected.0.x, epsilon = 1e-9);
        assert_abs_diff_eq!(center.y, expected.0.y, epsilon = 1e-9);
        assert!((size.w - expected.1.w).abs() < 1e-9, "{msg}");
        assert!((size.h - expected.1.h).abs() < 1e-9, "{msg}");
    }

    #[test]
    fn the_blurred_picture_frames_the_window_with_its_margin() {
        let frame = Rectangle::new(Point::new(-10., -20.), Size::from((800., 400.)));
        let margin = Point::new(-95., -95.);
        let padded = Size::from((990., 590.));

        let rect = blurred_rect(frame, frame.size, margin, padded);
        assert_eq!(rect, Rectangle::new(Point::new(-105., -115.), padded));

        // A frame that grew to twice the width stretches the picture, margin included.
        let wider = Rectangle::new(frame.loc, Size::from((1600., 400.)));
        let rect = blurred_rect(wider, frame.size, margin, padded);
        assert_eq!(
            rect,
            Rectangle::new(Point::new(-200., -115.), Size::from((1980., 590.)))
        );
    }

    #[test]
    fn travel_runs_from_the_bubble_to_the_shrunk_slot() {
        let bubble = Rectangle::new(Point::new(1000., 900.), Size::from((40., 40.)));
        let bubble_center = Point::new(1020., 920.);
        let geo_size = Size::from((800., 400.));
        let location = Point::new(100., 50.);
        let slot_center = Point::new(500., 250.);

        for render_scale in [1., 0.9, 0.5] {
            let at = |progress| {
                drawn(
                    geo_size,
                    travel_transform(bubble, geo_size, location, progress, render_scale),
                )
            };

            // It starts over the bubble, fitted inside it.
            let bubble_fit = Size::from((40., 20.));
            assert_close(at(0.), (bubble_center, bubble_fit), render_scale);

            // And ends where the tile is drawn once the animation is over: its slot, shrunk by
            // the scale rule about the slot's centre.
            let shrunk = geo_size.upscale(render_scale);
            assert_close(at(1.), (slot_center, shrunk), render_scale);
        }
    }

    #[test]
    fn restore_passes_through_the_point_minimize_does() {
        let bubble = Rectangle::new(Point::new(1000., 900.), Size::from((40., 40.)));
        let geo_size = Size::from((800., 400.));
        let location = Point::new(100., 50.);
        let slot_center = Point::new(500., 250.);
        let bubble_center = Point::new(1020., 920.);

        let (c0, _) = travel_transform(bubble, geo_size, location, 0., 1.);
        assert_abs_diff_eq!(c0.x, bubble_center.x, epsilon = 1e-9);
        assert_abs_diff_eq!(c0.y, bubble_center.y, epsilon = 1e-9);

        let (c1, _) = travel_transform(bubble, geo_size, location, 1., 1.);
        assert_abs_diff_eq!(c1.x, slot_center.x, epsilon = 1e-9);
        assert_abs_diff_eq!(c1.y, slot_center.y, epsilon = 1e-9);

        // Half-way is the same physical point the minimize passes through, not its mirror.
        let (half, _) = travel_transform(bubble, geo_size, location, 0.5, 1.);
        let want = travel_point(slot_center, bubble_center, 0.5);
        assert_abs_diff_eq!(half.x, want.x, epsilon = 1e-9);
        assert_abs_diff_eq!(half.y, want.y, epsilon = 1e-9);
        let mirror = travel_point(bubble_center, slot_center, 0.5);
        assert!((half.x - mirror.x).hypot(half.y - mirror.y) > 100.);
    }
}
