use crate::{Rect, Split};

/// Unique identifier for a node in the BSP tree.
pub type NodeId = u64;

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) parent: Option<NodeId>,
    pub(crate) split: Option<Split>,
    pub(crate) first: Option<NodeId>,
    pub(crate) second: Option<NodeId>,
    pub(crate) split_ratio: f32,
    pub(crate) rect: Rect,
    pub(crate) leaf_count: usize,
}
