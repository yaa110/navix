use crate::{BspTree, Direction, NodeId, Split};

fn build_2x3_grid() -> BspTree {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 200.0);
    let root = tree.root_id();

    let bottom = tree.split(root, Split::Horizontal);
    let top = tree.sibling(bottom).unwrap();

    let top_right = tree.split(top, Split::Vertical);
    let _p1 = tree.sibling(top_right).unwrap();

    let _p3 = tree.split(top_right, Split::Vertical);
    let _p2 = tree.sibling(_p3).unwrap();

    let bottom_right = tree.split(bottom, Split::Vertical);
    let _p4 = tree.sibling(bottom_right).unwrap();

    let _p6 = tree.split(bottom_right, Split::Vertical);
    let _p5 = tree.sibling(_p6).unwrap();

    tree.equalize(false);
    tree
}

fn build_3x2_grid() -> BspTree {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 200.0);
    let root = tree.root_id();

    let right = tree.split(root, Split::Vertical);
    let left = tree.sibling(right).unwrap();

    let left_bottom = tree.split(left, Split::Horizontal);
    let _p1 = tree.sibling(left_bottom).unwrap();

    let _p3 = tree.split(left_bottom, Split::Horizontal);
    let _p2 = tree.sibling(_p3).unwrap();

    let right_bottom = tree.split(right, Split::Horizontal);
    let _p4 = tree.sibling(right_bottom).unwrap();

    let _p6 = tree.split(right_bottom, Split::Horizontal);
    let _p5 = tree.sibling(_p6).unwrap();

    tree.equalize(false);
    tree
}

fn build_2x2_grid() -> BspTree {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 200.0);
    let root = tree.root_id();

    let bottom = tree.split(root, Split::Horizontal);
    let top = tree.sibling(bottom).unwrap();

    tree.split(top, Split::Vertical);
    tree.split(bottom, Split::Vertical);
    tree
}

fn leaf_split_x(tree: &BspTree, leaf: NodeId) -> f32 {
    let r = tree.get_rect(leaf).unwrap();
    r.x + r.w
}

fn leaf_start_x(tree: &BspTree, leaf: NodeId) -> f32 {
    tree.get_rect(leaf).unwrap().x
}

fn leaf_width(tree: &BspTree, leaf: NodeId) -> f32 {
    tree.get_rect(leaf).unwrap().w
}

fn leaf_split_y(tree: &BspTree, leaf: NodeId) -> f32 {
    let r = tree.get_rect(leaf).unwrap();
    r.y + r.h
}

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

macro_rules! assert_approx {
    ($a:expr, $b:expr, $msg:expr) => {
        assert!(approx_eq($a, $b), "{} — expected ~{}, got {}", $msg, $b, $a);
    };
}

// ---------------------------------------------------------------------------
// 2x3 grid: linked-border resize preserves nested split positions
// ---------------------------------------------------------------------------

#[test]
fn test_2x3_grid_resize_right_from_pane1_preserves_nested_borders() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p2 = tree.navigate(p1, Direction::Right).unwrap();
    let p4 = tree.navigate(p1, Direction::Down).unwrap();
    let p5 = tree.navigate(p4, Direction::Right).unwrap();

    let old_2_3 = leaf_split_x(&tree, p2);
    let old_5_6 = leaf_split_x(&tree, p5);

    tree.resize(p1, Direction::Right, 10.0);

    assert_approx!(leaf_split_x(&tree, p1), 110.0, "1|2 border moved right");
    assert_approx!(leaf_split_x(&tree, p4), 110.0, "4|5 border linked");
    assert_approx!(
        leaf_split_x(&tree, p2),
        old_2_3,
        "2|3 border position preserved"
    );
    assert_approx!(
        leaf_split_x(&tree, p5),
        old_5_6,
        "5|6 border position preserved"
    );
}

#[test]
fn test_2x3_grid_resize_left_from_pane1_preserves_nested_borders() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p2 = tree.navigate(p1, Direction::Right).unwrap();
    let p4 = tree.navigate(p1, Direction::Down).unwrap();
    let p5 = tree.navigate(p4, Direction::Right).unwrap();

    let old_2_3 = leaf_split_x(&tree, p2);
    let old_5_6 = leaf_split_x(&tree, p5);

    tree.resize(p1, Direction::Left, 10.0);

    assert_approx!(leaf_split_x(&tree, p1), 90.0, "1|2 border moved left");
    assert_approx!(leaf_split_x(&tree, p4), 90.0, "4|5 border linked");
    assert_approx!(leaf_split_x(&tree, p2), old_2_3, "2|3 border preserved");
    assert_approx!(leaf_split_x(&tree, p5), old_5_6, "5|6 border preserved");
}

