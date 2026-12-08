use crate::{BspTree, Split};

#[test]
fn test_new_tree() {
    let tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    assert_eq!(tree.leaf_count(), 1);
    let root_id = tree.root_id();
    assert!(tree.is_leaf(root_id));
    let rect = tree.get_rect(root_id).unwrap();
    assert_eq!(rect.w, 100.0);
    assert_eq!(rect.h, 100.0);
}

#[test]
fn test_split_root() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root_id = tree.root_id();

    // Vertical split (left/right)
    let second_id = tree.split(root_id, Split::Vertical);
    assert_eq!(tree.leaf_count(), 2);
    assert!(!tree.is_leaf(root_id));

    let first_id = tree.first_child(root_id).unwrap();
    assert_eq!(second_id, tree.second_child(root_id).unwrap());

    let r1 = tree.get_rect(first_id).unwrap();
    let r2 = tree.get_rect(second_id).unwrap();

    assert_eq!(r1.w, 50.0);
    assert_eq!(r2.w, 50.0);
    assert_eq!(r1.h, 100.0);
    assert_eq!(r2.h, 100.0);
    assert_eq!(r2.x, 50.0);
}

#[test]
fn test_delete_node() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root_id = tree.root_id();
    let second_id = tree.split(root_id, Split::Vertical);

    assert_eq!(tree.leaf_count(), 2);

    let merged_id = tree.delete(second_id).unwrap();
    assert_eq!(tree.leaf_count(), 1);
    assert_eq!(merged_id, tree.root_id());
    assert!(tree.is_leaf(merged_id));

    let rect = tree.get_rect(merged_id).unwrap();
    assert_eq!(rect.w, 100.0);
}

#[test]
fn test_complex_split() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();

    // Split root vertically -> [A, B]
    let b = tree.split(root, Split::Vertical);
    let a = tree.sibling(b).unwrap();

    // Split A horizontally -> [[A1, A2], B]
    let a2 = tree.split(a, Split::Horizontal);
    let a1 = tree.sibling(a2).unwrap();

    assert_eq!(tree.leaf_count(), 3);
    assert!(tree.is_leaf(a1));
    assert!(tree.is_leaf(a2));
    assert!(tree.is_leaf(b));

    let r_a1 = tree.get_rect(a1).unwrap();
    let r_a2 = tree.get_rect(a2).unwrap();
    let r_b = tree.get_rect(b).unwrap();

    assert_eq!(r_a1.w, 50.0);
    assert_eq!(r_a1.h, 50.0);
    assert_eq!(r_a2.y, 50.0);
    assert_eq!(r_b.x, 50.0);
}

#[test]
fn test_split_on_internal_node_is_noop() {
    let mut tree = BspTree::new(0.0, 0.0, 100.0, 100.0);
    let root = tree.root_id();
    let _b = tree.split(root, Split::Vertical);
    assert_eq!(tree.leaf_count(), 2);
    // Attempting to split the internal root node must not corrupt or orphan nodes.
    let res = tree.split(root, Split::Horizontal);
    assert_eq!(res, root);
    assert_eq!(tree.leaf_count(), 2);
}
