//! Renders one window and copies its picture into a client's `wl_shm` buffer for window capture.

use std::ptr;

use anyhow::{anyhow, Context as _};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::ExportMem as _;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::Resource as _;
use smithay::utils::{Physical, Point, Scale, Size, Transform};
use smithay::wayland::shm::{self, BufferData};

use super::{render_and_download, RenderCtx, RenderTarget};
use crate::layout::LayoutElement as _;
use crate::window::mapped::Mapped;

#[derive(Debug)]
pub enum CaptureError {
    /// The buffer does not fit the constraints or cannot be written.
    Buffer,
    Render(anyhow::Error),
}

/// Where the rows go in a buffer that passed the checks, all in bytes.
#[derive(Debug, Clone, Copy)]
struct Layout {
    offset: usize,
    stride: usize,
    row: usize,
    height: usize,
}

/// Checks a client's buffer against the picture size and the pool length.
///
/// Every value comes from the client, so all arithmetic is checked.
fn layout(data: &BufferData, pool_len: usize, size: Size<i32, Physical>) -> Option<Layout> {
    if data.format != wl_shm::Format::Argb8888 || data.width != size.w || data.height != size.h {
        return None;
    }

    let offset = usize::try_from(data.offset).ok()?;
    let stride = usize::try_from(data.stride).ok()?;
    let width = usize::try_from(size.w).ok()?;
    let height = usize::try_from(size.h).ok()?;

    let row = width.checked_mul(4)?;
    if stride < row {
        return None;
    }

    let end = stride.checked_mul(height)?.checked_add(offset)?;
    (end <= pool_len).then_some(Layout {
        offset,
        stride,
        row,
        height,
    })
}

/// Renders `mapped` at `size` and `scale` into `buffer`, row by row, leaving any row padding and
/// the rest of the pool untouched.
pub fn render_window_to_shm(
    renderer: &mut GlesRenderer,
    mapped: &Mapped,
    size: Size<i32, Physical>,
    scale: Scale<f64>,
    buffer: &WlBuffer,
) -> Result<(), CaptureError> {
    let _span = tracy_client::span!("render_window_to_shm");

    // A destroyed buffer still hands out its pool, so ask the object. Nothing is dispatched until
    // this function returns, so the answer holds for the copy below.
    if !buffer.is_alive() {
        return Err(CaptureError::Buffer);
    }
    // Check the buffer before spending a render on it.
    shm::with_buffer_contents(buffer, |_, len, data| layout(&data, len, size))
        .ok()
        .flatten()
        .ok_or(CaptureError::Buffer)?;

    let mut elements = Vec::new();
    let ctx = RenderCtx {
        renderer: &mut *renderer,
        target: RenderTarget::Screencast,
        xray: None,
    };
    mapped.render_normal(ctx, Point::from((0., 0.)), scale, 1., &mut |elem| {
        elements.push(elem)
    });

    let mapping = render_and_download(
        renderer,
        size,
        scale,
        Transform::Normal,
        Fourcc::Argb8888,
        elements.iter().rev(),
    )
    .map_err(CaptureError::Render)?;
    let pixels = renderer
        .map_texture(&mapping)
        .context("error mapping texture")
        .map_err(CaptureError::Render)?;

    shm::with_buffer_contents_mut(buffer, |dst, len, data| {
        // The pool may have changed since the first check; check again where the bytes go.
        let layout = layout(&data, len, size).ok_or(CaptureError::Buffer)?;

        let expected = layout.row.checked_mul(layout.height);
        if expected != Some(pixels.len()) {
            return Err(CaptureError::Render(anyhow!(
                "downloaded {} bytes, expected {expected:?}",
                pixels.len()
            )));
        }

        for y in 0..layout.height {
            // `layout` holds offset + stride * height <= len, so each row ends inside the pool.
            let start = y
                .checked_mul(layout.stride)
                .and_then(|row_start| row_start.checked_add(layout.offset))
                .filter(|start| start.checked_add(layout.row).is_some_and(|end| end <= len))
                .ok_or(CaptureError::Buffer)?;
            let src = y * layout.row;

            // SAFETY: `dst` points to the pool's `len` mapped bytes, held for this closure, and
            // `start + row <= len` was checked above. `src + row <= pixels.len()` because
            // `pixels.len() == row * height` and `y < height`. The pool is client memory, so we
            // copy through raw pointers and build no Rust reference over it; the GPU download and
            // the pool never overlap.
            unsafe {
                ptr::copy_nonoverlapping(pixels.as_ptr().add(src), dst.add(start), layout.row);
            }
        }

        Ok(())
    })
    .map_err(|_| CaptureError::Buffer)?
}

