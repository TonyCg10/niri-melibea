//! Specular edge: a "thick glass" light along the outline of a layer's blur region.
//!
//! The region is rasterised into a small coverage mask, one texel per logical pixel. A fragment
//! shader smooths the mask, finds the outline from its gradient and lights it by the direction
//! it faces. The mask is rebuilt only when the region changes.

use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform,
};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform};
use smithay::wayland::compositor::with_states;
use wayland_server::protocol::wl_surface::WlSurface;

use super::shadow_cutout::blur_region_in_surface;
use super::texture::{TextureBuffer, TextureRenderElement};
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};
use crate::render_helpers::renderer::AsGlesFrame as _;
use crate::render_helpers::shaders::Shaders;

/// Padding around the region's bounding box, in logical pixels. Covers the shader's kernel.
const PAD: i32 = 6;
/// Largest mask we are willing to build, in texels.
const MAX_TEXELS: i64 = 16_000_000;

/// Coverage mask of a blur region, one RGBA8 texel per logical pixel.
pub struct Mask {
    pub origin: Point<i32, Logical>,
    pub size: Size<i32, Logical>,
    pub data: Vec<u8>,
}

/// RGBA8, 255 inside the rects, 6 px padding; `None` for no rects or more than 16 M texels.
pub fn build_mask(rects: &[Rectangle<i32, Logical>]) -> Option<Mask> {
    let rects = || rects.iter().filter(|r| r.size.w > 0 && r.size.h > 0);
    let pad = i64::from(PAD);
    let x0 = rects().map(|r| i64::from(r.loc.x)).min()? - pad;
    let y0 = rects().map(|r| i64::from(r.loc.y)).min()? - pad;
    let x1 = rects()
        .map(|r| i64::from(r.loc.x) + i64::from(r.size.w))
        .max()?
        + pad;
    let y1 = rects()
        .map(|r| i64::from(r.loc.y) + i64::from(r.size.h))
        .max()?
        + pad;
    let (w, h) = (x1 - x0, y1 - y0);
    // Each side is checked first: the product of two unclamped sides can overflow.
    if w > MAX_TEXELS || h > MAX_TEXELS || w * h > MAX_TEXELS {
        return None;
    }

    let (wu, hu) = (w as usize, h as usize);
    let mut data = vec![0u8; wu * hu * 4];
    for r in rects() {
        let rx = (i64::from(r.loc.x) - x0) as usize;
        let ry = (i64::from(r.loc.y) - y0) as usize;
        for y in ry..ry + r.size.h as usize {
            let row = (y * wu + rx) * 4;
            data[row..row + r.size.w as usize * 4].fill(255);
        }
    }

    Some(Mask {
        origin: Point::from((x0 as i32, y0 as i32)),
        size: Size::from((w as i32, h as i32)),
        data,
    })
}

/// Hash of the rectangles, to tell whether the mask must be rebuilt.
pub fn region_key(rects: &[Rectangle<i32, Logical>]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    rects.len().hash(&mut hasher);
    for r in rects {
        (r.loc.x, r.loc.y, r.size.w, r.size.h).hash(&mut hasher);
    }
    hasher.finish()
}

/// Texture element that draws a mask through the specular program.
///
/// The element samples the mask with the renderer's default LINEAR filter (smithay's
/// `GlesRenderer` sets it per draw and niri never changes it), which the shader's kernel needs.
#[derive(Debug, Clone)]
pub struct SpecularRenderElement {
    inner: TextureRenderElement<GlesTexture>,
    program: GlesTexProgram,
    light: (f32, f32),
    texel: (f32, f32),
    out_scale: f32,
}

