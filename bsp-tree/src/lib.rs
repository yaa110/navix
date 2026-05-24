use rustc_hash::FxHashMap;

pub type NodeId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone)]
struct Node {
    parent: Option<NodeId>,
    split: Option<Split>,
    first: Option<NodeId>,
    second: Option<NodeId>,
    split_ratio: f32,
    rect: Rect,
    leaf_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone)]
pub struct BspTree {
    nodes: FxHashMap<NodeId, Node>,
    next_id: NodeId,
    root: NodeId,
    adjacency: FxHashMap<NodeId, [Option<NodeId>; 4]>,
    adjacency_dirty: bool,
    batch_depth: u32,
    dirty_subtree: Option<NodeId>,
}

impl Direction {
    fn index(self) -> usize {
        match self {
            Direction::Up => 0,
            Direction::Down => 1,
            Direction::Left => 2,
            Direction::Right => 3,
        }
    }
}

impl Rect {
    fn contains_point(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

impl BspTree {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        let mut tree = BspTree {
            nodes: FxHashMap::default(),
            next_id: 0,
            root: 0,
            adjacency: FxHashMap::default(),
            adjacency_dirty: true,
            batch_depth: 0,
            dirty_subtree: None,
        };
        let id = tree.alloc_node(Rect { x, y, w, h });
        tree.root = id;
        tree
    }

    // Begin a batch to recompute rects only once for multiple operations.
    pub fn begin_batch(&mut self) {
        self.batch_depth += 1;
    }

    pub fn end_batch(&mut self) {
        self.batch_depth = self.batch_depth.saturating_sub(1);
        if self.batch_depth == 0 {
            if let Some(subtree) = self.dirty_subtree.take() {
                let recompute_root = if subtree == self.root || self.is_ancestor(self.root, subtree)
                {
                    self.root
                } else {
                    subtree
                };
                self.recompute_rects(recompute_root);
            }
            self.invalidate_adjacency();
        }
    }

    pub fn navigate(&mut self, from_id: NodeId, direction: Direction) -> Option<NodeId> {
        self.ensure_adjacency();
        self.adjacency
            .get(&from_id)
            .and_then(|neighbors| neighbors[direction.index()])
    }

    pub fn split(&mut self, id: NodeId, split: Split) -> NodeId {
        let rect = self.nodes.get(&id).map(|n| n.rect).unwrap_or_else(|| Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        });

        let first_id = self.alloc_node(rect);
        let second_id = self.alloc_node(rect);

        if let Some(node) = self.nodes.get_mut(&id) {
            node.split = Some(split);
            node.first = Some(first_id);
            node.second = Some(second_id);
            node.split_ratio = 0.5;
            node.leaf_count = 2;
        }
        if let Some(n) = self.nodes.get_mut(&first_id) {
            n.parent = Some(id);
        }
        if let Some(n) = self.nodes.get_mut(&second_id) {
            n.parent = Some(id);
        }

        self.update_leaf_count_to_root(id);
        self.mark_dirty(id);
        second_id
    }

    pub fn delete(&mut self, id: NodeId) -> Option<u64> {
        if id == self.root {
            return None;
        }
        if !self.is_leaf(id) {
            return None;
        }
        let parent_id = match self.nodes.get(&id).and_then(|n| n.parent) {
            Some(p) => p,
            None => return None,
        };
        let sibling_id = {
            let parent = match self.nodes.get(&parent_id) {
                Some(p) => p,
                None => return None,
            };
            match (parent.first, parent.second) {
                (Some(f), Some(s)) => {
                    if f == id {
                        s
                    } else if s == id {
                        f
                    } else {
                        return None;
                    }
                }
                _ => return None,
            }
        };
        let grandparent_id = self.nodes.get(&parent_id).and_then(|n| n.parent);
        let parent_rect = self.nodes.get(&parent_id).unwrap().rect;

        self.nodes.remove(&id);
        self.nodes.remove(&parent_id);

        if let Some(gp) = grandparent_id {
            if let Some(gp_node) = self.nodes.get_mut(&gp) {
                if gp_node.first == Some(parent_id) {
                    gp_node.first = Some(sibling_id);
                } else {
                    gp_node.second = Some(sibling_id);
                }
            }
        } else {
            self.root = sibling_id;
        }

        if let Some(sib) = self.nodes.get_mut(&sibling_id) {
            sib.parent = grandparent_id;
            if grandparent_id.is_none() {
                sib.rect = parent_rect;
            }
        }

        if let Some(gp) = grandparent_id {
            self.update_leaf_count_to_root(gp);
        }
        let recompute_from = grandparent_id.unwrap_or(sibling_id);
        self.mark_dirty(recompute_from);
        self.first_leaf(sibling_id)
    }

