//! Frameless windows (decision D8): resize edges. Dragging and double-click maximize come from the
//! page (`app_region.js`); the host only has to find the edges, since the page can't see them.

use winit::window::ResizeDirection;

/// Distance from a window edge, in logical pixels, that counts as the edge.
pub const EDGE: f64 = 6.0;

/// The resize direction for a pointer at `(x, y)` physical pixels in a window of `(w, h)` physical
/// pixels at `scale`, or `None` in the interior.
pub fn edge_at(x: f64, y: f64, w: f64, h: f64, scale: f64) -> Option<ResizeDirection> {
    let margin = EDGE * scale;
    let left = x < margin;
    let right = x >= w - margin;
    let top = y < margin;
    let bottom = y >= h - margin;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (_, true, true, _) => Some(ResizeDirection::NorthEast),
        (true, _, _, true) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, ..) => Some(ResizeDirection::West),
        (_, true, ..) => Some(ResizeDirection::East),
        (_, _, true, _) => Some(ResizeDirection::North),
        (_, _, _, true) => Some(ResizeDirection::South),
        _ => None,
    }
}

pub fn resize_cursor(direction: ResizeDirection) -> winit::window::CursorIcon {
    use winit::window::CursorIcon as C;
    match direction {
        ResizeDirection::North => C::NResize,
        ResizeDirection::South => C::SResize,
        ResizeDirection::East => C::EResize,
        ResizeDirection::West => C::WResize,
        ResizeDirection::NorthEast => C::NeResize,
        ResizeDirection::NorthWest => C::NwResize,
        ResizeDirection::SouthEast => C::SeResize,
        ResizeDirection::SouthWest => C::SwResize,
    }
}
