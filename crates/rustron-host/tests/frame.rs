use rustron_host::ui::frame::edge_at;
use winit::window::ResizeDirection as D;

#[test]
fn edges_and_corners() {
    let at = |x, y| edge_at(x, y, 800.0, 600.0, 1.0);
    assert_eq!(at(400.0, 300.0), None);
    assert_eq!(at(2.0, 300.0), Some(D::West));
    assert_eq!(at(799.0, 300.0), Some(D::East));
    assert_eq!(at(400.0, 1.0), Some(D::North));
    assert_eq!(at(400.0, 598.0), Some(D::South));
    assert_eq!(at(1.0, 1.0), Some(D::NorthWest));
    assert_eq!(at(798.0, 2.0), Some(D::NorthEast));
    assert_eq!(at(1.0, 598.0), Some(D::SouthWest));
    assert_eq!(at(799.0, 599.0), Some(D::SouthEast));
    assert_eq!(at(6.5, 300.0), None);
}

#[test]
fn margin_scales_with_the_display() {
    // 6 logical px at scale 2 is 12 physical.
    assert_eq!(edge_at(11.0, 300.0, 1600.0, 1200.0, 2.0), Some(D::West));
    assert_eq!(edge_at(13.0, 300.0, 1600.0, 1200.0, 2.0), None);
}