    pub fn resize(&mut self, id: NodeId, direction: Direction, delta: f32) -> bool {
        if !self.is_leaf(id) {
            return false;
        }

        let ancestor = match self.find_resize_ancestor(id, direction) {
            Some(a) => a,
            None => return false,
        };

        let (split_type, split_coord) = {
            let node = self.nodes.get(&ancestor).unwrap();
            let split_type = node.split.unwrap();
            let split_coord = if split_type == Split::Vertical {
                node.rect.x + node.rect.w * node.split_ratio
            } else {
                node.rect.y + node.rect.h * node.split_ratio
            };
            (split_type, split_coord)
        };

        let delta_px = match direction {
            Direction::Right | Direction::Down => delta,
            Direction::Left | Direction::Up => -delta,
        };

        let target_coord = split_coord + delta_px;
        let mut updated = false;

        let all_ids: Vec<NodeId> = self.nodes.keys().copied().collect();
        let ancestor_opposite = self.first_opposite_ancestor(ancestor, split_type);

        // Save old absolute positions of nested same-type splits that are not
        // co-located with the ancestor. When the ancestor's ratio changes,
        // descendant rects scale proportionally, shifting their split positions.
        // We preserve those positions by adjusting the descendants' ratios.
        let mut nested_old_positions: Vec<(NodeId, f32)> = Vec::new();
        for &k in &all_ids {
            if k == ancestor {
                continue;
            }
            let node = self.nodes.get(&k).unwrap();
            if node.split == Some(split_type) {
                let old_pos = if split_type == Split::Vertical {
                    node.rect.x + node.rect.w * node.split_ratio
                } else {
                    node.rect.y + node.rect.h * node.split_ratio
                };
                if (old_pos - split_coord).abs() >= 1.0 && self.is_ancestor(ancestor, k) {
                    nested_old_positions.push((k, old_pos));
                }
            }
        }

        for k in all_ids {
            let node = self.nodes.get(&k).unwrap();
            if node.split == Some(split_type) {
                let node_dim = if split_type == Split::Vertical {
                    node.rect.w
                } else {
                    node.rect.h
                };
                let start = if split_type == Split::Vertical {
                    node.rect.x
                } else {
                    node.rect.y
                };
                let node_coord = start + node_dim * node.split_ratio;

                if (node_coord - split_coord).abs() < 1.0
                    && self.first_opposite_ancestor(k, split_type) == ancestor_opposite
                {
                    let new_ratio = (target_coord - start) / node_dim;
                    let clamped = new_ratio.clamp(0.05, 0.95);
                    self.nodes.get_mut(&k).unwrap().split_ratio = clamped;
                    updated = true;
                }
            }
        }

        if updated {
            // Recompute rects so nested nodes get their new (shifted) rects.
            self.recompute_rects(self.root);

            // Restore old absolute positions of nested splits by adjusting
            // their ratios to compensate for the ancestor's resize.
            // Process by depth (top-down) so parent adjustments precede children.
            nested_old_positions.sort_by_key(|&(id, _)| self.depth(id));

            for (nid, old_pos) in nested_old_positions {
                let node = self.nodes.get(&nid).unwrap();
                let start = if split_type == Split::Vertical {
                    node.rect.x
                } else {
                    node.rect.y
                };
                let dim = if split_type == Split::Vertical {
                    node.rect.w
                } else {
                    node.rect.h
                };
                if dim > 0.0 {
                    let new_ratio = ((old_pos - start) / dim).clamp(0.05, 0.95);
                    self.nodes.get_mut(&nid).unwrap().split_ratio = new_ratio;
                    self.recompute_rects(nid);
                }
            }

            self.adjacency_dirty = true;
        }
        updated
    }

