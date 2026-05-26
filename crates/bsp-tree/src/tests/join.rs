use crate::{BspTree, Direction, NodeId, Split};

fn leaf_split_x(tree: &BspTree, leaf: NodeId) -> f32 {
    let r = tree.get_rect(leaf).unwrap();
    r.x + r.w
}

fn leaf_split_y(tree: &BspTree, leaf: NodeId) -> f32 {
    let r = tree.get_rect(leaf).unwrap();
    r.y + r.h
}

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

macro_rules! assert_approx {
    ($a:expr, $b:expr, $msg:expr) => {
        assert!(approx_eq($a, $b), "{} — expected ~{}, got {}", $msg, $b, $a);
    };
}

fn build_3row_aligned() -> (BspTree, [NodeId; 6]) {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 300.0);
    let root = tree.root_id();

    let bottom_group = tree.split(root, Split::Horizontal);
    let top_row = tree.sibling(bottom_group).unwrap();

    let top_r = tree.split(top_row, Split::Vertical);
    let top_l = tree.sibling(top_r).unwrap();

    let middle_row = tree.split(bottom_group, Split::Horizontal);
    let bottom_row = tree.sibling(middle_row).unwrap();

    let middle_r = tree.split(middle_row, Split::Vertical);
    let middle_l = tree.sibling(middle_r).unwrap();

    let bottom_r = tree.split(bottom_row, Split::Vertical);
    let bottom_l = tree.sibling(bottom_r).unwrap();

    tree.equalize(false);
    (tree, [top_l, top_r, middle_l, middle_r, bottom_l, bottom_r])
}

#[test]
fn test_3row_aligned_all_borders_linked_on_resize_right() {
    let (mut tree, leaves) = build_3row_aligned();
    let [top_l, _top_r, middle_l, _middle_r, bottom_l, _bottom_r] = leaves;

    let old_top_x = leaf_split_x(&tree, top_l);
    let old_middle_x = leaf_split_x(&tree, middle_l);
    let old_bottom_x = leaf_split_x(&tree, bottom_l);
    assert_approx!(old_top_x, old_middle_x, "all borders aligned initially");
    assert_approx!(old_middle_x, old_bottom_x, "all borders aligned initially");

    tree.resize(middle_l, Direction::Right, 20.0);

    let new_top_x = leaf_split_x(&tree, top_l);
    let new_middle_x = leaf_split_x(&tree, middle_l);
    let new_bottom_x = leaf_split_x(&tree, bottom_l);

    assert_approx!(new_top_x, new_middle_x, "top linked to middle");
    assert_approx!(new_middle_x, new_bottom_x, "middle linked to bottom");
    assert!(new_top_x > old_top_x + 1.0, "all 3 borders moved right");
}

#[test]
fn test_3row_aligned_all_borders_linked_on_resize_left() {
    let (mut tree, leaves) = build_3row_aligned();
    let [top_l, _top_r, _middle_l, _middle_r, bottom_l, _bottom_r] = leaves;

    let old_top_x = leaf_split_x(&tree, top_l);

    tree.resize(bottom_l, Direction::Left, 20.0);

    let new_top_x = leaf_split_x(&tree, top_l);
    let new_bottom_x = leaf_split_x(&tree, bottom_l);

    assert_approx!(new_top_x, new_bottom_x, "all borders remain aligned");
    assert!(new_top_x < old_top_x - 1.0, "borders moved left");
}

#[test]
fn test_3row_aligned_resize_from_top_linked_to_middle_and_bottom() {
    let (mut tree, leaves) = build_3row_aligned();
    let [top_l, _top_r, middle_l, _middle_r, bottom_l, _bottom_r] = leaves;

    tree.resize(top_l, Direction::Right, 15.0);

    let new_top_x = leaf_split_x(&tree, top_l);
    let new_middle_x = leaf_split_x(&tree, middle_l);
    let new_bottom_x = leaf_split_x(&tree, bottom_l);

    assert_approx!(
        new_top_x,
        new_middle_x,
        "dragging top border links to middle"
    );
    assert_approx!(new_middle_x, new_bottom_x, "middle linked to bottom");
}