impl Element for SpecularRenderElement {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for SpecularRenderElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let uniforms = vec![
            Uniform::new("light", self.light),
            Uniform::new("texel", self.texel),
            Uniform::new("out_scale", self.out_scale),
        ];
        frame.override_default_tex_program(self.program.clone(), uniforms);
        let res = RenderElement::<GlesRenderer>::draw(
            &self.inner,
            frame,
            src,
            dst,
            damage,
            opaque_regions,
            cache,
        );
        frame.clear_tex_program_override();
        res
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

impl<'render> RenderElement<TtyRenderer<'render>> for SpecularRenderElement {
    fn draw(
        &self,
        frame: &mut TtyFrame<'render, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), TtyRendererError<'render>> {
        let gles_frame = frame.as_gles_frame();
        RenderElement::<GlesRenderer>::draw(
            &self,
            gles_frame,
            src,
            dst,
            damage,
            opaque_regions,
            cache,
        )?;
        Ok(())
    }

    fn underlying_storage(
        &self,
        _renderer: &mut TtyRenderer<'render>,
    ) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

/// The mask texture of a surface's blur region, kept in its data map.
struct CachedMask {
    key: u64,
    /// Light is part of the cache: a new buffer id is what damages the element.
    light: (f32, f32),
    /// `None` when the mask could not be built.
    buffer: Option<(TextureBuffer<GlesTexture>, Point<i32, Logical>)>,
}

#[derive(Default)]
struct SurfaceSpecular(Mutex<Option<CachedMask>>);

/// Pushes the specular element for a surface's blur region, if it has one.
///
/// `loc` is the surface's location, already rounded to physical pixels; `scale` is the output
/// scale.
pub fn render_for_surface(
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    loc: Point<f64, Logical>,
    scale: f64,
    light: (f32, f32),
    alpha: f32,
    push: &mut dyn FnMut(SpecularRenderElement),
) {
    let Some(program) = Shaders::get(renderer).specular.clone() else {
        return;
    };

    with_states(surface, |states| {
        let Some(rects) = blur_region_in_surface(states) else {
            return;
        };
        if rects.is_empty() {
            return;
        }

        let key = region_key(&rects);
        let cache = states.data_map.get_or_insert(SurfaceSpecular::default);
        let mut cache = cache.0.lock().unwrap();
        if !cache
            .as_ref()
            .is_some_and(|c| c.key == key && c.light == light)
        {
            let buffer = build_mask(&rects).and_then(|mask| {
                let buffer = TextureBuffer::from_memory(
                    renderer,
                    &mask.data,
                    Fourcc::Abgr8888,
                    (mask.size.w, mask.size.h),
                    false,
                    1.,
                    Transform::Normal,
                    Vec::new(),
                )
                .map_err(|err| warn!("error uploading specular mask: {err:?}"))
                .ok()?;
                Some((buffer, mask.origin))
            });
            *cache = Some(CachedMask { key, light, buffer });
        }

        let Some((buffer, origin)) = cache.as_ref().and_then(|c| c.buffer.as_ref()) else {
            return;
        };

        let size = buffer.logical_size();
        let texel = (1. / size.w as f32, 1. / size.h as f32);
        let location = loc + origin.to_f64();
        let inner = TextureRenderElement::from_texture_buffer(
            buffer.clone(),
            location,
            alpha,
            None,
            None,
            Kind::Unspecified,
        );
        push(SpecularRenderElement {
            inner,
            program,
            light,
            texel,
            out_scale: scale as f32,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }

    fn texel(mask: &Mask, x: i32, y: i32) -> u8 {
        let (lx, ly) = (x - mask.origin.x, y - mask.origin.y);
        assert!(lx >= 0 && ly >= 0 && lx < mask.size.w && ly < mask.size.h);
        let i = (ly * mask.size.w + lx) as usize * 4;
        assert!(mask.data[i..i + 4].iter().all(|&b| b == mask.data[i]));
        mask.data[i]
    }

    #[test]
    fn mask_covers_rects_with_padding() {
        let mask = build_mask(&[rect(10, 8, 100, 2), rect(12, 10, 96, 2)]).unwrap();
        assert_eq!(mask.origin, Point::from((4, 2)));
        assert_eq!(mask.size, Size::from((112, 16)));
        assert_eq!(mask.data.len(), 112 * 16 * 4);
        assert_eq!(texel(&mask, 10, 8), 255);
        assert_eq!(texel(&mask, 12, 11), 255);
        assert_eq!(texel(&mask, 109, 8), 255);
        assert_eq!(texel(&mask, 9, 8), 0);
        assert_eq!(texel(&mask, 10, 12), 0);
        assert_eq!(texel(&mask, 110, 8), 0);
    }

    #[test]
    fn mask_is_none_for_empty_region() {
        assert!(build_mask(&[]).is_none());
        assert!(build_mask(&[rect(0, 0, 0, 10)]).is_none());
        assert!(build_mask(&[rect(0, 0, 10_000, 10_000)]).is_none());
        // Sides whose product overflows an i64.
        assert!(build_mask(&[
            rect(i32::MIN, i32::MIN, 1, 1),
            rect(i32::MAX - 8, i32::MAX - 18, 1, 1)
        ])
        .is_none());
    }

    #[test]
    fn region_key_changes_with_any_rect() {
        let a = [rect(0, 0, 10, 10), rect(20, 0, 10, 10)];
        assert_eq!(region_key(&a), region_key(&a.clone()));
        assert_ne!(region_key(&a), region_key(&a[..1]));
        assert_ne!(
            region_key(&a),
            region_key(&[rect(0, 0, 10, 10), rect(20, 0, 10, 11)])
        );
        assert_ne!(
            region_key(&a),
            region_key(&[rect(0, 0, 10, 10), rect(21, 0, 10, 10)])
        );
        assert_ne!(
            region_key(&a),
            region_key(&[rect(20, 0, 10, 10), rect(0, 0, 10, 10)])
        );
    }
}