#[test]
fn test_2x3_grid_resize_left_from_pane3_preserves_nested_borders() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p2 = tree.navigate(p1, Direction::Right).unwrap();
    let p3 = tree.navigate(p2, Direction::Right).unwrap();
    let p4 = tree.navigate(p1, Direction::Down).unwrap();
    let p5 = tree.navigate(p4, Direction::Right).unwrap();

    let old_1_2 = leaf_split_x(&tree, p1);
    let old_4_5 = leaf_split_x(&tree, p4);

    tree.resize(p3, Direction::Left, 10.0);

    assert_approx!(leaf_split_x(&tree, p2), 190.0, "2|3 border moved left");
    assert_approx!(leaf_split_x(&tree, p5), 190.0, "5|6 border linked");
    assert_approx!(leaf_split_x(&tree, p1), old_1_2, "1|2 border preserved");
    assert_approx!(leaf_split_x(&tree, p4), old_4_5, "4|5 border preserved");
}

// ---------------------------------------------------------------------------
// Resize up / down with linked borders
// ---------------------------------------------------------------------------

#[test]
fn test_3x2_grid_resize_down_from_pane1_preserves_nested_borders() {
    let mut tree = build_3x2_grid();

    let p1 = tree
        .first_child(tree.first_child(tree.root_id()).unwrap())
        .unwrap();
    let p2 = tree.navigate(p1, Direction::Down).unwrap();
    let p4 = tree.navigate(p1, Direction::Right).unwrap();
    let p5 = tree.navigate(p4, Direction::Down).unwrap();

    let old_2_3 = leaf_split_y(&tree, p2);
    let old_5_6 = leaf_split_y(&tree, p5);

    tree.resize(p1, Direction::Down, 5.0);

    assert_approx!(leaf_split_y(&tree, p1), 71.66667, "1|2 border moved down");
    assert_approx!(
        leaf_split_y(&tree, p4),
        leaf_split_y(&tree, p1),
        "4|5 border linked"
    );
    assert_approx!(leaf_split_y(&tree, p2), old_2_3, "2|3 border preserved");
    assert_approx!(leaf_split_y(&tree, p5), old_5_6, "5|6 border preserved");
}

#[test]
fn test_3x2_grid_resize_up_from_pane3_preserves_nested_borders() {
    let mut tree = build_3x2_grid();

    let p1 = tree
        .first_child(tree.first_child(tree.root_id()).unwrap())
        .unwrap();
    let p2 = tree.navigate(p1, Direction::Down).unwrap();
    let p3 = tree.navigate(p2, Direction::Down).unwrap();
    let p4 = tree.navigate(p1, Direction::Right).unwrap();
    let p5 = tree.navigate(p4, Direction::Down).unwrap();

    let old_1_2 = leaf_split_y(&tree, p1);
    let old_4_5 = leaf_split_y(&tree, p4);

    tree.resize(p3, Direction::Up, 5.0);

    assert_approx!(leaf_split_y(&tree, p2), 128.33334, "2|3 border moved up");
    assert_approx!(
        leaf_split_y(&tree, p5),
        leaf_split_y(&tree, p2),
        "5|6 border linked"
    );
    assert_approx!(leaf_split_y(&tree, p1), old_1_2, "1|2 border preserved");
    assert_approx!(leaf_split_y(&tree, p4), old_4_5, "4|5 border preserved");
}

// ---------------------------------------------------------------------------
// Keyboard-style resize: ancestor selected by leaf position
// ---------------------------------------------------------------------------

#[test]
fn test_2x3_keyboard_resize_right_from_pane2_resizes_inner_split() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p2 = tree.navigate(p1, Direction::Right).unwrap();
    let p5 = tree.navigate(p2, Direction::Down).unwrap();

    let old_1_2 = leaf_split_x(&tree, p1);
    let old_2_3 = leaf_split_x(&tree, p2);

    tree.resize(p2, Direction::Right, 10.0);

    assert_approx!(
        leaf_split_x(&tree, p2),
        old_2_3 + 10.0,
        "2|3 border moved right"
    );
    assert_approx!(leaf_split_x(&tree, p5), old_2_3 + 10.0, "5|6 border linked");
    assert_approx!(leaf_split_x(&tree, p1), old_1_2, "1|2 border preserved");
}