#[test]
fn test_4row_aligned_borders_all_linked() {
    let mut tree = BspTree::new(0.0, 0.0, 400.0, 400.0);
    let root = tree.root_id();

    let lower_half = tree.split(root, Split::Horizontal);
    let upper_half = tree.sibling(lower_half).unwrap();

    let upper_bottom = tree.split(upper_half, Split::Horizontal);
    let upper_top = tree.sibling(upper_bottom).unwrap();

    let lower_bottom = tree.split(lower_half, Split::Horizontal);
    let lower_top = tree.sibling(lower_bottom).unwrap();

    let r1r = tree.split(upper_top, Split::Vertical);
    let r1l = tree.sibling(r1r).unwrap();

    let r2r = tree.split(upper_bottom, Split::Vertical);
    let r2l = tree.sibling(r2r).unwrap();

    let r3r = tree.split(lower_top, Split::Vertical);
    let r3l = tree.sibling(r3r).unwrap();

    let r4r = tree.split(lower_bottom, Split::Vertical);
    let r4l = tree.sibling(r4r).unwrap();

    tree.equalize(false);

    let x1 = leaf_split_x(&tree, r1l);
    let x2 = leaf_split_x(&tree, r2l);
    let x3 = leaf_split_x(&tree, r3l);
    let x4 = leaf_split_x(&tree, r4l);
    assert_approx!(x1, x2, "all 4 rows initially aligned");
    assert_approx!(x2, x3, "all 4 rows initially aligned");
    assert_approx!(x3, x4, "all 4 rows initially aligned");

    tree.resize(r2l, Direction::Right, 30.0);

    let nx1 = leaf_split_x(&tree, r1l);
    let nx2 = leaf_split_x(&tree, r2l);
    let nx3 = leaf_split_x(&tree, r3l);
    let nx4 = leaf_split_x(&tree, r4l);
    assert_approx!(nx1, nx2, "row 1 linked to row 2");
    assert_approx!(nx2, nx3, "row 2 linked to row 3");
    assert_approx!(nx3, nx4, "row 3 linked to row 4");
}

#[test]
fn test_disjoint_borders_not_linked() {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 300.0);
    let root = tree.root_id();

    let bottom_group = tree.split(root, Split::Horizontal);
    let top_row = tree.sibling(bottom_group).unwrap();

    let top_r = tree.split(top_row, Split::Vertical);
    let top_l = tree.sibling(top_r).unwrap();

    let bottom_row = tree.split(bottom_group, Split::Horizontal);
    let middle_unsplit = tree.sibling(bottom_row).unwrap();

    let bottom_r = tree.split(bottom_row, Split::Vertical);
    let bottom_l = tree.sibling(bottom_r).unwrap();

    tree.equalize(false);

    assert!(tree.is_leaf(middle_unsplit), "middle should be unsplit");

    let old_top_x = leaf_split_x(&tree, top_l);
    let old_bottom_x = leaf_split_x(&tree, bottom_l);

    tree.resize(top_l, Direction::Right, 20.0);

    let new_top_x = leaf_split_x(&tree, top_l);
    let new_bottom_x = leaf_split_x(&tree, bottom_l);

    assert!(new_top_x > old_top_x + 1.0, "top border should have moved");
    assert_approx!(
        new_bottom_x,
        old_bottom_x,
        "bottom border should NOT move when disjoint"
    );
}

#[test]
fn test_disjoint_borders_not_linked_reverse() {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 300.0);
    let root = tree.root_id();

    let bottom_group = tree.split(root, Split::Horizontal);
    let top_row = tree.sibling(bottom_group).unwrap();

    let top_r = tree.split(top_row, Split::Vertical);
    let top_l = tree.sibling(top_r).unwrap();

    let bottom_row = tree.split(bottom_group, Split::Horizontal);
    let _middle_unsplit = tree.sibling(bottom_row).unwrap();

    let bottom_r = tree.split(bottom_row, Split::Vertical);
    let bottom_l = tree.sibling(bottom_r).unwrap();

    tree.equalize(false);

    let old_top_x = leaf_split_x(&tree, top_l);
    let old_bottom_x = leaf_split_x(&tree, bottom_l);

    tree.resize(bottom_l, Direction::Right, 20.0);

    let new_top_x = leaf_split_x(&tree, top_l);
    let new_bottom_x = leaf_split_x(&tree, bottom_l);

    assert!(
        new_bottom_x > old_bottom_x + 1.0,
        "bottom border should have moved"
    );
    assert_approx!(
        new_top_x,
        old_top_x,
        "top border should NOT move when disjoint"
    );
}

