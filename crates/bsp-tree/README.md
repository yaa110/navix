# Zepix BSP Tree

A Binary Space Partitioning (BSP) tree implementation designed for pane management. It supports splitting nodes, navigating between neighbors, and batched updates.

## Features

- **Flexible Splitting**: Split nodes horizontally or vertically with adjustable ratios.
- **Navigation**: Move between adjacent nodes (Up, Down, Left, Right).
- **Batching**: Group multiple operations to minimize layout recomputations.
- **Adjacency Tracking**: Efficiently tracks neighbor relationships for navigation.

## Getting Started

```rust
use zepix_bsp_tree::{BspTree, Split, Direction};

let mut tree = BspTree::new(0.0, 0.0, 1920.0, 1080.0);
let root = tree.root();

// Split the root node vertically
let new_node = tree.split(root, Split::Vertical);

// Navigate to the neighbor
if let Some(neighbor) = tree.navigate(root, Direction::Right) {
    println!("Found neighbor: {:?}", neighbor);
}
```
