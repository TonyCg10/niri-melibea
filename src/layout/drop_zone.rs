//! Geometry of the minimize drop zone: which output-local points fall in the zone, and where the
//! dock anchor sits.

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
    let dx = pos.x - vertex.x;
    let dy = pos.y - vertex.y;
    (dx * dx + dy * dy).sqrt() <= zone.radius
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
}