#[test]
fn test_2row_aligned_still_works() {
    let mut tree = BspTree::new(0.0, 0.0, 300.0, 200.0);
    let root = tree.root_id();

    let bottom = tree.split(root, Split::Horizontal);
    let top = tree.sibling(bottom).unwrap();

    let top_r = tree.split(top, Split::Vertical);
    let top_l = tree.sibling(top_r).unwrap();

    let bottom_r = tree.split(bottom, Split::Vertical);
    let bottom_l = tree.sibling(bottom_r).unwrap();

    tree.resize(top_l, Direction::Right, 15.0);

    let new_top_x = leaf_split_x(&tree, top_l);
    let new_bottom_x = leaf_split_x(&tree, bottom_l);

    assert_approx!(new_top_x, new_bottom_x, "2-row borders still linked");
}

#[test]
fn test_nested_borders_preserved_with_transitive_linking() {
    let mut tree = BspTree::new(0.0, 0.0, 600.0, 300.0);
    let root = tree.root_id();

    let bottom_group = tree.split(root, Split::Horizontal);
    let top_row = tree.sibling(bottom_group).unwrap();

    let middle_row = tree.split(bottom_group, Split::Horizontal);
    let bottom_row = tree.sibling(middle_row).unwrap();

    let top_r = tree.split(top_row, Split::Vertical);
    let top_l = tree.sibling(top_r).unwrap();

    let middle_r = tree.split(middle_row, Split::Vertical);
    let _middle_l = tree.sibling(middle_r).unwrap();

    let bottom_r = tree.split(bottom_row, Split::Vertical);
    let _bottom_l = tree.sibling(bottom_r).unwrap();

    let top_rr = tree.split(top_r, Split::Vertical);
    let _top_rl = tree.sibling(top_rr).unwrap();

    let middle_rr = tree.split(middle_r, Split::Vertical);
    let _middle_rl = tree.sibling(middle_rr).unwrap();

    tree.equalize(false);

    let old_nested_top = leaf_split_x(&tree, top_rr);
    let old_nested_middle = leaf_split_x(&tree, middle_rr);

    tree.resize(top_l, Direction::Right, 15.0);

    assert_approx!(
        leaf_split_x(&tree, top_rr),
        old_nested_top,
        "nested border in top row preserved"
    );
    assert_approx!(
        leaf_split_x(&tree, middle_rr),
        old_nested_middle,
        "nested border in middle row preserved"
    );
}

#[test]
fn test_horizontal_borders_transitive_linking_3col() {
    let mut tree = BspTree::new(0.0, 0.0, 600.0, 400.0);
    let root = tree.root_id();

    let right_group = tree.split(root, Split::Vertical);
    let left_group = tree.sibling(right_group).unwrap();

    let left_top_b = tree.split(left_group, Split::Horizontal);
    let left_top_t = tree.sibling(left_top_b).unwrap();

    let right_top_b = tree.split(right_group, Split::Horizontal);
    let right_top_t = tree.sibling(right_top_b).unwrap();

    let left_mid_b = tree.split(left_top_t, Split::Horizontal);
    let left_mid_t = tree.sibling(left_mid_b).unwrap();

    let right_mid_b = tree.split(right_top_t, Split::Horizontal);
    let right_mid_t = tree.sibling(right_mid_b).unwrap();

    let left_bot_b = tree.split(left_top_b, Split::Horizontal);
    let _left_bot_t = tree.sibling(left_bot_b).unwrap();

    let right_bot_b = tree.split(right_top_b, Split::Horizontal);
    let _right_bot_t = tree.sibling(right_bot_b).unwrap();

    tree.equalize(false);

    let old_right_mid_y = leaf_split_y(&tree, right_mid_t);

    tree.resize(left_mid_t, Direction::Down, 25.0);

    let new_right_mid_y = leaf_split_y(&tree, right_mid_t);
    assert!(
        new_right_mid_y > old_right_mid_y + 1.0,
        "right column's horizontal border should have moved with left"
    );
}

