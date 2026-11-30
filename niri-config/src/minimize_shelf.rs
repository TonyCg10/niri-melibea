//! The `minimize-shelf` config block: the strip along the left edge that the shell keeps free.

use crate::FloatOrInt;

/// The strip along the left edge of every output, in logical pixels. Absent from the config means
/// the compositor does not report whether a window covers it.
#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)]
pub struct MinimizeShelf {
    /// Width of the strip. Required.
    #[knuffel(child, unwrap(argument))]
    pub width: FloatOrInt<1, 65535>,
}
