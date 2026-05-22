use crate::gui::{Screen, uniforms::TOOLBAR_HEIGHT};
use navix_bsp_tree::{BspTree, Direction, NodeId, Rect, Split};
use rustc_hash::FxHashMap;
use std::mem;

pub const PANE_INNER_PADDING: f32 = 16.0;

#[derive(Debug, Clone)]
pub struct Pane {
    // TODO
}

#[derive(Debug, Clone)]
pub struct PaneStack {
    pub bounds: Rect,
    pub panes: Vec<Pane>,
    pub active: usize,
}

#[derive(Debug, Clone)]
pub struct PaneState {
    pub focused: NodeId,
    pub zoomed: Option<NodeId>,
    pub broadcast: bool,
    pub stacks: FxHashMap<NodeId, PaneStack>,
    bsp: BspTree,
}

pub enum PaneCloseResult {
    CloseTab,
    Merge,
}

impl PaneState {
    pub fn new(screen: &Screen, show_toolbar: bool, custom_buttons: bool) -> Self {
        let top = Self::top(show_toolbar, custom_buttons);
        let bsp = BspTree::new(
            0.0,
            top,
            screen.logical_width(),
            screen.logical_height() - top,
        );
        Self {
            focused: bsp.root_id(),
            zoomed: None,
            broadcast: false,
            stacks: bsp
                .iter()
                .map(|(id, rect)| (id, PaneStack::new(rect)))
                .collect(),
            bsp,
        }
    }

    pub fn find(&self, logical_x: f32, logical_y: f32) -> Option<NodeId> {
        self.bsp.find_at(logical_x, logical_y)
    }