#[test]
fn test_horizontal_3row_borders_linked() {
    let mut tree = BspTree::new(0.0, 0.0, 400.0, 400.0);
    let root = tree.root_id();

    let right_group = tree.split(root, Split::Vertical);
    let left_group = tree.sibling(right_group).unwrap();

    let left_bottom = tree.split(left_group, Split::Horizontal);
    let left_top = tree.sibling(left_bottom).unwrap();

    let left_mid_b = tree.split(left_bottom, Split::Horizontal);
    let _left_mid_t = tree.sibling(left_mid_b).unwrap();

    let right_bottom = tree.split(right_group, Split::Horizontal);
    let right_top = tree.sibling(right_bottom).unwrap();

    let right_mid_b = tree.split(right_bottom, Split::Horizontal);
    let _right_mid_t = tree.sibling(right_mid_b).unwrap();

    tree.equalize(false);

    let old_left_top_y = leaf_split_y(&tree, left_top);
    let old_right_top_y = leaf_split_y(&tree, right_top);
    assert_approx!(
        old_left_top_y,
        old_right_top_y,
        "h-borders aligned initially"
    );

    tree.resize(left_top, Direction::Down, 20.0);

    let new_left_top_y = leaf_split_y(&tree, left_top);
    let new_right_top_y = leaf_split_y(&tree, right_top);
    assert_approx!(
        new_left_top_y,
        new_right_top_y,
        "h-borders linked across columns"
    );
}

#[test]
fn test_blocked_by_leaf_between_siblings() {
    let mut tree = BspTree::new(0.0, 0.0, 400.0, 400.0);
    let root = tree.root_id();

    let bottom_half = tree.split(root, Split::Horizontal);
    let top_row = tree.sibling(bottom_half).unwrap();

    let top_r = tree.split(top_row, Split::Vertical);
    let top_l = tree.sibling(top_r).unwrap();

    let rest = tree.split(bottom_half, Split::Horizontal);
    let middle_unsplit = tree.sibling(rest).unwrap();

    let bottom_row = tree.split(rest, Split::Horizontal);
    let _bottom_v_r = tree.split(bottom_row, Split::Vertical);

    tree.equalize(false);

    let bot_l = tree.first_child(bottom_row).unwrap();

    assert!(tree.is_leaf(middle_unsplit));

    let old_top_x = leaf_split_x(&tree, top_l);
    let old_bot_x = leaf_split_x(&tree, bot_l);

    tree.resize(top_l, Direction::Right, 20.0);

    assert!(
        (leaf_split_x(&tree, top_l) - old_top_x).abs() > 10.0,
        "top moved"
    );
    assert_approx!(
        leaf_split_x(&tree, bot_l),
        old_bot_x,
        "bottom should NOT move"
    );
}

#[test]
fn test_fully_connected_3row_aligned_no_gaps() {
    let (mut tree, leaves) = build_3row_aligned();
    let [top_l, _top_r, middle_l, _middle_r, bottom_l, _bottom_r] = leaves;

    tree.resize(top_l, Direction::Right, 25.0);

    assert_approx!(
        leaf_split_x(&tree, top_l),
        leaf_split_x(&tree, middle_l),
        "3 rows linked top to middle"
    );
    assert_approx!(
        leaf_split_x(&tree, middle_l),
        leaf_split_x(&tree, bottom_l),
        "3 rows linked middle to bottom"
    );
}

#[test]
fn test_gap_in_column_prevents_linking() {
    let mut tree = BspTree::new(0.0, 0.0, 500.0, 500.0);
    let root = tree.root_id();

    let rest = tree.split(root, Split::Horizontal);
    let row1 = tree.sibling(rest).unwrap();

    let rest2 = tree.split(rest, Split::Horizontal);
    let row2 = tree.sibling(rest2).unwrap();

    let rest3 = tree.split(rest2, Split::Horizontal);
    let row3 = tree.sibling(rest3).unwrap();

    let row4 = tree.split(rest3, Split::Horizontal);

    let r1r = tree.split(row1, Split::Vertical);
    let r1l = tree.sibling(r1r).unwrap();
    let r3r = tree.split(row3, Split::Vertical);
    let r3l = tree.sibling(r3r).unwrap();
    tree.split(row2, Split::Vertical);
    let r4r = tree.split(row4, Split::Vertical);
    let r4l = tree.sibling(r4r).unwrap();

    tree.equalize(false);

    let old_r4 = leaf_split_x(&tree, r4l);

    tree.resize(r1l, Direction::Right, 30.0);

    assert_approx!(
        leaf_split_x(&tree, r1l),
        leaf_split_x(&tree, r3l),
        "rows 1-3 linked (no gap)"
    );
    assert_approx!(
        leaf_split_x(&tree, r4l),
        old_r4,
        "row 4 NOT linked — blocked by unsplit leaf in H(rest3)"
    );
}