#[test]
fn test_2x3_keyboard_resize_left_from_pane2_resizes_outer_split() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p2 = tree.navigate(p1, Direction::Right).unwrap();
    let p4 = tree.navigate(p1, Direction::Down).unwrap();
    let p5 = tree.navigate(p4, Direction::Right).unwrap();

    let old_2_3 = leaf_split_x(&tree, p2);
    let old_5_6 = leaf_split_x(&tree, p5);

    tree.resize(p2, Direction::Left, 10.0);

    assert_approx!(leaf_split_x(&tree, p1), 90.0, "1|2 border moved left");
    assert_approx!(leaf_split_x(&tree, p4), 90.0, "4|5 border linked");
    assert_approx!(leaf_split_x(&tree, p2), old_2_3, "2|3 border preserved");
    assert_approx!(leaf_split_x(&tree, p5), old_5_6, "5|6 border preserved");
}

// ---------------------------------------------------------------------------
// Clamping: split ratios stay in [0.05, 0.95]
// ---------------------------------------------------------------------------

#[test]
fn test_resize_clamping_does_not_panic_or_corrupt() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    let right = tree.split(root, Split::Vertical);
    let left = tree.sibling(right).unwrap();

    tree.resize(left, Direction::Left, 1000.0);
    let r = tree.get_rect(left).unwrap();
    assert!(r.w >= 5.0, "left pane width clamped to minimum: {}", r.w);
    assert!(r.w <= 95.0, "left pane width: {}", r.w);

    tree.resize(left, Direction::Right, 1000.0);
    let r = tree.get_rect(left).unwrap();
    assert!(r.w >= 5.0, "width after grow back: {}", r.w);
}

#[test]
fn test_resize_clamping_preserves_linked_borders() {
    let mut tree = BspTree::new(0.0, 0.0, 200.0, 200.0);
    let root = tree.root_id();

    let bottom = tree.split(root, Split::Horizontal);
    let top = tree.sibling(bottom).unwrap();

    let tr = tree.split(top, Split::Vertical);
    let tl = tree.sibling(tr).unwrap();

    let br = tree.split(bottom, Split::Vertical);
    let bl = tree.sibling(br).unwrap();

    tree.resize(tl, Direction::Right, 1000.0);

    assert_approx!(
        leaf_width(&tree, tl),
        leaf_width(&tree, bl),
        "linked borders clamp together"
    );
}

// ---------------------------------------------------------------------------
// Simple linked-border: two vertical splits in separate containers
// ---------------------------------------------------------------------------

#[test]
fn test_linked_border_simple_vertical() {
    let mut tree = BspTree::new(0.0, 0.0, 200.0, 200.0);
    let root = tree.root_id();

    let bottom = tree.split(root, Split::Horizontal);
    let top = tree.sibling(bottom).unwrap();

    let tr = tree.split(top, Split::Vertical);
    let tl = tree.sibling(tr).unwrap();

    let br = tree.split(bottom, Split::Vertical);
    let bl = tree.sibling(br).unwrap();

    tree.resize(tl, Direction::Right, 20.0);

    assert_approx!(leaf_width(&tree, tl), 120.0, "top-left grew");
    assert_approx!(leaf_width(&tree, bl), 120.0, "bottom-left grew (linked)");
    assert_approx!(leaf_start_x(&tree, tr), 120.0, "top-right start");
    assert_approx!(leaf_start_x(&tree, br), 120.0, "bottom-right start");
}

// ---------------------------------------------------------------------------
// Two rows: linked borders
// ---------------------------------------------------------------------------

#[test]
fn test_2x2_linked_borders() {
    let mut tree = build_2x2_grid();
    let root = tree.root_id();

    let top = tree.first_child(root).unwrap();
    let bottom = tree.second_child(root).unwrap();

    let top_left = tree.first_child(top).unwrap();
    let bottom_left = tree.first_child(bottom).unwrap();

    tree.resize(top_left, Direction::Right, 20.0);

    assert_approx!(
        leaf_width(&tree, bottom_left),
        leaf_width(&tree, top_left),
        "bottom left width linked to top left"
    );
}

// ---------------------------------------------------------------------------
// Nested linked borders: the core bug scenario
// ---------------------------------------------------------------------------