    pub fn goto(&mut self, direction: Direction) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }

        self.bsp
            .navigate(self.focused, direction)
            .map(|focused| {
                let dirty = self.focused != focused;
                self.focused = focused;
                dirty
            })
            .unwrap_or(false)
    }

    pub fn focus(&mut self, id: NodeId) -> bool {
        if self.zoomed.is_some() || self.stacks.len() < 2 {
            return false;
        }

        let dirty = self.focused != id;
        self.focused = id;
        dirty
    }

    pub fn resize(&mut self, direction: Direction, step_size: usize) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }

        let dirty = self.bsp.resize(self.focused, direction, step_size as _);
        if dirty {
            self.bsp.iter().for_each(|(id, rect)| {
                if let Some(stack) = self.stacks.get_mut(&id) {
                    stack.bounds = rect;
                }
            });
        }
        dirty
    }

    pub fn swap(&mut self, direction: Direction) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }

        self.bsp
            .swap(self.focused, direction)
            .and_then(|target_id| {
                if let [Some(focused), Some(target)] =
                    self.stacks.get_disjoint_mut([&self.focused, &target_id])
                {
                    mem::swap(&mut focused.bounds, &mut target.bounds);
                    Some(true)
                } else {
                    None
                }
            })
            .unwrap_or(false)
    }

    pub fn split(&mut self, id: Option<NodeId>, split: Split) {
        let id = id.unwrap_or(self.focused);
        let new_id = self.bsp.split(id, split);
        self.stacks.insert(
            new_id,
            PaneStack::new(self.bsp.get_rect(new_id).unwrap_or_default()),
        );
        if let Some(stack) = self.stacks.get_mut(&id) {
            stack.bounds = self.bsp.get_rect(id).unwrap_or_default();
        }
        self.focused = new_id;
        self.zoomed = None;
    }

    pub fn zoom(&mut self, id: Option<NodeId>) -> bool {
        if self.stacks.len() < 2 {
            return false;
        }

        if let Some(zoomed) = self.zoomed {
            self.zoomed = None;
            self.focused = zoomed;
            return true;
        }

        let id = id.unwrap_or(self.focused);
        self.zoomed = Some(id);
        self.focused = id;
        true
    }

    pub fn close(&mut self, id: Option<NodeId>) -> PaneCloseResult {
        let target = id.unwrap_or(self.focused);
        let Some(stack) = self.stacks.get_mut(&target) else {
            return PaneCloseResult::CloseTab;
        };

        if stack.panes.len() < 2 {
            return self.close_stack(id);
        }

        stack.panes.remove(stack.active);
        stack.active = stack.active % stack.panes.len();
        PaneCloseResult::Merge
    }

    pub fn close_stack(&mut self, id: Option<NodeId>) -> PaneCloseResult {
        if self.stacks.len() < 2 {
            return PaneCloseResult::CloseTab;
        }

        let target = id.unwrap_or(self.focused);
        let Some(merged_id) = self.bsp.delete(target) else {
            return PaneCloseResult::CloseTab;
        };

        self.focused = merged_id;
        self.stacks.remove(&target);
        for (id, rect) in self.bsp.iter() {
            if let Some(stack) = self.stacks.get_mut(&id) {
                stack.bounds = rect;
            } else {
                self.stacks.insert(id, PaneStack::new(rect));
            }
        }

        if self.stacks.len() < 2 {
            self.zoomed = None;
        }

        PaneCloseResult::Merge
    }

    pub fn close_others(&mut self, id: Option<NodeId>) -> bool {
        if self.stacks.len() < 2 {
            return false;
        }

        self.focused = id.unwrap_or(self.focused);
        self.bsp.begin_batch();
        self.stacks
            .extract_if(|id, _| *id != self.focused)
            .for_each(|(id, _)| {
                self.bsp.delete(id);
            });
        self.bsp.end_batch();

        if let Some(stack) = self.stacks.get_mut(&self.focused) {
            stack.bounds = self.bsp.get_rect(self.focused).unwrap_or_default();
            stack.panes.swap(0, stack.active);
            stack.panes.truncate(1);
            stack.active = 0;
        }

        true
    }

    // TODO should be called when the window size or scale changes.
    // TODO should be called when decorations and toolbar status changes.
    pub fn update(&mut self, screen: &Screen, show_toolbar: bool, custom_buttons: bool) {
        let top = Self::top(show_toolbar, custom_buttons);
        self.bsp.relayout(
            0.0,
            top,
            screen.logical_width(),
            screen.logical_height() - top,
        );
        self.bsp.iter().for_each(|(id, rect)| {
            if let Some(stack) = self.stacks.get_mut(&id) {
                stack.bounds = rect;
            } else {
                self.stacks.insert(id, PaneStack::new(rect));
            }
        });
    }

    pub fn equalize(&mut self) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }

        self.bsp.equalize();
        self.bsp.iter().for_each(|(id, rect)| {
            if let Some(stack) = self.stacks.get_mut(&id) {
                stack.bounds = rect;
            } else {
                self.stacks.insert(id, PaneStack::new(rect));
            }
        });

        true
    }

    pub fn broadcast(&mut self) {
        self.broadcast = !self.broadcast;
    }

    pub fn stack_add(&mut self, id: Option<NodeId>) -> bool {
        self.zoomed = None;
        let target = id.unwrap_or(self.focused);
        let Some(stack) = self.stacks.get_mut(&target) else {
            return false;
        };
        self.focused = target;
        stack.panes.push(Pane::new());
        stack.active = stack.panes.len() - 1;
        true
    }

    pub fn stack_activate(&mut self, direction: Direction) -> bool {
        let Some(stack) = self.stacks.get_mut(&self.focused) else {
            return false;
        };
        if stack.panes.len() < 2 {
            return false;
        }

        match direction {
            Direction::Down => {
                if stack.active < stack.panes.len() - 1 {
                    stack.active += 1;
                    true
                } else {
                    false
                }
            }
            Direction::Up => {
                if stack.active > 0 {
                    stack.active -= 1;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub fn top(show_toolbar: bool, custom_buttons: bool) -> f32 {
        if show_toolbar || custom_buttons {
            TOOLBAR_HEIGHT
        } else {
            0.0
        }
    }
}

impl PaneStack {
    fn new(bounds: Rect) -> Self {
        Self {
            bounds,
            panes: vec![Pane::new()],
            active: 0,
        }
    }
}

impl Pane {
    fn new() -> Self {
        Self {}
    }
}
