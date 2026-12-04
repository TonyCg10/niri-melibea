use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Context as _;
use glam::{Mat3, Vec2};
use niri_config::BlockOutFrom;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::utils::{
    Relocate, RelocateRenderElement, RescaleRenderElement,
};
use smithay::backend::renderer::element::{Kind, RenderElement};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture, Uniform};
use smithay::backend::renderer::Texture;
use smithay::utils::{Logical, Point, Rectangle, Scale, Size, Transform};
use smithay::wayland::compositor::{Blocker, BlockerState};

use crate::animation::Animation;
use crate::layout::travel::{travel_blur_mix, travel_cross_fade, travel_frame, TRAVEL_BLUR};
use crate::niri_render_elements;
use crate::render_helpers::blur::{blur_with_margin, BlurredPicture};
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::shader_element::ShaderRenderElement;
use crate::render_helpers::shaders::{mat3_uniform, ProgramType, Shaders};
use crate::render_helpers::snapshot::RenderSnapshot;
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::render_helpers::{render_to_encompassing_texture, RenderCtx, RenderTarget};
use crate::utils::transaction::TransactionBlocker;

#[derive(Debug)]
pub struct ClosingWindow {
    /// Contents of the window.
    buffer: TextureBuffer<GlesTexture>,

    /// Contents that are not blocked out, but the background is blocked out.
    ///
    /// If `None` then the background doesn't have any blocked-out surfaces, and normal `buffer`
    /// can be used instead.
    buffer_with_blocked_out_bg: Option<TextureBuffer<GlesTexture>>,

    /// Blocked-out contents and their buffer offset, or `None` when hidden.
    blocked_out_buffer: Option<(TextureBuffer<GlesTexture>, Point<f64, Logical>)>,

    /// Where the window should be blocked out from.
    block_out_from: Option<BlockOutFrom>,

    /// Size of the window geometry.
    geo_size: Size<f64, Logical>,

    /// Position in the workspace.
    pos: Point<f64, Logical>,

    /// How much the texture should be offset.
    buffer_offset: Point<f64, Logical>,

    /// How much the texture with blocked-out bg should be offset.
    buffer_with_blocked_out_bg_offset: Point<f64, Logical>,

    /// Where the window should travel to, in the same space as `pos`.
    ///
    /// `None` keeps niri's ordinary in-place close visual. `Some` replaces it with a
    /// compositor-local trajectory toward a shell-owned bubble rectangle.
    travel_to: Option<Rectangle<f64, Logical>>,

    /// The scale the picture starts a travel at: 1, or what the drop zone's pull shrank the tile
    /// to. Its opacity needs no counterpart, since the snapshot was drawn with the pull's alpha.
    start_scale: f64,

    /// `buffer` blurred with a transparent margin, and how much it should be offset, for a
    /// travel to cross-fade into. `None` without a travel, a blur program, or when blurring
    /// failed; the travel then draws the sharp picture alone.
    blurred: Option<BlurredPicture>,

    /// The closing animation.
    anim_state: AnimationState,

    /// Random seed for the shader.
    random_seed: f32,
}

niri_render_elements! {
    ClosingWindowRenderElement => {
        Texture = RelocateRenderElement<RescaleRenderElement<PrimaryGpuTextureRenderElement>>,
        Shader = ShaderRenderElement,
    }
}

#[derive(Debug)]
enum AnimationState {
    Waiting {
        /// Blocker for a transaction before starting the animation.
        blocker: TransactionBlocker,
        anim: Animation,
    },
    Animating(Animation),
}

impl AnimationState {
    pub fn new(blocker: TransactionBlocker, anim: Animation) -> Self {
        if blocker.state() == BlockerState::Pending {
            Self::Waiting { blocker, anim }
        } else {
            // This actually doesn't normally happen because the window is removed only after the
            // closing animation is created. Though, it does happen with disable-transactions debug
            // flag.
            Self::Animating(anim)
        }
    }
}

