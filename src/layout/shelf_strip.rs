//! Geometry of the minimize shelf: the strip along the left edge of an output, and whether a tile
//! covers it.

use smithay::utils::{Logical, Rectangle, Size};

/// The strip along the left edge of an output: `width` wide, from the top of the working area to
/// the bottom of the output. A strip wider than the output is the whole width.
pub fn strip(
    width: f64,
    view_size: Size<f64, Logical>,
    working_area: Rectangle<f64, Logical>,
) -> Rectangle<f64, Logical> {
    let top = working_area.loc.y;
    let size = Size::from((width.min(view_size.w).max(0.), (view_size.h - top).max(0.)));
    Rectangle::new((0., top).into(), size)
}

/// Whether `tile` overlaps `strip` in an area above zero. Touching edges do not cover.
pub fn covers(strip: Rectangle<f64, Logical>, tile: Rectangle<f64, Logical>) -> bool {
    let w =
        (strip.loc.x + strip.size.w).min(tile.loc.x + tile.size.w) - strip.loc.x.max(tile.loc.x);
    let h =
        (strip.loc.y + strip.size.h).min(tile.loc.y + tile.size.h) - strip.loc.y.max(tile.loc.y);
    w > 0. && h > 0.
}

#[cfg(test)]
mod tests {
    use smithay::utils::{Logical, Rectangle, Size};

    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rectangle<f64, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    #[test]
    fn the_strip_runs_from_the_working_area_s_top_to_the_output_s_bottom() {
        let view = Size::from((2560., 1440.));
        let got = strip(250., view, rect(0., 40., 2560., 1400.));
        assert_eq!(got, rect(0., 40., 250., 1400.));
    }

    #[test]
    fn a_strip_wider_than_the_output_is_the_whole_output() {
        let view = Size::from((1920., 1080.));
        let got = strip(65535., view, rect(0., 0., 1920., 1080.));
        assert_eq!(got.size.w, 1920.);
        assert_eq!(got.size.h, 1080.);
    }

    #[test]
    fn overlap_covers_and_touching_does_not() {
        let strip = rect(0., 40., 250., 1400.);
        assert!(covers(strip, rect(16., 56., 100., 100.)));
        assert!(!covers(strip, rect(250., 56., 100., 100.)));
        assert!(covers(strip, rect(249.5, 56., 100., 100.)));
        assert!(!covers(strip, rect(-300., 56., 300., 100.)));
        // Under the bar.
        assert!(!covers(strip, rect(16., 0., 100., 40.)));
        assert!(covers(strip, rect(0., 0., 2560., 1440.)));
        assert!(!covers(strip, rect(16., 56., 0., 0.)));
    }
}
