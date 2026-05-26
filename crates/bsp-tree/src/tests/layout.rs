use crate::{BspTree, Direction, Split};

#[test]
fn test_resize_simple() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    // Split vertically -> [Left, Right] (50/50)
    let right = tree.split(root, Split::Vertical);
    let left = tree.sibling(right).unwrap();

    // Resize Left to the right by 10px
    let success = tree.resize(left, Direction::Right, 10.0);
    assert!(success);

    let r_left = tree.get_rect(left).unwrap();
    let r_right = tree.get_rect(right).unwrap();

    // Use approximate equality for floating point
    assert!((r_left.w - 60.0).abs() < 1e-5);
    assert!((r_right.w - 40.0).abs() < 1e-5);
    assert!((r_right.x - 60.0).abs() < 1e-5);
}

#[test]
fn test_equalize_axis() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    // Create uneven splits
    let b = tree.split(root, Split::Vertical);
    let a = tree.sibling(b).unwrap();
    tree.set_split_ratio(root, 0.2); // A: 20, B: 80

    tree.equalize(false); // Axis equalization
    let r_a = tree.get_rect(a).unwrap();
    let r_b = tree.get_rect(b).unwrap();

    assert!((r_a.w - 50.0).abs() < 1e-5);
    assert!((r_b.w - 50.0).abs() < 1e-5);
}

#[test]
fn test_relayout() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();
    let b = tree.split(root, Split::Vertical);
    let a = tree.sibling(b).unwrap();

    // Change root size
    tree.relayout(0.0, 0.0, 200.0, 200.0);

    let r_a = tree.get_rect(a).unwrap();
    let r_b = tree.get_rect(b).unwrap();

    assert!((r_a.w - 100.0).abs() < 1e-5);
    assert!((r_b.w - 100.0).abs() < 1e-5);
    assert!((r_b.x - 100.0).abs() < 1e-5);
    assert!((r_a.h - 200.0).abs() < 1e-5);
}
