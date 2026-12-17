//! Software cursor rendering for the udev backend.
//!
//! The cursor is composited as a regular render element instead of using
//! the DRM cursor plane. That avoids the virtio-gpu hardware-cursor path
//! (which showed an upside-down cursor in the QEMU VM) and keeps the
//! orientation under our control on every GPU.
//!
//! `PointerElement` is adapted from Smithay's anvil example (MIT License,
//! see `LICENSE-smithay.txt`). The default arrow image is generated from
//! the bitmap below so no xcursor theme files are needed at runtime;
//! client-provided cursor surfaces are rendered as-is.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportAll, ImportMem, Renderer, Texture,
            element::{
                AsRenderElements, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::WaylandSurfaceRenderElement,
            },
        },
    },
    input::pointer::CursorImageStatus,
    render_elements,
    utils::{Physical, Point, Scale, Transform},
};

/// Default arrow, white fill with a black outline. `X` = black,
/// `W` = white, `.` = transparent. The hotspot is the top-left pixel.
const ARROW: &[&str] = &[
    "X...............",
    "XX..............",
    "XWX.............",
    "XWWX............",
    "XWWWX...........",
    "XWWWWX..........",
    "XWWWWWX.........",
    "XWWWWWWX........",
    "XWWWWWWWX.......",
    "XWWWWWWWWX......",
    "XWWWWWWWWWX.....",
    "XWWWWWWWWWWX....",
    "XWWWWWWXXXXXX...",
    "XWWWXWWX........",
    "XWWX.XWWX.......",
    "XWX..XWWX.......",
    "XX....XWWX......",
    ".......XWWX.....",
    "........XWWX....",
    "........XXXX....",
];

/// The default cursor image as RGBA pixels, with size and hotspot.
/// Also handed to XWayland as its default X cursor. Black/white are
/// channel-symmetric, so the same bytes serve as Argb8888 (BGRA in
/// memory) for rendering and as RGBA for X11.
pub fn default_cursor_rgba() -> (
    Vec<u8>,
    smithay::utils::Size<u16, smithay::utils::Logical>,
    smithay::utils::Point<u16, smithay::utils::Logical>,
) {
    let height = ARROW.len();
    let width = ARROW[0].len();
    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in ARROW {
        debug_assert_eq!(row.len(), width);
        for ch in row.chars() {
            let pixel: [u8; 4] = match ch {
                'X' => [0, 0, 0, 255],
                'W' => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    (pixels, (width as u16, height as u16).into(), (0, 0).into())
}

/// Build the default cursor image as a memory render buffer.
pub fn default_cursor_buffer() -> MemoryRenderBuffer {
    let (pixels, size, _hotspot) = default_cursor_rgba();
    MemoryRenderBuffer::from_slice(
        &pixels,
        Fourcc::Argb8888,
        (size.w as i32, size.h as i32),
        1,
        Transform::Normal,
        None,
    )
}

pub struct PointerElement {
    buffer: MemoryRenderBuffer,
    status: CursorImageStatus,
}

impl PointerElement {
    pub fn new() -> Self {
        Self {
            buffer: default_cursor_buffer(),
            status: CursorImageStatus::default_named(),
        }
    }

    pub fn set_status(&mut self, status: CursorImageStatus) {
        self.status = status;
    }
}

impl Default for PointerElement {
    fn default() -> Self {
        Self::new()
    }
}

render_elements! {
    pub PointerRenderElement<R> where R: ImportAll + ImportMem;
    Surface=WaylandSurfaceRenderElement<R>,
    Memory=MemoryRenderBufferRenderElement<R>,
}

impl<R: Renderer> std::fmt::Debug for PointerRenderElement<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Surface(arg0) => f.debug_tuple("Surface").field(arg0).finish(),
            Self::Memory(arg0) => f.debug_tuple("Memory").field(arg0).finish(),
            Self::_GenericCatcher(arg0) => f.debug_tuple("_GenericCatcher").field(arg0).finish(),
        }
    }
}

impl<T: Texture + Clone + Send + 'static, R> AsRenderElements<R> for PointerElement
where
    R: Renderer<TextureId = T> + ImportAll + ImportMem,
{
    type RenderElement = PointerRenderElement<R>;

    fn render_elements<E>(
        &self,
        renderer: &mut R,
        location: Point<i32, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<E>
    where
        E: From<PointerRenderElement<R>>,
    {
        match &self.status {
            CursorImageStatus::Hidden => vec![],
            // Named shapes all use the default arrow for now.
            CursorImageStatus::Named(_) => {
                match MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    location.to_f64(),
                    &self.buffer,
                    None,
                    None,
                    None,
                    Kind::Cursor,
                ) {
                    Ok(element) => vec![PointerRenderElement::<R>::from(element).into()],
                    Err(_) => vec![],
                }
            }
            CursorImageStatus::Surface(surface) => {
                let elements: Vec<PointerRenderElement<R>> =
                    smithay::backend::renderer::element::surface::render_elements_from_surface_tree(
                        renderer,
                        surface,
                        location,
                        scale,
                        alpha,
                        Kind::Cursor,
                    );
                elements.into_iter().map(E::from).collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cursor_rgba_shape() {
        let (pixels, size, hotspot) = default_cursor_rgba();
        assert_eq!(pixels.len(), size.w as usize * size.h as usize * 4);
        assert_eq!(hotspot, (0, 0).into());
        // Hotspot pixel is opaque black.
        assert_eq!(&pixels[0..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn arrow_bitmap_is_rectangular() {
        let width = ARROW[0].len();
        assert!(ARROW.iter().all(|row| row.len() == width));
        // Hotspot pixel must be opaque so the tip is visible.
        assert_eq!(&ARROW[0][0..1], "X");
    }
}
