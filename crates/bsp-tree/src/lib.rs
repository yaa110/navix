//! A Binary Space Partitioning (BSP) tree for window and pane management.
//!
//! This crate provides a tree structure that recursively divides space into
//! rectangular regions. It is specifically designed for terminal multiplexers
//! or window managers where panes are created by splitting existing ones.
//!
//! # Architecture
//!
//! The tree consists of nodes that are either leaves (containing a layout region)
//! or internal nodes (defining a split).
//!
//! - **Recursive Splitting**: Any leaf node can be split horizontally or vertically,
//!   automatically calculating the dimensions of the resulting children.
//! - **Neighbor Navigation**: The tree maintains adjacency information, allowing
//!   for efficient focus movement (Up, Down, Left, Right) between panes.
//! - **Batched Updates**: Multiple operations can be grouped to defer expensive
//!   coordinate recomputations until the batch is finalized.

mod node;
mod rect;
mod tree;
mod types;

pub use self::node::*;
pub use self::rect::*;
pub use self::tree::*;
pub use self::types::*;

#[cfg(test)]
mod tests {
    mod basic;
    mod batch;
    mod join;
    mod layout;
    mod navigation;
    mod resize;
}
