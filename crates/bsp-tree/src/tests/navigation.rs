use crate::{BspTree, Direction, Split};

#[test]
fn test_navigation_simple() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    // Split vertically -> [Left, Right]
    let right = tree.split(root, Split::Vertical);
    let left = tree.sibling(right).unwrap();

    assert_eq!(tree.navigate(left, Direction::Right), Some(right));
    assert_eq!(tree.navigate(right, Direction::Left), Some(left));
    assert_eq!(tree.navigate(left, Direction::Up), None);
}

#[test]
fn test_navigation_complex() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    // Grid layout:
    // +---+---+
    // | A | B |
    // +---+---+
    // | C | D |
    // +---+---+

    let right_half = tree.split(root, Split::Vertical);
    let left_half = tree.sibling(right_half).unwrap();

    let c = tree.split(left_half, Split::Horizontal);
    let a = tree.sibling(c).unwrap();

    let d = tree.split(right_half, Split::Horizontal);
    let b = tree.sibling(d).unwrap();

    // From A
    assert_eq!(tree.navigate(a, Direction::Right), Some(b));
    assert_eq!(tree.navigate(a, Direction::Down), Some(c));

    // From D
    assert_eq!(tree.navigate(d, Direction::Left), Some(c));
    assert_eq!(tree.navigate(d, Direction::Up), Some(b));
}

#[test]
fn test_navigation_closest_leaf() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    // +---+---+
    // | A | B |
    // +---+---+
    // |   C   |
    // +-------+

    let bottom = tree.split(root, Split::Horizontal);
    let top = tree.sibling(bottom).unwrap();

    let b = tree.split(top, Split::Vertical);
    let a = tree.sibling(b).unwrap();

    // From bottom (C) to Up. Should ideally go to A or B based on overlap.
    // Our implementation uses overlap amount.
    assert!(matches!(tree.navigate(bottom, Direction::Up), Some(id) if id == a || id == b));

    // From A to Down should be C
    assert_eq!(tree.navigate(a, Direction::Down), Some(bottom));
}