#[cfg(test)]
mod tests {
    //! smithay refuses most bad buffers before they reach the compositor, so the headless capture
    //! tests cannot drive these checks.

    use super::*;

    const WIDTH: i32 = 100;
    const HEIGHT: i32 = 50;
    /// The pool length that exactly holds `fitting()`.
    const LEN: usize = 64 + 416 * 50;

    fn fitting() -> BufferData {
        BufferData {
            offset: 64,
            width: WIDTH,
            height: HEIGHT,
            stride: 416,
            format: wl_shm::Format::Argb8888,
        }
    }

    fn check(data: BufferData, pool_len: usize) -> Option<Layout> {
        layout(&data, pool_len, Size::from((WIDTH, HEIGHT)))
    }

    #[test]
    fn an_exact_fit_is_accepted() {
        let layout = check(fitting(), LEN).expect("the buffer fits");

        assert_eq!(layout.offset, 64);
        assert_eq!(layout.stride, 416);
        assert_eq!(layout.row, 400);
        assert_eq!(layout.height, 50);
    }

    #[test]
    fn a_narrow_or_negative_stride_is_rejected() {
        for stride in [399, 0, -416, i32::MIN] {
            let data = BufferData {
                stride,
                ..fitting()
            };
            assert!(check(data, LEN).is_none(), "stride {stride}");
        }
    }

    #[test]
    fn a_negative_offset_is_rejected() {
        for offset in [-1, i32::MIN] {
            let data = BufferData {
                offset,
                ..fitting()
            };
            assert!(check(data, LEN).is_none(), "offset {offset}");
        }
    }

    #[test]
    fn a_pool_one_byte_short_is_rejected() {
        assert!(check(fitting(), LEN - 1).is_none());
    }

    #[test]
    fn a_wrong_format_or_size_is_rejected() {
        for data in [
            BufferData {
                format: wl_shm::Format::Xrgb8888,
                ..fitting()
            },
            BufferData {
                width: WIDTH - 1,
                ..fitting()
            },
            BufferData {
                width: WIDTH + 1,
                ..fitting()
            },
            BufferData {
                height: HEIGHT - 1,
                ..fitting()
            },
            BufferData {
                height: HEIGHT + 1,
                ..fitting()
            },
        ] {
            assert!(check(data, LEN).is_none(), "{data:?}");
        }
    }

    #[test]
    fn values_that_overflow_the_client_s_integers_are_rejected() {
        // The end of the buffer does not fit in 32 bits.
        for data in [
            BufferData {
                offset: i32::MAX,
                ..fitting()
            },
            BufferData {
                stride: i32::MAX,
                ..fitting()
            },
        ] {
            assert!(check(data, LEN).is_none(), "{data:?}");
        }

        // The largest values of all: no wrap-around may bring the end back inside the pool.
        let data = BufferData {
            offset: i32::MAX,
            width: i32::MAX,
            height: i32::MAX,
            stride: i32::MAX,
            format: wl_shm::Format::Argb8888,
        };
        let size = Size::from((i32::MAX, i32::MAX));
        assert!(layout(&data, LEN, size).is_none());
    }
}
