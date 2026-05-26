use crate::{BspTree, Split};

#[test]
fn test_batch_deferred_recompute() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    tree.begin_batch();

    // Multiple operations
    let b = tree.split(root, Split::Vertical);
    let a = tree.sibling(b).unwrap();
    let a2 = tree.split(a, Split::Horizontal);

    // Ratios are default 0.5, but rects shouldn't be fully correct until batch ends?
    // Actually, mark_dirty calls recompute_rects immediately if batch_depth == 0.
    // Inside batch, it just sets dirty_subtree.

    // Check if a2 rect is still zeroed or old
    let r_a2 = tree.get_rect(a2).unwrap();
    // In our implementation, alloc_node initializes with the rect of the split node.
    // So it might have the root's rect initially.
    assert_eq!(r_a2.w, 100.0);

    tree.end_batch();

    // Now it should be recomputed
    let r_a2_after = tree.get_rect(a2).unwrap();
    assert_eq!(r_a2_after.w, 50.0);
    assert_eq!(r_a2_after.h, 50.0);
}
