//! Output rectangles where window shadows are not drawn, so a layer's glass does not blur them.

use std::cell::RefCell;
use std::sync::Arc;

use smithay::utils::{Logical, Physical, Point, Rectangle};
use smithay::wayland::compositor::SurfaceData;

use crate::handlers::background_effect::get_cached_blur_region;
use crate::utils::surface_geo;

/// Output-physical rectangles where tile shadows are not drawn.
pub type ShadowCutout = Arc<Vec<Rectangle<i32, Physical>>>;

thread_local! {
    static CURRENT: RefCell<Option<ShadowCutout>> = const { RefCell::new(None) };
}

/// Puts the previous cutout back when dropped.
#[must_use = "the previous cutout is restored when the guard is dropped"]
pub struct CutoutGuard(Option<ShadowCutout>);

impl Drop for CutoutGuard {
    fn drop(&mut self) {
        CURRENT.with(|c| *c.borrow_mut() = self.0.take());
    }
}

/// Sets the cutout that `Tile` attaches to its shadow, until the guard is dropped.
pub fn set_current(cutout: Option<ShadowCutout>) -> CutoutGuard {
    CutoutGuard(CURRENT.with(|c| c.replace(cutout)))
}

/// The cutout set by [`set_current`], if any.
pub fn current() -> Option<ShadowCutout> {
    CURRENT.with(|c| c.borrow().clone())
}

/// `rects` clipped to `bounds`, dropping the ones left empty.
pub fn clip_rects(
    rects: &[Rectangle<i32, Logical>],
    bounds: Rectangle<i32, Logical>,
) -> Vec<Rectangle<i32, Logical>> {
    rects
        .iter()
        .filter_map(|r| r.intersection(bounds))
        .filter(|r| !r.is_empty())
        .collect()
}

/// A surface's blur region clipped to the surface: a client cannot ask for glass, or for a
/// shadow hole, outside what it draws. `None` without a region or without a buffer.
pub fn blur_region_in_surface(states: &SurfaceData) -> Option<Vec<Rectangle<i32, Logical>>> {
    let rects = get_cached_blur_region(states)?;
    let size = surface_geo(states)?.size;
    Some(clip_rects(&rects, Rectangle::from_size(size)))
}

/// Appends logical `rects` at `offset`, converted to output-physical, rounding extremities.
pub fn push_rects(
    out: &mut Vec<Rectangle<i32, Physical>>,
    rects: &[Rectangle<i32, Logical>],
    offset: Point<f64, Logical>,
    scale: f64,
) {
    for r in rects {
        let a = (r.loc.to_f64() + offset).to_physical_precise_round(scale);
        let b =
            (r.loc.to_f64() + r.size.to_f64().to_point() + offset).to_physical_precise_round(scale);
        out.push(Rectangle::from_extremities(a, b));
    }
}

/// `damage` (relative to `dst.loc`) minus the cutout (in output coordinates).
pub fn cut_damage(
    damage: &[Rectangle<i32, Physical>],
    dst: Rectangle<i32, Physical>,
    cutout: &[Rectangle<i32, Physical>],
) -> Vec<Rectangle<i32, Physical>> {
    let bounds = Rectangle::from_size(dst.size);
    let others = cutout.iter().filter_map(|r| {
        let mut r = *r;
        r.loc -= dst.loc;
        r.intersection(bounds)
    });
    Rectangle::subtract_rects_many_in_place(damage.to_vec(), others)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(rects: &[Rectangle<i32, Physical>]) -> i32 {
        rects.iter().map(|r| r.size.w * r.size.h).sum()
    }

    #[test]
    fn cutout_rects_stay_adjacent_at_fractional_scale() {
        // 1 px bands at 1.5: every other edge falls on a half pixel, and rounding a band's
        // position and size apart would open gaps.
        let bands: Vec<Rectangle<i32, Logical>> = (0..20)
            .map(|i| Rectangle::new((0, i).into(), (10, 1).into()))
            .collect();
        let mut out = Vec::new();
        push_rects(&mut out, &bands, Point::from((0.0, 8.0)), 1.5);
        assert_eq!(out.len(), 20);
        for pair in out.windows(2) {
            assert_eq!(pair[0].loc.y + pair[0].size.h, pair[1].loc.y);
        }
    }

    #[test]
    fn cut_damage_removes_the_cutout() {
        let damage = [Rectangle::<i32, Physical>::new(
            (0, 0).into(),
            (100, 100).into(),
        )];
        let dst = Rectangle::new((10, 10).into(), (100, 100).into());
        let cut = [Rectangle::new((30, 30).into(), (20, 20).into())];
        let hole = Rectangle::<i32, Physical>::new((20, 20).into(), (20, 20).into());
        let res = cut_damage(&damage, dst, &cut);
        assert!(res.iter().all(|r| !r.overlaps(hole)));
        assert_eq!(area(&res), 10000 - 400);
    }

    #[test]
    fn cut_damage_without_overlap_is_identity() {
        let damage = [Rectangle::<i32, Physical>::new(
            (0, 0).into(),
            (100, 100).into(),
        )];
        let dst = Rectangle::new((10, 10).into(), (100, 100).into());
        let cut = [Rectangle::new((500, 500).into(), (20, 20).into())];
        assert_eq!(cut_damage(&damage, dst, &cut), damage.to_vec());
    }

    #[test]
    fn guard_clears_on_drop() {
        assert!(current().is_none());
        {
            let _g = set_current(Some(Arc::new(vec![Rectangle::from_size((1, 1).into())])));
            assert!(current().is_some());
        }
        assert!(current().is_none());
    }

    #[test]
    fn guard_restores_the_outer_cutout() {
        let outer: ShadowCutout = Arc::new(vec![Rectangle::new((1, 2).into(), (3, 4).into())]);
        let _outer = set_current(Some(outer.clone()));
        {
            let _inner = set_current(None);
            assert!(current().is_none());
        }
        assert_eq!(current(), Some(outer));
    }

    #[test]
    fn clip_rects_keeps_only_what_is_inside() {
        let bounds = Rectangle::<i32, Logical>::from_size((100, 50).into());
        let rects = [
            Rectangle::new((-10, 10).into(), (30, 10).into()),
            Rectangle::new((200, 10).into(), (30, 10).into()),
            Rectangle::new((i32::MIN, i32::MIN).into(), (1, 1).into()),
        ];
        assert_eq!(
            clip_rects(&rects, bounds),
            [Rectangle::new((0, 10).into(), (20, 10).into())]
        );
    }
}
