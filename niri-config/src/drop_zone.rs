//! The `minimize-drop-zone` config block: a screen corner where a dropped window is minimized.

use knuffel::errors::DecodeError;

use crate::FloatOrInt;

/// Drop zone in a screen corner. Absent from the config means the feature is off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimizeDropZone {
    pub corner: DropZoneCorner,
    /// Radius of the zone around the corner, in logical pixels. Always positive.
    pub radius: f64,
    /// The rectangle a minimizing window travels to, relative to the corner.
    pub anchor: DropZoneAnchor,
}

#[derive(knuffel::DecodeScalar, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropZoneCorner {
    BottomLeft,
}

/// Travel target rectangle in logical pixels. `x` and `y` may be negative; `width` and `height` are
/// always positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropZoneAnchor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

// `FloatOrInt` accepts both `65` and `65.5`; the bounds only reject absurd values.
type Coord = FloatOrInt<-65535, 65535>;

#[derive(knuffel::Decode)]
struct DropZoneAnchorRaw {
    #[knuffel(property)]
    x: Coord,
    #[knuffel(property)]
    y: Coord,
    #[knuffel(property)]
    width: Coord,
    #[knuffel(property)]
    height: Coord,
}

#[derive(knuffel::Decode)]
struct MinimizeDropZoneRaw {
    #[knuffel(child, unwrap(argument))]
    corner: DropZoneCorner,
    #[knuffel(child, unwrap(argument))]
    radius: Coord,
    #[knuffel(child)]
    anchor: DropZoneAnchorRaw,
}

impl<S: knuffel::traits::ErrorSpan> knuffel::Decode<S> for MinimizeDropZone {
    fn decode_node(
        node: &knuffel::ast::SpannedNode<S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Result<Self, DecodeError<S>> {
        let raw = MinimizeDropZoneRaw::decode_node(node, ctx)?;

        // Spans of the individual children are gone after the derive, so errors point at the
        // whole block.
        let radius = raw.radius.0;
        let anchor = DropZoneAnchor {
            x: raw.anchor.x.0,
            y: raw.anchor.y.0,
            width: raw.anchor.width.0,
            height: raw.anchor.height.0,
        };
        if radius <= 0. {
            ctx.emit_error(DecodeError::conversion(
                node,
                "radius must be greater than 0",
            ));
        }
        if anchor.width <= 0. || anchor.height <= 0. {
            ctx.emit_error(DecodeError::conversion(
                node,
                "anchor width and height must be greater than 0",
            ));
        }

        Ok(Self {
            corner: raw.corner,
            radius,
            anchor,
        })
    }
}
