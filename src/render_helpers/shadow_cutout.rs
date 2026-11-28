//! Output rectangles where window shadows are not drawn, so a layer's glass does not blur them.

use std::cell::RefCell;
use std::sync::Arc;

use smithay::utils::{Logical, Physical, Point, Rectangle};

/// Output-physical rectangles where tile shadows are not drawn.
pub type ShadowCutout = Arc<Vec<Rectangle<i32, Physical>>>;

thread_local! {
    static CURRENT: RefCell<Option<ShadowCutout>> = const { RefCell::new(None) };
}

/// Clears the current cutout when dropped.
#[must_use = "the cutout is cleared when the guard is dropped"]
pub struct CutoutGuard;

impl Drop for CutoutGuard {
    fn drop(&mut self) {
        CURRENT.with(|c| *c.borrow_mut() = None);
    }
}

/// Sets the cutout that `Tile` attaches to its shadow, until the guard is dropped.
pub fn set_current(cutout: Option<ShadowCutout>) -> CutoutGuard {
    CURRENT.with(|c| *c.borrow_mut() = cutout);
    CutoutGuard
}

/// The cutout set by [`set_current`], if any.
pub fn current() -> Option<ShadowCutout> {
    CURRENT.with(|c| c.borrow().clone())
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
        let bands: Vec<Rectangle<i32, Logical>> = (0..20)
            .map(|i| Rectangle::new((0, i * 2).into(), (10, 2).into()))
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
}