impl ClosingWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn new<E: RenderElement<GlesRenderer>>(
        renderer: &mut GlesRenderer,
        snapshot: RenderSnapshot<E, E>,
        scale: Scale<f64>,
        geo_size: Size<f64, Logical>,
        pos: Point<f64, Logical>,
        travel_to: Option<Rectangle<f64, Logical>>,
        start_scale: f64,
        blocker: TransactionBlocker,
        anim: Animation,
    ) -> anyhow::Result<Self> {
        let _span = tracy_client::span!("ClosingWindow::new");

        let mut render_to_texture = |elements: Vec<E>| -> anyhow::Result<_> {
            let (texture, _sync_point, geo) = render_to_encompassing_texture(
                renderer,
                scale,
                Transform::Normal,
                Fourcc::Abgr8888,
                &elements,
            )
            .context("error rendering to texture")?;

            let buffer = TextureBuffer::from_texture(
                renderer,
                texture,
                scale,
                Transform::Normal,
                Vec::new(),
            );

            let offset = geo.loc.to_f64().to_logical(scale);

            Ok((buffer, offset))
        };

        let (buffer, buffer_offset) =
            render_to_texture(snapshot.contents).context("error rendering contents")?;
        let (buffer_with_blocked_out_bg, buffer_with_blocked_out_bg_offset) =
            if let Some(contents) = snapshot.contents_with_blocked_out_bg {
                let (buffer, offset) = render_to_texture(contents)
                    .context("error rendering contents with blocked-out bg")?;
                (Some(buffer), offset)
            } else {
                (None, Point::default())
            };
        // Both block-out targets include screencasts.
        let blocked_out_buffer = (!RenderTarget::Screencast.should_hide(snapshot.block_out_from))
            .then(|| render_to_texture(snapshot.blocked_out_contents))
            .transpose()
            .context("error rendering blocked-out contents")?;

        // Only the contents are blurred: the blocked-out pictures are drawn sharp, so a blurred
        // picture never stands in for one that must stay blocked out.
        let blurred = if travel_to.is_some() {
            blur_travel_picture(renderer, &buffer, buffer_offset, scale)
        } else {
            None
        };

        Ok(Self {
            buffer,
            blurred,
            buffer_with_blocked_out_bg,
            blocked_out_buffer,
            block_out_from: snapshot.block_out_from,
            geo_size,
            pos,
            travel_to,
            start_scale,
            buffer_offset,
            buffer_with_blocked_out_bg_offset,
            anim_state: AnimationState::new(blocker, anim),
            random_seed: fastrand::f32(),
        })
    }

    pub fn advance_animations(&mut self) {
        match &mut self.anim_state {
            AnimationState::Waiting { blocker, anim } => {
                if blocker.state() != BlockerState::Pending {
                    let anim = anim.restarted(0., 1., 0.);
                    self.anim_state = AnimationState::Animating(anim);
                }
            }
            AnimationState::Animating(_anim) => (),
        }
    }

    pub fn are_animations_ongoing(&self) -> bool {
        match &self.anim_state {
            AnimationState::Waiting { .. } => true,
            AnimationState::Animating(anim) => !anim.is_done(),
        }
    }

    /// Renders the closing window, pushing the topmost element first.
    pub fn render(
        &self,
        ctx: RenderCtx<GlesRenderer>,
        view_rect: Rectangle<f64, Logical>,
        scale: Scale<f64>,
        push: &mut dyn FnMut(ClosingWindowRenderElement),
    ) {
        // Only an anchored travel draws a second, blurred picture, over the sharp one.
        if let Some((sharp, blurred)) = self.render_travel(ctx.target, view_rect, scale) {
            if let Some(blurred) = blurred {
                push(blurred);
            }
            push(sharp);
            return;
        }

        if let Some(elem) = self.render_in_place(ctx, view_rect, scale) {
            push(elem);
        }
    }

    /// The picture to draw and how much it should be offset, for `target`, or `None` when the
    /// window is hidden from it.
    fn buffer_for(
        &self,
        target: RenderTarget,
    ) -> Option<(&TextureBuffer<GlesTexture>, Point<f64, Logical>)> {
        Some(if target.should_block_out(self.block_out_from) {
            let (buffer, offset) = self.blocked_out_buffer.as_ref()?;
            (buffer, *offset)
        } else if target != RenderTarget::Output && self.buffer_with_blocked_out_bg.is_some() {
            (
                self.buffer_with_blocked_out_bg.as_ref().unwrap(),
                self.buffer_with_blocked_out_bg_offset,
            )
        } else {
            (&self.buffer, self.buffer_offset)
        })
    }

    fn render_in_place(
        &self,
        ctx: RenderCtx<GlesRenderer>,
        view_rect: Rectangle<f64, Logical>,
        scale: Scale<f64>,
    ) -> Option<ClosingWindowRenderElement> {
        let (buffer, offset) = self.buffer_for(ctx.target)?;

        let anim = match &self.anim_state {
            AnimationState::Waiting { .. } => {
                let elem = TextureRenderElement::from_texture_buffer(
                    buffer.clone(),
                    Point::from((0., 0.)),
                    1.,
                    None,
                    None,
                    Kind::Unspecified,
                );

                let elem = PrimaryGpuTextureRenderElement(elem);
                let elem = RescaleRenderElement::from_element(elem, Point::from((0, 0)), 1.);

                let mut location = self.pos + offset;
                location.x -= view_rect.loc.x;
                let elem = RelocateRenderElement::from_element(
                    elem,
                    location.to_physical_precise_round(scale),
                    Relocate::Relative,
                );

                return Some(elem.into());
            }
            AnimationState::Animating(anim) => anim,
        };

        let progress = anim.value();
        let clamped_progress = anim.clamped_value().clamp(0., 1.);

        if Shaders::get(ctx.renderer)
            .program(ProgramType::Close)
            .is_some()
        {
            let area_loc = Vec2::new(view_rect.loc.x as f32, view_rect.loc.y as f32);
            let area_size = Vec2::new(view_rect.size.w as f32, view_rect.size.h as f32);

            // Round to physical pixels relative to the view position. This is similar to what
            // happens when rendering normal windows.
            let relative = self.pos - view_rect.loc;
            let pos = view_rect.loc + relative.to_physical_precise_round(scale).to_logical(scale);

            let geo_loc = Vec2::new(pos.x as f32, pos.y as f32);
            let geo_size = Vec2::new(self.geo_size.w as f32, self.geo_size.h as f32);

            let input_to_geo = Mat3::from_scale(area_size / geo_size)
                * Mat3::from_translation((area_loc - geo_loc) / area_size);

            let tex_scale = self.buffer.texture_scale();
            let tex_scale = Vec2::new(tex_scale.x as f32, tex_scale.y as f32);
            let tex_loc = Vec2::new(offset.x as f32, offset.y as f32);
            let tex_size = self.buffer.texture().size();
            let tex_size = Vec2::new(tex_size.w as f32, tex_size.h as f32) / tex_scale;

            let geo_to_tex =
                Mat3::from_translation(-tex_loc / tex_size) * Mat3::from_scale(geo_size / tex_size);

            let elem = ShaderRenderElement::new(
                ProgramType::Close,
                view_rect.size,
                None,
                scale.x as f32,
                1.,
                Rc::new([
                    mat3_uniform("niri_input_to_geo", input_to_geo),
                    Uniform::new("niri_geo_size", geo_size.to_array()),
                    mat3_uniform("niri_geo_to_tex", geo_to_tex),
                    Uniform::new("niri_progress", progress as f32),
                    Uniform::new("niri_clamped_progress", clamped_progress as f32),
                    Uniform::new("niri_random_seed", self.random_seed),
                ]),
                HashMap::from([(String::from("niri_tex"), buffer.texture().clone())]),
                Kind::Unspecified,
            )
            .with_location(Point::from((0., 0.)));
            return Some(elem.into());
        }

        let elem = TextureRenderElement::from_texture_buffer(
            buffer.clone(),
            Point::from((0., 0.)),
            1. - clamped_progress as f32,
            None,
            None,
            Kind::Unspecified,
        );

        let elem = PrimaryGpuTextureRenderElement(elem);

        let center = self.geo_size.to_point().downscale(2.);
        let elem = RescaleRenderElement::from_element(
            elem,
            (center - offset).to_physical_precise_round(scale),
            ((1. - clamped_progress) / 5. + 0.8).max(0.),
        );

        let mut location = self.pos + offset;
        location.x -= view_rect.loc.x;
        let elem = RelocateRenderElement::from_element(
            elem,
            location.to_physical_precise_round(scale),
            Relocate::Relative,
        );

        Some(elem.into())
    }

    /// Renders one frame of an anchored trajectory, or `None` without one or while waiting for
    /// its transaction: the sharp picture, and the blurred one to draw over it.
    ///
    /// The bubble rectangle is view-local, while `self.pos` is content-space, so the window
    /// endpoint is converted the same way the ordinary close path converts it. That keeps the
    /// bubble end of the trajectory pinned to the screen even if the view scrolls mid-animation.
    ///
    /// An anchored close deliberately skips the close shader: that shader is a dissolve authored
    /// for a window staying where it is, and it would fight a trajectory rather than compose with
    /// one.
    fn render_travel(
        &self,
        render_target: RenderTarget,
        view_rect: Rectangle<f64, Logical>,
        scale: Scale<f64>,
    ) -> Option<(
        ClosingWindowRenderElement,
        Option<ClosingWindowRenderElement>,
    )> {
        let target = self.travel_to?;
        let AnimationState::Animating(anim) = &self.anim_state else {
            return None;
        };
        let progress = anim.clamped_value().clamp(0., 1.);

        let center = self.geo_size.to_point().downscale(2.);

        let mut start = self.pos;
        start.x -= view_rect.loc.x;
        let start_center = start + center;
        let end_center = target.loc + target.size.to_point().downscale(2.);

        // A single factor keeps the aspect ratio intact; the smaller ratio guarantees the window
        // fits inside the bubble rather than overflowing it at the end of the travel.
        let shrink = f64::min(
            target.size.w / self.geo_size.w,
            target.size.h / self.geo_size.h,
        );
        let (current_center, factor) =
            travel_frame(start_center, end_center, self.start_scale, shrink, progress);

        // Rescaling happens about the geometry centre, so placing a picture is a matter of
        // putting that centre on the interpolated point.
        let place = |buffer: &TextureBuffer<GlesTexture>, offset: Point<f64, Logical>, alpha| {
            let elem = TextureRenderElement::from_texture_buffer(
                buffer.clone(),
                Point::from((0., 0.)),
                alpha as f32,
                None,
                None,
                Kind::Unspecified,
            );

            let elem = PrimaryGpuTextureRenderElement(elem);
            let elem = RescaleRenderElement::from_element(
                elem,
                (center - offset).to_physical_precise_round(scale),
                factor,
            );

            let location = current_center - center + offset;
            let elem = RelocateRenderElement::from_element(
                elem,
                location.to_physical_precise_round(scale),
                Relocate::Relative,
            );
            ClosingWindowRenderElement::from(elem)
        };

        let alpha = 1. - progress;
        let (buffer, offset) = self.buffer_for(render_target)?;
        // The blurred picture is made from `self.buffer` only, so it stands in for nothing else.
        let blurred = self
            .blurred
            .as_ref()
            .filter(|_| std::ptr::eq(buffer, &self.buffer));
        let Some((blurred, blurred_offset)) = blurred else {
            return Some((place(buffer, offset, alpha), None));
        };

        let (sharp_alpha, blurred_alpha) = travel_cross_fade(alpha, travel_blur_mix(progress));
        Some((
            place(buffer, offset, sharp_alpha),
            Some(place(blurred, *blurred_offset, blurred_alpha)),
        ))
    }
}

/// Blurs `buffer`, drawn at `offset`, for a travel to cross-fade into, returning the blurred
/// picture and its offset. `None`, after a warning, when blurring fails, and silently when there
/// is no blur program, whose absence niri already reported.
fn blur_travel_picture(
    renderer: &mut GlesRenderer,
    buffer: &TextureBuffer<GlesTexture>,
    offset: Point<f64, Logical>,
    scale: Scale<f64>,
) -> Option<BlurredPicture> {
    let elem = TextureRenderElement::from_texture_buffer(
        buffer.clone(),
        Point::from((0., 0.)),
        1.,
        None,
        None,
        Kind::Unspecified,
    );
    let elem = PrimaryGpuTextureRenderElement(elem);
    match blur_with_margin(renderer, &elem, scale, TRAVEL_BLUR) {
        Ok(blurred) => blurred.map(|(blurred, loc)| (blurred, offset + loc)),
        Err(err) => {
            warn!("error blurring a travelling window, drawing it sharp: {err:?}");
            None
        }
    }
}