#[test]
fn test_nested_within_linker_bug() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p4 = tree.navigate(p1, Direction::Down).unwrap();
    let p5 = tree.navigate(p4, Direction::Right).unwrap();
    let p6 = tree.navigate(p5, Direction::Right).unwrap();

    let old_5_6 = leaf_split_x(&tree, p5);
    let old_x_6 = leaf_start_x(&tree, p6);

    tree.resize(p1, Direction::Right, 10.0);

    assert_approx!(
        leaf_split_x(&tree, p5),
        old_5_6,
        "5|6 border should not drift"
    );
    assert_approx!(
        leaf_start_x(&tree, p6),
        old_x_6,
        "pane 6 start should not drift"
    );
}

// ---------------------------------------------------------------------------
// Resize with leaf that has no valid ancestor (edge case)
// ---------------------------------------------------------------------------

#[test]
fn test_resize_single_pane_noop() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();
    assert!(!tree.resize(root, Direction::Right, 10.0));
    assert!(!tree.resize(root, Direction::Left, 10.0));
}

// ---------------------------------------------------------------------------
// Keyboard resize on non-leading leaf picks correct ancestor
// ---------------------------------------------------------------------------

#[test]
fn test_resize_from_middle_leaf_right_picks_inner_ancestor() {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 100.0);
    let root = tree.root_id();

    let b_and_c = tree.split(root, Split::Vertical);
    let a = tree.sibling(b_and_c).unwrap();
    let c = tree.split(b_and_c, Split::Vertical);
    let b = tree.sibling(c).unwrap();

    let old_a_b = leaf_split_x(&tree, a);
    let old_b_c = leaf_split_x(&tree, b);

    tree.resize(b, Direction::Right, 20.0);

    assert_approx!(
        leaf_split_x(&tree, a),
        old_a_b,
        "a|b outer border untouched"
    );
    assert_approx!(
        leaf_split_x(&tree, b),
        old_b_c + 20.0,
        "b|c inner border moved right"
    );
}

#[test]
fn test_resize_from_middle_leaf_left_picks_outer_ancestor() {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 100.0);
    let root = tree.root_id();

    let b_and_c = tree.split(root, Split::Vertical);
    let a = tree.sibling(b_and_c).unwrap();
    let c = tree.split(b_and_c, Split::Vertical);
    let b = tree.sibling(c).unwrap();

    let old_b_c = leaf_split_x(&tree, b);

    tree.resize(b, Direction::Left, 10.0);

    assert_approx!(leaf_split_x(&tree, a), 140.0, "a|b border moved left");
    assert_approx!(
        leaf_split_x(&tree, b),
        old_b_c,
        "b|c inner border preserved"
    );
}

// ---------------------------------------------------------------------------
// Multiple resize operations back and forth on complex grid
// ---------------------------------------------------------------------------

#[test]
fn test_2x3_multiple_resizes_preserve_nested_positions() {
    let mut tree = build_2x3_grid();
    let root = tree.root_id();

    let p1 = tree.first_child(tree.first_child(root).unwrap()).unwrap();
    let p2 = tree.navigate(p1, Direction::Right).unwrap();
    let p4 = tree.navigate(p1, Direction::Down).unwrap();
    let p5 = tree.navigate(p4, Direction::Right).unwrap();

    let original_2_3 = leaf_split_x(&tree, p2);
    let original_5_6 = leaf_split_x(&tree, p5);

    tree.resize(p1, Direction::Right, 10.0);
    assert_approx!(
        leaf_split_x(&tree, p2),
        original_2_3,
        "first resize: 2|3 preserved"
    );
    assert_approx!(
        leaf_split_x(&tree, p5),
        original_5_6,
        "first resize: 5|6 preserved"
    );

    tree.resize(p1, Direction::Left, 5.0);
    assert_approx!(
        leaf_split_x(&tree, p2),
        original_2_3,
        "second resize: 2|3 preserved"
    );
    assert_approx!(
        leaf_split_x(&tree, p5),
        original_5_6,
        "second resize: 5|6 preserved"
    );

    tree.resize(p1, Direction::Right, 15.0);
    assert_approx!(
        leaf_split_x(&tree, p2),
        original_2_3,
        "third resize: 2|3 preserved"
    );
    assert_approx!(
        leaf_split_x(&tree, p5),
        original_5_6,
        "third resize: 5|6 preserved"
    );
}
