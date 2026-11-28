//! The curved path an anchored minimize or restore takes between a window and its anchor.

use niri_config::animations::{Curve, EasingParams, Kind};
use smithay::utils::{Logical, Point};

/// How long an anchored travel lasts.
pub const TRAVEL_MS: u32 = 450;

/// How far, in logical px, the path bows away from the straight line at its half-way point.
pub const TRAVEL_BULGE: f64 = 80.;

/// Centre of a window travelling from `window` to `anchor` at progress `p` in 0..=1: a quadratic
/// curve through `(window + anchor) / 2 + (-dy, dx) / L * TRAVEL_BULGE` at `p = 0.5`.
///
/// `(dx, dy)` is `anchor - window` and `L` its length. When the two coincide there is no
/// direction to bow toward, and the point stays put.
pub fn travel_point(
    window: Point<f64, Logical>,
    anchor: Point<f64, Logical>,
    p: f64,
) -> Point<f64, Logical> {
    let (dx, dy) = (anchor.x - window.x, anchor.y - window.y);
    let len = dx.hypot(dy);
    if len == 0. {
        return window;
    }

    let mid = (window + anchor).downscale(2.);
    let bow = Point::from((-dy / len * TRAVEL_BULGE, dx / len * TRAVEL_BULGE));
    let through = mid + bow;
    // The control point of the quadratic curve that passes through `through` at p = 0.5.
    let control = through.upscale(2.) - mid;

    let q = 1. - p;
    window.upscale(q * q) + control.upscale(2. * q * p) + anchor.upscale(p * p)
}

/// The animation config for an anchored travel, honouring an `off` base config.
pub fn travel_config(base: niri_config::Animation) -> niri_config::Animation {
    if base.off {
        return base;
    }

    // The nearest curve niri offers to the ease-in-out of Material's standard motion.
    niri_config::Animation {
        off: false,
        kind: Kind::Easing(EasingParams {
            duration_ms: TRAVEL_MS,
            curve: Curve::CubicBezier(0.4, 0., 0.2, 1.),
        }),
    }
}

/// Centre and scale factor of a travelling picture at progress `p`.
///
/// The factor goes linearly from `start_scale` to `end_scale`, and never below 0.
pub fn travel_frame(
    window: Point<f64, Logical>,
    anchor: Point<f64, Logical>,
    start_scale: f64,
    end_scale: f64,
    p: f64,
) -> (Point<f64, Logical>, f64) {
    let factor = (start_scale + (end_scale - start_scale) * p).max(0.);
    (travel_point(window, anchor, p), factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: (f64, f64) = (1000., 400.);
    const ANCHOR: (f64, f64) = (85., 1355.);

    fn pt(p: (f64, f64)) -> Point<f64, Logical> {
        Point::from(p)
    }

    #[test]
    fn the_path_starts_at_the_window_and_ends_at_the_anchor() {
        let start = travel_point(pt(WINDOW), pt(ANCHOR), 0.);
        let end = travel_point(pt(WINDOW), pt(ANCHOR), 1.);
        assert_eq!((start.x, start.y), WINDOW);
        assert!((end.x - ANCHOR.0).abs() < 1e-9 && (end.y - ANCHOR.1).abs() < 1e-9);
    }

    #[test]
    fn the_path_bows_by_the_bulge_at_the_half_way_point() {
        let l = (915f64).hypot(955.);
        let want_x = (1000. + 85.) / 2. + -955. / l * 80.;
        let want_y = (400. + 1355.) / 2. + -915. / l * 80.;
        let mid = travel_point(pt(WINDOW), pt(ANCHOR), 0.5);
        assert!((mid.x - want_x).abs() < 1e-6, "{} vs {want_x}", mid.x);
        assert!((mid.y - want_y).abs() < 1e-6, "{} vs {want_y}", mid.y);
    }

    #[test]
    fn coinciding_points_do_not_divide_by_zero() {
        for p in [0., 0.3, 0.5, 1.] {
            let at = travel_point(pt(WINDOW), pt(WINDOW), p);
            assert_eq!((at.x, at.y), WINDOW);
        }
    }

    #[test]
    fn an_off_config_stays_off_and_an_on_one_lasts_450_ms() {
        let on = niri_config::Animation {
            off: false,
            kind: Kind::Easing(EasingParams {
                duration_ms: 150,
                curve: Curve::EaseOutExpo,
            }),
        };
        let off = niri_config::Animation { off: true, ..on };
        assert!(travel_config(off).off);
        let got = travel_config(on);
        assert!(!got.off);
        let Kind::Easing(params) = got.kind else {
            panic!("a travel is an easing");
        };
        assert_eq!(params.duration_ms, 450);
        assert_eq!(params.curve, Curve::CubicBezier(0.4, 0., 0.2, 1.));
    }

    #[test]
    fn a_frame_scales_linearly_from_the_start_scale() {
        let (centre, factor) = travel_frame(pt(WINDOW), pt(ANCHOR), 0.8, 0.2, 0.);
        assert_eq!((centre.x, centre.y), WINDOW);
        assert!((factor - 0.8).abs() < 1e-9);

        let (centre, factor) = travel_frame(pt(WINDOW), pt(ANCHOR), 0.8, 0.2, 1.);
        assert!((centre.x - ANCHOR.0).abs() < 1e-9 && (centre.y - ANCHOR.1).abs() < 1e-9);
        assert!((factor - 0.2).abs() < 1e-9);

        let (_, factor) = travel_frame(pt(WINDOW), pt(ANCHOR), 1., -1., 1.);
        assert_eq!(factor, 0.);
    }
}