    fn depth(&self, id: NodeId) -> u32 {
        let mut d = 0;
        let mut cur = id;
        while let Some(p) = self.nodes.get(&cur).and_then(|n| n.parent) {
            d += 1;
            cur = p;
        }
        d
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, Rect)> {
        self.nodes.iter().filter_map(|(id, node)| {
            if node.first.is_none() {
                Some((*id, node.rect))
            } else {
                None
            }
        })
    }

    pub fn iter_internal_nodes(&self) -> impl Iterator<Item = (NodeId, Split, Rect, f32)> + '_ {
        self.nodes.iter().filter_map(|(id, node)| {
            let split = node.split?;
            Some((*id, split, node.rect, node.split_ratio))
        })
    }

    pub fn swap(&mut self, id: NodeId, direction: Direction) -> Option<NodeId> {
        let target = match self.navigate_uncached(id, direction) {
            Some(t) => t,
            None => return None,
        };

        let parent_a = match self.nodes.get(&id).and_then(|n| n.parent) {
            Some(p) => p,
            None => return None,
        };
        let parent_b = match self.nodes.get(&target).and_then(|n| n.parent) {
            Some(p) => p,
            None => return None,
        };

        if parent_a == parent_b {
            let is_first = self.nodes.get(&parent_a).unwrap().first == Some(id);
            let node = self.nodes.get_mut(&parent_a).unwrap();
            if is_first {
                node.first = Some(target);
                node.second = Some(id);
            } else {
                node.first = Some(id);
                node.second = Some(target);
            }
        } else {
            let slot_a = if self.nodes.get(&parent_a).unwrap().first == Some(id) {
                0
            } else {
                1
            };
            let slot_b = if self.nodes.get(&parent_b).unwrap().first == Some(target) {
                0
            } else {
                1
            };

            if slot_a == 0 {
                self.nodes.get_mut(&parent_a).unwrap().first = Some(target);
            } else {
                self.nodes.get_mut(&parent_a).unwrap().second = Some(target);
            }
            if slot_b == 0 {
                self.nodes.get_mut(&parent_b).unwrap().first = Some(id);
            } else {
                self.nodes.get_mut(&parent_b).unwrap().second = Some(id);
            }

            self.nodes.get_mut(&id).unwrap().parent = Some(parent_b);
            self.nodes.get_mut(&target).unwrap().parent = Some(parent_a);
        }

        let lca = self.find_lca(parent_a, parent_b);
        self.mark_dirty(lca);
        Some(target)
    }

    pub fn relayout(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if let Some(node) = self.nodes.get_mut(&self.root) {
            node.rect.x = x;
            node.rect.y = y;
            node.rect.w = w;
            node.rect.h = h;
        }
        self.mark_dirty(self.root);
    }

    pub fn equalize(&mut self, by_area: bool) {
        if by_area {
            self.equalize_node_area(self.root);
        } else {
            self.equalize_node_axis();
        }
        self.mark_dirty(self.root);
    }

    fn equalize_node_area(&mut self, root: NodeId) {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let node = match self.nodes.get(&id) {
                Some(n) => n,
                None => continue,
            };
            let (Some(first), Some(second)) = (node.first, node.second) else {
                continue;
            };
            let count_first = self.nodes.get(&first).map(|n| n.leaf_count).unwrap_or(1);
            let count_second = self.nodes.get(&second).map(|n| n.leaf_count).unwrap_or(1);
            let total = count_first + count_second;
            if total > 0 {
                self.nodes.get_mut(&id).unwrap().split_ratio = count_first as f32 / total as f32;
            }
            stack.push(second);
            stack.push(first);
        }
    }

    fn equalize_node_axis(&mut self) {
        let mut ids: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.first.is_some())
            .map(|(id, _)| *id)
            .collect();
        ids.sort_by_key(|&id| std::cmp::Reverse(self.depth(id)));

        let mut dims: FxHashMap<NodeId, (usize, usize)> = FxHashMap::default();
        for &id in &ids {
            let node = &self.nodes[&id];
            let (r1, c1) = dims.get(&node.first.unwrap()).copied().unwrap_or((1, 1));
            let (r2, c2) = dims.get(&node.second.unwrap()).copied().unwrap_or((1, 1));
            dims.insert(
                id,
                match node.split {
                    Some(Split::Horizontal) => (r1 + r2, c1.max(c2)),
                    Some(Split::Vertical) => (r1.max(r2), c1 + c2),
                    None => (1, 1),
                },
            );
        }

        for id in ids {
            let node = &self.nodes[&id];
            let first = node.first.unwrap();
            let second = node.second.unwrap();
            let (r1, _) = dims.get(&first).copied().unwrap_or((1, 1));
            let (r2, _) = dims.get(&second).copied().unwrap_or((1, 1));
            let (w1, w2) = match node.split {
                Some(Split::Horizontal) => (r1, r2),
                Some(Split::Vertical) => (
                    dims.get(&first).copied().unwrap_or((1, 1)).1,
                    dims.get(&second).copied().unwrap_or((1, 1)).1,
                ),
                None => (1, 1),
            };
            let total = w1 + w2;
            if total > 0 {
                self.nodes.get_mut(&id).unwrap().split_ratio = w1 as f32 / total as f32;
            }
        }
    }

    pub fn find_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let mut current = self.root;
        loop {
            let node = self.nodes.get(&current)?;
            if !node.rect.contains_point(x, y) {
                return None;
            }
            if node.first.is_none() {
                return Some(current);
            }
            let first = node.first.unwrap();
            let second = node.second.unwrap();
            if self
                .nodes
                .get(&first)
                .map_or(false, |f| f.rect.contains_point(x, y))
            {
                current = first;
            } else {
                current = second;
            }
        }
    }

    pub fn is_leaf(&self, id: NodeId) -> bool {
        self.nodes.get(&id).map_or(false, |n| n.first.is_none())
    }

    pub fn root_id(&self) -> NodeId {
        self.root
    }

    pub fn sibling(&self, id: NodeId) -> Option<NodeId> {
        let parent_id = self.nodes.get(&id)?.parent?;
        let parent = self.nodes.get(&parent_id)?;
        if parent.first == Some(id) {
            parent.second
        } else {
            parent.first
        }
    }

    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(&id)?.first
    }

    pub fn second_child(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(&id)?.second
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(&id).and_then(|n| n.parent)
    }

    pub fn get_rect(&self, id: NodeId) -> Option<Rect> {
        self.nodes.get(&id).map(|n| n.rect)
    }

    pub fn split_info(&self, id: NodeId) -> Option<(Split, f32)> {
        let node = self.nodes.get(&id)?;
        let split = node.split?;
        Some((split, node.split_ratio))
    }

    pub fn leaf_count(&self) -> usize {
        self.nodes
            .get(&self.root)
            .map(|n| n.leaf_count)
            .unwrap_or(0)
    }

    pub fn is_root(&self, id: NodeId) -> bool {
        self.root == id
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    pub fn set_split_ratio(&mut self, id: NodeId, ratio: f32) -> bool {
        let ratio = ratio.clamp(0.05, 0.95);
        {
            let node = match self.nodes.get_mut(&id) {
                Some(n) => n,
                None => return false,
            };
            if node.first.is_none() {
                return false;
            }
            node.split_ratio = ratio;
        }
        self.mark_dirty(id);
        true
    }

    pub fn rotate(&mut self, id: NodeId) -> bool {
        let new_split = {
            let node = match self.nodes.get(&id) {
                Some(n) => n,
                None => return false,
            };
            if node.first.is_none() {
                return false;
            }
            match node.split {
                Some(Split::Vertical) => Some(Split::Horizontal),
                Some(Split::Horizontal) => Some(Split::Vertical),
                None => None,
            }
        };
        if let Some(node) = self.nodes.get_mut(&id) {
            node.split = new_split;
        }
        self.mark_dirty(id);
        true
    }

    fn find_resize_ancestor(&self, id: NodeId, direction: Direction) -> Option<NodeId> {
        let target_split = match direction {
            Direction::Left | Direction::Right => Split::Vertical,
            Direction::Up | Direction::Down => Split::Horizontal,
        };

        let preferred_is_first = match direction {
            Direction::Right | Direction::Down => true,
            Direction::Left | Direction::Up => false,
        };

        let mut current = id;
        let mut fallback = None;

        loop {
            let parent_id = match self.nodes.get(&current).and_then(|n| n.parent) {
                Some(p) => p,
                None => break,
            };
            let parent = self.nodes.get(&parent_id)?;
            let is_first = parent.first == Some(current);

            if parent.split == Some(target_split) {
                if is_first == preferred_is_first {
                    return Some(parent_id);
                } else if fallback.is_none() {
                    fallback = Some(parent_id);
                }
            }
            current = parent_id;
        }

        fallback
    }

    fn first_opposite_ancestor(&self, mut id: NodeId, split_type: Split) -> Option<NodeId> {
        let opposite = match split_type {
            Split::Vertical => Split::Horizontal,
            Split::Horizontal => Split::Vertical,
        };
        loop {
            let parent_id = self.nodes.get(&id).and_then(|n| n.parent)?;
            let parent = self.nodes.get(&parent_id)?;
            if parent.split == Some(opposite) {
                return Some(parent_id);
            }
            id = parent_id;
        }
    }

    fn recompute_rects(&mut self, id: NodeId) {
        let (split, ratio, rect, first, second) = {
            let node = match self.nodes.get(&id) {
                Some(n) => n,
                None => return,
            };
            if node.first.is_none() {
                return;
            }
            (
                node.split.unwrap(),
                node.split_ratio,
                node.rect,
                node.first.unwrap(),
                node.second.unwrap(),
            )
        };
        let (r1, r2) = match split {
            Split::Vertical => {
                let split_x = rect.x + rect.w * ratio;
                (
                    Rect {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w * ratio,
                        h: rect.h,
                    },
                    Rect {
                        x: split_x,
                        y: rect.y,
                        w: rect.w * (1.0 - ratio),
                        h: rect.h,
                    },
                )
            }
            Split::Horizontal => {
                let split_y = rect.y + rect.h * ratio;
                (
                    Rect {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h * ratio,
                    },
                    Rect {
                        x: rect.x,
                        y: split_y,
                        w: rect.w,
                        h: rect.h * (1.0 - ratio),
                    },
                )
            }
        };
        self.nodes.get_mut(&first).unwrap().rect = r1;
        self.nodes.get_mut(&second).unwrap().rect = r2;
        self.recompute_rects(first);
        self.recompute_rects(second);
    }

    fn alloc_node(&mut self, rect: Rect) -> NodeId {
        let id = self.next_id;
        self.next_id += 1;
        self.nodes.insert(
            id,
            Node {
                parent: None,
                split: None,
                first: None,
                second: None,
                split_ratio: 0.5,
                rect,
                leaf_count: 1,
            },
        );
        id
    }

    fn mark_dirty(&mut self, subtree_root: NodeId) {
        if self.batch_depth == 0 {
            self.recompute_rects(subtree_root);
        } else {
            self.dirty_subtree = Some(match self.dirty_subtree {
                Some(existing) => {
                    if self.is_ancestor(existing, subtree_root) {
                        existing
                    } else {
                        subtree_root
                    }
                }
                None => subtree_root,
            });
        }
        self.adjacency_dirty = true;
    }

    fn is_ancestor(&self, potential_ancestor: NodeId, descendant: NodeId) -> bool {
        let mut current = descendant;
        loop {
            if current == potential_ancestor {
                return true;
            }
            current = match self.nodes.get(&current).and_then(|n| n.parent) {
                Some(p) => p,
                None => return false,
            };
        }
    }

    fn invalidate_adjacency(&mut self) {
        self.adjacency_dirty = true;
    }

    fn ensure_adjacency(&mut self) {
        if !self.adjacency_dirty {
            return;
        }
        self.rebuild_adjacency();
    }

    fn rebuild_adjacency(&mut self) {
        self.adjacency.clear();

        let leaves = self.leaves_in(self.root);

        let results: Vec<(NodeId, [Option<NodeId>; 4])> = leaves
            .iter()
            .map(|&leaf| {
                let mut neighbors = [None; 4];
                neighbors[0] = self.navigate_tree_walk(leaf, Direction::Up);
                neighbors[1] = self.navigate_tree_walk(leaf, Direction::Down);
                neighbors[2] = self.navigate_tree_walk(leaf, Direction::Left);
                neighbors[3] = self.navigate_tree_walk(leaf, Direction::Right);
                (leaf, neighbors)
            })
            .collect();

        for (leaf, neighbors) in results {
            self.adjacency.insert(leaf, neighbors);
        }

        self.adjacency_dirty = false;
    }

    fn navigate_tree_walk(&self, from_id: NodeId, direction: Direction) -> Option<NodeId> {
        let from_rect = self.nodes.get(&from_id)?.rect;
        let mut current = from_id;

        loop {
            let parent_id = self.nodes.get(&current)?.parent?;
            let parent = self.nodes.get(&parent_id)?;
            let is_first = parent.first == Some(current);
            let split = parent.split?;

            let cross = matches!(
                (split, direction, is_first),
                (Split::Vertical, Direction::Right, true)
                    | (Split::Vertical, Direction::Left, false)
                    | (Split::Horizontal, Direction::Down, true)
                    | (Split::Horizontal, Direction::Up, false)
            );

            if cross {
                let other = if is_first {
                    parent.second
                } else {
                    parent.first
                };
                return self.find_closest_leaf(other?, from_rect, direction);
            }

            current = parent_id;
        }
    }

    fn find_closest_leaf(
        &self,
        subtree_root: NodeId,
        from_rect: Rect,
        direction: Direction,
    ) -> Option<NodeId> {
        let mut best: Option<(NodeId, f32)> = None;
        let mut stack = vec![subtree_root];

        while let Some(nid) = stack.pop() {
            let node = match self.nodes.get(&nid) {
                Some(n) => n,
                None => continue,
            };

            if node.first.is_none() {
                let r = node.rect;
                let adjacent = match direction {
                    Direction::Up => {
                        (r.y + r.h - from_rect.y).abs() < f32::EPSILON
                            && r.x < from_rect.x + from_rect.w
                            && r.x + r.w > from_rect.x
                    }
                    Direction::Down => {
                        (r.y - (from_rect.y + from_rect.h)).abs() < f32::EPSILON
                            && r.x < from_rect.x + from_rect.w
                            && r.x + r.w > from_rect.x
                    }
                    Direction::Left => {
                        (r.x + r.w - from_rect.x).abs() < f32::EPSILON
                            && r.y < from_rect.y + from_rect.h
                            && r.y + r.h > from_rect.y
                    }
                    Direction::Right => {
                        (r.x - (from_rect.x + from_rect.w)).abs() < f32::EPSILON
                            && r.y < from_rect.y + from_rect.h
                            && r.y + r.h > from_rect.y
                    }
                };
                if adjacent {
                    let overlap = Self::overlap_amount(from_rect, r, direction);
                    if overlap > 0.0 && best.is_none_or(|(_, bo)| overlap > bo) {
                        best = Some((nid, overlap));
                    }
                }
            } else {
                let r = node.rect;
                let can_contain = match direction {
                    Direction::Up => from_rect.y <= r.y + r.h && from_rect.y >= r.y,
                    Direction::Down => {
                        from_rect.y + from_rect.h >= r.y && from_rect.y + from_rect.h <= r.y + r.h
                    }
                    Direction::Left => from_rect.x <= r.x + r.w && from_rect.x >= r.x,
                    Direction::Right => {
                        from_rect.x + from_rect.w >= r.x && from_rect.x + from_rect.w <= r.x + r.w
                    }
                };
                if can_contain {
                    if let Some(s) = node.second {
                        stack.push(s);
                    }
                    if let Some(f) = node.first {
                        stack.push(f);
                    }
                }
            }
        }

        best.map(|(id, _)| id)
    }

    fn overlap_amount(a: Rect, b: Rect, direction: Direction) -> f32 {
        match direction {
            Direction::Up | Direction::Down => {
                let lo = b.x.max(a.x);
                let hi = (b.x + b.w).min(a.x + a.w);
                if hi > lo { hi - lo } else { 0.0 }
            }
            Direction::Left | Direction::Right => {
                let lo = b.y.max(a.y);
                let hi = (b.y + b.h).min(a.y + a.h);
                if hi > lo { hi - lo } else { 0.0 }
            }
        }
    }

    fn leaves_in(&self, id: NodeId) -> Vec<NodeId> {
        let mut result = Vec::new();
        let mut stack = vec![id];
        while let Some(nid) = stack.pop() {
            if let Some(node) = self.nodes.get(&nid) {
                if node.first.is_none() {
                    result.push(nid);
                } else {
                    if let Some(s) = node.second {
                        stack.push(s);
                    }
                    if let Some(f) = node.first {
                        stack.push(f);
                    }
                }
            }
        }
        result
    }

    fn update_leaf_count_to_root(&mut self, id: NodeId) {
        let mut current = id;
        loop {
            let count = {
                let node = match self.nodes.get(&current) {
                    Some(n) => n,
                    None => return,
                };
                if node.first.is_none() {
                    1
                } else {
                    let f = node
                        .first
                        .map_or(0, |f| self.nodes.get(&f).map_or(0, |n| n.leaf_count));
                    let s = node
                        .second
                        .map_or(0, |s| self.nodes.get(&s).map_or(0, |n| n.leaf_count));
                    f + s
                }
            };
            if let Some(node) = self.nodes.get_mut(&current) {
                node.leaf_count = count;
            }
            current = match self.nodes.get(&current).and_then(|n| n.parent) {
                Some(p) => p,
                None => return,
            };
        }
    }

    fn find_lca(&self, a: NodeId, b: NodeId) -> NodeId {
        let mut ancestors_a = Vec::new();
        let mut current = a;
        loop {
            ancestors_a.push(current);
            match self.nodes.get(&current).and_then(|n| n.parent) {
                Some(p) => current = p,
                None => break,
            }
        }
        current = b;
        loop {
            if ancestors_a.contains(&current) {
                return current;
            }
            match self.nodes.get(&current).and_then(|n| n.parent) {
                Some(p) => current = p,
                None => break,
            }
        }
        self.root
    }

    fn navigate_uncached(&self, from_id: NodeId, direction: Direction) -> Option<NodeId> {
        self.navigate_tree_walk(from_id, direction)
    }

    pub fn first_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        loop {
            let node = self.nodes.get(&current)?;
            if node.first.is_none() {
                return Some(current);
            }
            current = node.first.unwrap();
        }
    }

    pub fn last_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        loop {
            let node = self.nodes.get(&current)?;
            if node.first.is_none() {
                return Some(current);
            }
            current = node.second.unwrap_or(node.first.unwrap());
        }
    }
}
