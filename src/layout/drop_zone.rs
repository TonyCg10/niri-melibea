//! Geometry of the minimize drop zone: which output-local points fall in the zone, and where a
//! minimizing window travels to.

use niri_config::{DropZoneCorner, MinimizeDropZone};
use smithay::utils::{Logical, Point, Rectangle, Size};

/// The output-local point the zone is anchored to, for `corner`.
fn corner_vertex(corner: DropZoneCorner, output_size: Size<f64, Logical>) -> Point<f64, Logical> {
    match corner {
        DropZoneCorner::BottomLeft => Point::from((0., output_size.h)),
    }
}

/// Whether `pos` (output-local logical) is inside the zone of an output of `output_size`.
pub fn contains(
    zone: &MinimizeDropZone,
    output_size: Size<f64, Logical>,
    pos: Point<f64, Logical>,
) -> bool {
    let vertex = corner_vertex(zone.corner, output_size);
    (pos.x - vertex.x).hypot(pos.y - vertex.y) <= zone.radius
}

/// How far beyond the zone's radius, in logical px, the pull still reaches.
const PULL_REACH: f64 = 240.;

/// The distance in logical px over which the pull falls from 1 to 0.
const PULL_SPAN: f64 = 300.;

/// The pull `pos` (output-local logical) feels toward the zone of an output of `output_size`:
/// 0 far from the zone's corner, 1 well inside the zone. It is not gated on [`contains`], so it
/// is non-zero for a little while just outside the zone.
pub fn pull(
    zone: &MinimizeDropZone,
    output_size: Size<f64, Logical>,
    pos: Point<f64, Logical>,
) -> f64 {
    let vertex = corner_vertex(zone.corner, output_size);
    let d = (pos.x - vertex.x).hypot(pos.y - vertex.y);
    ((zone.radius + PULL_REACH - d) / PULL_SPAN).clamp(0., 1.)
}

/// The scale of the moved tile at pull `t`: 1 at rest, 0.4 at full pull.
pub fn pull_scale(t: f64) -> f64 {
    1. - 0.6 * t
}

/// The opacity of the moved tile at pull `t`: 1 at rest, 0.6 at full pull.
pub fn pull_alpha(t: f64) -> f64 {
    1. - 0.4 * t
}

/// The travel target in output-local logical coordinates.
pub fn anchor(zone: &MinimizeDropZone, output_size: Size<f64, Logical>) -> Rectangle<f64, Logical> {
    let vertex = corner_vertex(zone.corner, output_size);
    let a = zone.anchor;
    Rectangle::new(
        Point::from((vertex.x + a.x, vertex.y + a.y)),
        Size::from((a.width, a.height)),
    )
}

#[cfg(test)]
mod tests {
    use niri_config::DropZoneAnchor;

    use super::*;

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    fn zone() -> MinimizeDropZone {
        MinimizeDropZone {
            corner: DropZoneCorner::BottomLeft,
            radius: 200.,
            anchor: DropZoneAnchor {
                x: 65.,
                y: -105.,
                width: 40.,
                height: 40.,
            },
        }
    }

    fn output() -> Size<f64, Logical> {
        Size::from((2560., 1440.))
    }

    #[test]
    fn contains_points_inside_the_radius() {
        assert!(contains(&zone(), output(), Point::from((100., 1400.))));
        assert!(contains(&zone(), output(), Point::from((0., 1241.))));
    }

    #[test]
    fn contains_rejects_points_outside_the_radius() {
        // Distance from (0, 1440) is about 205.
        assert!(!contains(&zone(), output(), Point::from((150., 1300.))));
        assert!(!contains(&zone(), output(), Point::from((201., 1440.))));
        assert!(!contains(&zone(), output(), Point::from((100., 100.))));
    }

    #[test]
    fn anchor_is_offset_from_the_bottom_left_corner() {
        assert_eq!(
            anchor(&zone(), output()),
            Rectangle::new((65., 1335.).into(), (40., 40.).into())
        );
    }

    #[test]
    fn pull_is_zero_at_and_beyond_the_reach() {
        // The reach is the radius plus 240, here 440 from the corner (0, 1440).
        assert_close(pull(&zone(), output(), Point::from((440., 1440.))), 0.);
        assert_close(pull(&zone(), output(), Point::from((900., 1440.))), 0.);
    }

    #[test]
    fn pull_is_one_well_inside_the_zone() {
        // Full pull up to 60 px inside the radius, here 140 from the corner.
        assert_close(pull(&zone(), output(), Point::from((140., 1440.))), 1.);
        assert_close(pull(&zone(), output(), Point::from((0., 1440.))), 1.);
    }

    #[test]
    fn pull_falls_linearly_across_the_reach() {
        // Distance 290 is halfway between 140 and 440.
        assert_close(pull(&zone(), output(), Point::from((290., 1440.))), 0.5);
    }

    #[test]
    fn pull_reaches_outside_the_zone() {
        // Distance 300 is outside the radius of 200 but still pulls.
        assert!(!contains(&zone(), output(), Point::from((300., 1440.))));
        assert!(pull(&zone(), output(), Point::from((300., 1440.))) > 0.);
    }

    #[test]
    fn pull_scale_shrinks_to_sixty_percent_of_the_tile_at_full_pull() {
        assert_close(pull_scale(0.), 1.);
        assert_close(pull_scale(1.), 0.4);
    }

    #[test]
    fn pull_alpha_dims_to_sixty_percent_at_full_pull() {
        assert_close(pull_alpha(0.), 1.);
        assert_close(pull_alpha(1.), 0.6);
    }
}
