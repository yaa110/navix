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

impl Direction {
    #[inline]
    fn index(self) -> usize {
        match self {
            Direction::Up => 0,
            Direction::Down => 1,
            Direction::Left => 2,
            Direction::Right => 3,
        }
    }
}

struct Node {
    parent: Option<NodeId>,
    split: Option<Split>,
    first: Option<NodeId>,
    second: Option<NodeId>,
    split_ratio: f32,
    rect: Rect,
    leaf_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    #[inline]
    fn contains_point(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

pub struct BspTree {
    nodes: FxHashMap<NodeId, Node>,
    next_id: NodeId,
    root: Option<NodeId>,
    adjacency: FxHashMap<NodeId, [Option<NodeId>; 4]>,
    adjacency_dirty: bool,
    batch_depth: u32,
    dirty_subtree: Option<NodeId>,
}

impl BspTree {
    pub fn new(w: f32, h: f32) -> Self {
        let mut tree = BspTree {
            nodes: FxHashMap::default(),
            next_id: 0,
            root: None,
            adjacency: FxHashMap::default(),
            adjacency_dirty: true,
            batch_depth: 0,
            dirty_subtree: None,
        };
        let id = tree.alloc_node(Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        });
        tree.root = Some(id);
        tree
    }

    #[inline]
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
        let root = match self.root {
            Some(r) => r,
            None => return,
        };

        let leaves = self.leaves_in(root);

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

            let cross = match (split, direction, is_first) {
                (Split::Vertical, Direction::Right, true) => true,
                (Split::Vertical, Direction::Left, false) => true,
                (Split::Horizontal, Direction::Down, true) => true,
                (Split::Horizontal, Direction::Up, false) => true,
                _ => false,
            };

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
                    if overlap > 0.0 && best.map_or(true, |(_, bo)| overlap > bo) {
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

    #[inline]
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

    pub fn begin_batch(&mut self) {
        self.batch_depth += 1;
    }

    pub fn end_batch(&mut self) {
        self.batch_depth = self.batch_depth.saturating_sub(1);
        if self.batch_depth == 0 {
            if let Some(subtree) = self.dirty_subtree.take() {
                if let Some(root) = self.root {
                    let recompute_root = if subtree == root {
                        root
                    } else if self.is_ancestor(root, subtree) {
                        root
                    } else {
                        subtree
                    };
                    self.recompute_rects(recompute_root);
                }
            }
            self.invalidate_adjacency();
        }
    }

    #[inline]
    pub fn is_leaf(&self, id: NodeId) -> bool {
        self.nodes.get(&id).map_or(false, |n| n.first.is_none())
    }

    #[inline]
    pub fn root_id(&self) -> Option<NodeId> {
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

    #[inline]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(&id).and_then(|n| n.parent)
    }

    pub fn get_rect(&self, id: NodeId) -> Option<(f32, f32, f32, f32)> {
        self.nodes
            .get(&id)
            .map(|n| (n.rect.x, n.rect.y, n.rect.w, n.rect.h))
    }

    #[inline]
    pub fn leaf_count(&self) -> usize {
        self.root
            .and_then(|r| self.nodes.get(&r).map(|n| n.leaf_count))
            .unwrap_or(0)
    }

    #[inline]
    pub fn is_root(&self, id: NodeId) -> bool {
        self.root == Some(id)
    }

    #[inline]
    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    pub fn nodes(&self) -> FxHashMap<NodeId, (f32, f32, f32, f32)> {
        let mut result = FxHashMap::with_capacity_and_hasher(self.nodes.len(), Default::default());
        for (&id, node) in &self.nodes {
            if node.first.is_none() {
                result.insert(id, (node.rect.x, node.rect.y, node.rect.w, node.rect.h));
            }
        }
        result
    }

    pub fn find_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let root = self.root?;
        let mut current = root;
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

    pub fn delete(&mut self, id: NodeId) -> bool {
        let root = match self.root {
            Some(r) => r,
            None => return false,
        };
        if id == root {
            return false;
        }
        if !self.is_leaf(id) {
            return false;
        }
        let parent_id = match self.nodes.get(&id).and_then(|n| n.parent) {
            Some(p) => p,
            None => return false,
        };
        let sibling_id = {
            let parent = match self.nodes.get(&parent_id) {
                Some(p) => p,
                None => return false,
            };
            match (parent.first, parent.second) {
                (Some(f), Some(s)) => {
                    if f == id {
                        s
                    } else if s == id {
                        f
                    } else {
                        return false;
                    }
                }
                _ => return false,
            }
        };
        let grandparent_id = self.nodes.get(&parent_id).and_then(|n| n.parent);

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
            self.root = Some(sibling_id);
        }

        if let Some(sib) = self.nodes.get_mut(&sibling_id) {
            sib.parent = grandparent_id;
        }

        if let Some(gp) = grandparent_id {
            self.update_leaf_count_to_root(gp);
        }
        let recompute_from = grandparent_id.unwrap_or(sibling_id);
        self.mark_dirty(recompute_from);
        true
    }

    pub fn resize(&mut self, id: NodeId, direction: Direction, delta: f32) -> bool {
        if !self.is_leaf(id) {
            return false;
        }

        let ancestor = match self.find_resize_ancestor(id, direction) {
            Some(a) => a,
            None => return false,
        };

        let (parent_dim, current_ratio, is_first) = {
            let node = match self.nodes.get(&ancestor) {
                Some(n) => n,
                None => return false,
            };
            let dim = match node.split {
                Some(Split::Vertical) => node.rect.w,
                Some(Split::Horizontal) => node.rect.h,
                None => return false,
            };
            (
                dim,
                node.split_ratio,
                node.first == Some(id) || self.is_in_subtree(id, node.first.unwrap_or(id)),
            )
        };

        let ratio_delta = delta / parent_dim;
        let new_ratio = if is_first {
            (current_ratio + ratio_delta).clamp(0.05, 0.95)
        } else {
            (current_ratio - ratio_delta).clamp(0.05, 0.95)
        };

        if let Some(node) = self.nodes.get_mut(&ancestor) {
            node.split_ratio = new_ratio;
        }

        self.mark_dirty(ancestor);
        true
    }

    fn find_resize_ancestor(&self, id: NodeId, direction: Direction) -> Option<NodeId> {
        let mut current = id;
        loop {
            let parent_id = self.nodes.get(&current)?.parent?;
            let parent = self.nodes.get(&parent_id)?;
            let is_first = parent.first == Some(current);
            let split = parent.split?;

            match (split, direction, is_first) {
                (Split::Vertical, Direction::Right, true) => return Some(parent_id),
                (Split::Vertical, Direction::Left, false) => return Some(parent_id),
                (Split::Horizontal, Direction::Down, true) => return Some(parent_id),
                (Split::Horizontal, Direction::Up, false) => return Some(parent_id),
                _ => {}
            }

            current = parent_id;
        }
    }

    fn is_in_subtree(&self, id: NodeId, subtree_root: NodeId) -> bool {
        let mut current = id;
        loop {
            if current == subtree_root {
                return true;
            }
            match self.nodes.get(&current).and_then(|n| n.parent) {
                Some(p) => current = p,
                None => return false,
            }
        }
    }

    pub fn swap(&mut self, id: NodeId, direction: Direction) -> bool {
        let target = match self.navigate_uncached(id, direction) {
            Some(t) => t,
            None => return false,
        };

        let parent_a = match self.nodes.get(&id).and_then(|n| n.parent) {
            Some(p) => p,
            None => return false,
        };
        let parent_b = match self.nodes.get(&target).and_then(|n| n.parent) {
            Some(p) => p,
            None => return false,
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
        true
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
        self.root.unwrap_or(a)
    }

    fn navigate_uncached(&self, from_id: NodeId, direction: Direction) -> Option<NodeId> {
        self.navigate_tree_walk(from_id, direction)
    }

    pub fn resize_root(&mut self, w: f32, h: f32) {
        let root = match self.root {
            Some(r) => r,
            None => return,
        };
        if let Some(node) = self.nodes.get_mut(&root) {
            node.rect.w = w;
            node.rect.h = h;
        }
        self.mark_dirty(root);
    }

    pub fn equalize(&mut self) {
        let root = match self.root {
            Some(r) => r,
            None => return,
        };
        self.equalize_node(root);
        self.mark_dirty(root);
    }

    fn equalize_node(&mut self, id: NodeId) {
        let (first, second, count_first, count_second) = {
            let node = match self.nodes.get(&id) {
                Some(n) => n,
                None => return,
            };
            if node.first.is_none() {
                return;
            }
            let count_first = node
                .first
                .and_then(|f| self.nodes.get(&f).map(|n| n.leaf_count));
            let count_second = node
                .second
                .and_then(|s| self.nodes.get(&s).map(|n| n.leaf_count));
            (
                node.first.unwrap(),
                node.second.unwrap(),
                count_first.unwrap_or(1),
                count_second.unwrap_or(1),
            )
        };

        let total = count_first + count_second;
        if total > 0 {
            if let Some(node) = self.nodes.get_mut(&id) {
                node.split_ratio = count_first as f32 / total as f32;
            }
        }

        self.equalize_node(first);
        self.equalize_node(second);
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
}
