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

    // Check the buffer before spending a render on it.
    if !buffer.is_alive() {
        return Err(CaptureError::Buffer);
    }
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
