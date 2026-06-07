use std::{
    mem,
    sync::Arc,
    time::{Duration, Instant},
};

use rustc_hash::FxHashMap;
use zepix_bsp_tree::{BspTree, Direction, NodeId, Rect, Split};

use crate::{
    gui::{Context, Screen, uniforms::TOOLBAR_HEIGHT},
    manifest::PaneEqualizeMode,
    term::{
        ScrollbackBuffer,
        pty::{PtyHandle, Shell, ThreadPool},
    },
};

pub const PANE_BORDER_HIT_AREA: f32 = 5.0;
pub const PANE_BORDER_THICKNESS: f32 = 1.0;
pub const PANE_BORDER_RADIUS: f32 = 6.0;
pub const PANE_OUTER_GAP: f32 = 8.0;
pub const PANE_STACK_OFFSET: f32 = 24.0;
pub const PANE_TITLE_FONT_SIZE: f32 = 12.0;
pub const PANE_TITLE_GAP_PADDING: f32 = 6.0;
pub const BROADCAST_ICON_SIZE: f32 = 14.0;
pub const BROADCAST_ICON_PADDING: f32 = 4.0;
/// Minimum interval (ms) between resize updates for a single pane.
/// Scales linearly with pane count up to [`RESIZE_THROTTLE_MAX_MS`].
const RESIZE_THROTTLE_MIN_MS: u64 = 250;
/// Maximum interval (ms) reached when pane count equals CPU core count.
const RESIZE_THROTTLE_MAX_MS: u64 = 1000;

/// Represents a single terminal emulator instance.
#[derive(Debug)]
pub struct Pane {
    pub pty: Option<PtyHandle>,
}

/// A vertical collection of panes occupying a single BSP leaf.
#[derive(Debug)]
pub struct PaneStack {
    pub bounds: Rect,
    pub panes: Vec<Pane>,
    pub active: usize,
}

/// Manages the layout and focus of all panes within a single tab.
#[derive(Debug)]
pub struct PaneState {
    pub focused: NodeId,
    pub zoomed: Option<NodeId>,
    pub broadcast: bool,
    pub stacks: FxHashMap<NodeId, PaneStack>,
    bsp: BspTree,
    pool: Arc<ThreadPool>,
    shell: Arc<Shell>,
    scrollback_size: u64,
    glyph_w: f32,
    glyph_h: f32,
    last_pty_resize: Instant,
    pending_resize: bool,
    padding: f32,
}

/// Outcome of a pane close operation.
pub enum PaneCloseResult {
    /// The entire tab should be closed.
    CloseTab,
    /// A single pane was closed, and remaining panes should be merged.
    Merge,
}

impl PaneState {
    /// Creates a new pane state, initializing the BSP tree.
    pub fn new(ctx: &Context) -> Self {
        let decorations = ctx.config.window.decorations_state();
        let pool = Arc::clone(&ctx.pty_pool);
        let shell = Arc::clone(&ctx.shell);
        let scrollback_size = ctx.config.terminal.scrollback_size;
        let glyph_w = ctx.glyph_size.0;
        let glyph_h = ctx.glyph_size.1;
        let padding = ctx.config.pane.padding;

        let top = Self::top(decorations.toolbar, decorations.custom_buttons);
        let bsp = BspTree::new(
            0.0,
            top,
            ctx.screen.logical_width(),
            ctx.screen.logical_height() - top,
        );

        let mut stacks = FxHashMap::default();
        for (id, rect) in bsp.iter() {
            let Ok(pty) = Self::create_pty(
                &pool,
                shell.as_ref(),
                &rect,
                scrollback_size,
                glyph_w,
                glyph_h,
                padding,
            )
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create pty for the pane");
                err
            }) else {
                continue;
            };
            stacks.insert(id, PaneStack::new(rect, pty));
        }

        Self {
            focused: bsp.root_id(),
            zoomed: None,
            broadcast: false,
            stacks,
            bsp,
            pool,
            shell,
            scrollback_size,
            glyph_w,
            glyph_h,
            last_pty_resize: Instant::now(),
            pending_resize: false,
            padding,
        }
    }

    pub fn set_padding(&mut self, padding: f32) {
        self.padding = padding;
        self.sync_rects();
    }

    fn create_pty(
        pool: &Arc<ThreadPool>,
        shell: &Shell,
        rect: &Rect,
        scrollback_size: u64,
        glyph_w: f32,
        glyph_h: f32,
        padding: f32,
    ) -> anyhow::Result<PtyHandle> {
        let (cols, rows) = calculate_pty_size(rect, glyph_w, glyph_h, padding);
        pool.create_pty(
            &shell.command,
            &shell.args,
            &shell.envs,
            shell.login,
            cols,
            rows,
            shell.integration,
            scrollback_size,
            glyph_w,
            glyph_h,
        )
    }

    /// Finds the pane at the specified logical coordinates.
    pub fn find(&self, logical_x: f32, logical_y: f32) -> Option<NodeId> {
        if let Some(zoomed) = self.zoomed {
            return Some(zoomed);
        }
        self.bsp.find_at(logical_x, logical_y)
    }

    /// Finds a single pane border at the specified coordinates.
    pub fn find_border(&self, x: f32, y: f32, hit_area: f32) -> Option<(NodeId, Split)> {
        self.find_borders(x, y, hit_area).into_iter().next()
    }

    /// Finds all pane borders within the hit area of the specified coordinates.
    pub fn find_borders(&self, x: f32, y: f32, hit_area: f32) -> Vec<(NodeId, Split)> {
        if self.zoomed.is_some() {
            return Vec::new();
        }
        let Some(leaf) = self.bsp.find_at(x, y) else {
            return Vec::new();
        };
        let mut best_v: Option<(NodeId, f32)> = None;
        let mut best_h: Option<(NodeId, f32)> = None;
        let mut current = leaf;
        while let Some(parent) = self.bsp.parent(current) {
            let Some((split, ratio)) = self.bsp.split_info(parent) else {
                current = parent;
                continue;
            };
            let Some(rect) = self.bsp.get_rect(parent) else {
                current = parent;
                continue;
            };
            match split {
                Split::Vertical => {
                    let cx = rect.x + rect.w * ratio;
                    let dist = (x - cx).abs();
                    if y >= rect.y
                        && y <= rect.y + rect.h
                        && dist < hit_area
                        && best_v.is_none_or(|(_, d)| dist < d)
                    {
                        best_v = Some((parent, dist));
                    }
                },
                Split::Horizontal => {
                    let cy = rect.y + rect.h * ratio;
                    let dist = (y - cy).abs();
                    if x >= rect.x
                        && x <= rect.x + rect.w
                        && dist < hit_area
                        && best_h.is_none_or(|(_, d)| dist < d)
                    {
                        best_h = Some((parent, dist));
                    }
                },
            }
            current = parent;
        }
        let mut result = Vec::new();
        if let Some((id, _)) = best_v {
            result.push((id, Split::Vertical));
        }
        if let Some((id, _)) = best_h {
            result.push((id, Split::Horizontal));
        }
        result
    }

    /// Moves focus to an adjacent pane.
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

    /// Sets focus to the specified pane.
    pub fn focus(&mut self, id: NodeId) -> bool {
        if self.zoomed.is_some() || self.stacks.len() < 2 {
            return false;
        }

        let dirty = self.focused != id;
        self.focused = id;
        dirty
    }

    /// Resizes the focused pane.
    pub fn resize(&mut self, direction: Direction, step_size: usize) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }

        let dirty = self.bsp.resize(self.focused, direction, step_size as _);
        if dirty {
            self.sync_rects();
        }
        dirty
    }

    /// Resizes a specific leaf node.
    pub fn resize_delta(&mut self, leaf_id: NodeId, direction: Direction, delta: f32) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }
        let dirty = self.bsp.resize(leaf_id, direction, delta);
        if dirty {
            self.sync_rects();
        }
        dirty
    }

    /// Returns metadata for initiating a border drag.
    pub fn border_drag_info(&self, split_id: NodeId, split: Split) -> Option<(NodeId, Direction)> {
        let first = self.bsp.first_child(split_id)?;
        let leaf = self.bsp.last_leaf(first)?;
        let direction = match split {
            Split::Vertical => Direction::Right,
            Split::Horizontal => Direction::Down,
        };
        Some((leaf, direction))
    }

    fn sync_rects(&mut self) {
        let valid_ids: rustc_hash::FxHashSet<NodeId> = self.bsp.iter().map(|(id, _)| id).collect();
        self.stacks.retain(|id, _| valid_ids.contains(id));
        let throttle = Duration::from_millis(resize_throttle_ms(
            self.stacks.values().map(|s| s.panes.len()).sum(),
        ));
        let can_resize = self.last_pty_resize.elapsed() >= throttle;
        let mut had_size_change = false;
        self.bsp.iter().for_each(|(id, rect)| {
            if let Some(stack) = self.stacks.get_mut(&id) {
                if stack.bounds.w != rect.w || stack.bounds.h != rect.h {
                    had_size_change = true;
                    if can_resize {
                        let (cols, rows) =
                            calculate_pty_size(&rect, self.glyph_w, self.glyph_h, self.padding);
                        for pane in &mut stack.panes {
                            if let Some(pty) = &mut pane.pty
                                && let Err(err) = self.pool.resize(pty, cols, rows)
                            {
                                tracing::error!(error = %err, cols, rows, "failed to resize pty");
                            }
                        }
                    }
                }
                stack.bounds = rect;
            } else {
                self.stacks.insert(id, PaneStack::empty(rect));
            }
        });
        if can_resize {
            self.last_pty_resize = Instant::now();
            self.pending_resize = false;
        } else if had_size_change {
            self.pending_resize = true;
        }
    }

    /// Processes any PTY resize that was deferred during a resize burst.
    ///
    /// Call this periodically (e.g. before each frame) to ensure that a
    /// throttled resize is eventually applied once the throttle period
    /// has elapsed, even if no further resize events arrive.
    pub fn process_pending_resize(&mut self) {
        let throttle = Duration::from_millis(resize_throttle_ms(
            self.stacks.values().map(|s| s.panes.len()).sum(),
        ));
        if self.pending_resize && self.last_pty_resize.elapsed() >= throttle {
            self.sync_rects();
        }
    }

    /// Swaps the focused pane with an adjacent neighbor.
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

    /// Splits the specified pane.
    pub fn split(&mut self, id: Option<NodeId>, split: Split) {
        let id = id.unwrap_or(self.focused);
        let new_id = self.bsp.split(id, split);

        let first_id = self.bsp.sibling(new_id).unwrap();

        let old_stack = self.stacks.remove(&id);

        if let Some(mut stack) = old_stack {
            stack.bounds = self.bsp.get_rect(first_id).unwrap_or_default();
            self.stacks.insert(first_id, stack);
        } else {
            self.stacks.insert(
                first_id,
                PaneStack::empty(self.bsp.get_rect(first_id).unwrap_or_default()),
            );
        }

        let rect = self.bsp.get_rect(new_id).unwrap_or_default();
        let Ok(pty) = Self::create_pty(
            &self.pool,
            self.shell.as_ref(),
            &rect,
            self.scrollback_size,
            self.glyph_w,
            self.glyph_h,
            self.padding,
        )
        .map_err(|err| {
            tracing::error!(error = %err, "failed to create pty on split");
            err
        }) else {
            return;
        };
        self.stacks.insert(new_id, PaneStack::new(rect, pty));

        self.focused = new_id;
        self.zoomed = None;
    }

    /// Toggles zoom for the specified pane.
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

    /// Closes a single pane within a stack or deletes the entire stack if only one pane remains.
    pub fn close(&mut self, id: Option<NodeId>) -> PaneCloseResult {
        self.zoomed = None;
        let target = id.unwrap_or(self.focused);
        let Some(stack) = self.stacks.get_mut(&target) else {
            return PaneCloseResult::CloseTab;
        };

        if stack.panes.len() < 2 {
            return self.close_stack(id);
        }

        if let Some(pty) = stack.panes.remove(stack.active).pty
            && let Err(err) = self.pool.close(&pty)
        {
            tracing::error!(error = %err, "failed to close pty");
        }

        stack.active %= stack.panes.len();
        PaneCloseResult::Merge
    }

    /// Deletes the entire pane stack and removes it from the BSP tree.
    pub fn close_stack(&mut self, id: Option<NodeId>) -> PaneCloseResult {
        self.zoomed = None;
        let target = id.unwrap_or(self.focused);

        if let Some(stack) = self.stacks.get(&target) {
            for pty in stack.panes.iter().filter_map(|p| p.pty.as_ref()) {
                if let Err(err) = self.pool.close(pty) {
                    tracing::error!(error = %err, "failed to close pty on stack");
                }
            }
        }

        if self.stacks.len() < 2 {
            return PaneCloseResult::CloseTab;
        }

        let Some(merged_id) = self.bsp.delete(target) else {
            return PaneCloseResult::CloseTab;
        };

        self.focused = merged_id;

        self.sync_rects();
        if self.stacks.len() < 2 {
            self.broadcast = false;
        }

        PaneCloseResult::Merge
    }

    /// Closes all panes except the specified one.
    pub fn close_others(&mut self, id: Option<NodeId>) -> bool {
        self.zoomed = None;
        self.broadcast = false;
        if self.stacks.len() < 2 {
            return false;
        }

        self.focused = id.unwrap_or(self.focused);
        self.bsp.begin_batch();

        let valid_ids_before: rustc_hash::FxHashSet<NodeId> = self.stacks.keys().copied().collect();
        for id in valid_ids_before {
            if id != self.focused {
                if let Some(stack) = self.stacks.get(&id) {
                    for pty in stack.panes.iter().filter_map(|p| p.pty.as_ref()) {
                        if let Err(err) = self.pool.close(pty) {
                            tracing::error!(error = %err, "failed to close pty on close others");
                        }
                    }
                }

                self.bsp.delete(id);
            }
        }

        self.bsp.end_batch();

        let valid_ids: rustc_hash::FxHashSet<NodeId> = self.bsp.iter().map(|(id, _)| id).collect();
        self.stacks.retain(|id, _| valid_ids.contains(id));

        if let Some(stack) = self.stacks.get_mut(&self.focused) {
            stack.bounds = self.bsp.get_rect(self.focused).unwrap_or_default();
            stack.panes.swap(0, stack.active);
            stack.panes.truncate(1);
            stack.active = 0;
        }

        true
    }

    /// Updates the layout based on new screen dimensions.
    pub fn update(&mut self, screen: &Screen, show_toolbar: bool, custom_buttons: bool) {
        let top = Self::top(show_toolbar, custom_buttons);
        self.bsp.relayout(
            0.0,
            top,
            screen.logical_width(),
            screen.logical_height() - top,
        );
        self.sync_rects();
    }

    /// Equalizes split ratios.
    pub fn equalize(&mut self, mode: PaneEqualizeMode) -> bool {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            return false;
        }

        self.bsp.equalize(matches!(mode, PaneEqualizeMode::Area));
        self.sync_rects();

        true
    }

    /// Toggles input broadcasting.
    pub fn broadcast(&mut self) {
        self.zoomed = None;
        if self.stacks.len() < 2 {
            self.broadcast = false;
            return;
        }

        self.broadcast = !self.broadcast;
    }

    /// Adds a new terminal pane to the stack at the specified location.
    pub fn stack_add(&mut self, id: Option<NodeId>) -> bool {
        self.zoomed = None;
        let target = id.unwrap_or(self.focused);
        let Some(stack) = self.stacks.get_mut(&target) else {
            return false;
        };
        self.focused = target;
        stack.panes.push(Pane::new(
            Self::create_pty(
                &self.pool,
                self.shell.as_ref(),
                &stack.bounds,
                self.scrollback_size,
                self.glyph_w,
                self.glyph_h,
                self.padding,
            )
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create pty for the first pane");
                err
            })
            .ok(),
        ));
        stack.active = stack.panes.len() - 1;
        true
    }

    /// Cycles focus between panes within the active stack.
    pub fn stack_activate(&mut self, direction: Direction) -> bool {
        self.zoomed = None;
        let Some(stack) = self.stacks.get_mut(&self.focused) else {
            return false;
        };
        if stack.panes.len() < 2 {
            return false;
        }

        match direction {
            Direction::Down if stack.active < stack.panes.len() - 1 => {
                stack.active += 1;
                true
            },
            Direction::Up if stack.active > 0 => {
                stack.active -= 1;
                true
            },
            _ => false,
        }
    }

    /// Returns the logical Y coordinate where panes start.
    pub fn top(show_toolbar: bool, custom_buttons: bool) -> f32 {
        if show_toolbar || custom_buttons {
            TOOLBAR_HEIGHT
        } else {
            0.0
        }
    }

    /// Returns the total number of terminal panes.
    pub fn total_panes(&self) -> usize {
        self.stacks.values().map(|s| s.panes.len()).sum()
    }
}

impl PaneStack {
    fn new(bounds: Rect, pty: PtyHandle) -> Self {
        Self {
            bounds,
            panes: vec![Pane::new(Some(pty))],
            active: 0,
        }
    }

    fn empty(bounds: Rect) -> Self {
        Self {
            bounds,
            panes: vec![Pane::new(None)],
            active: 0,
        }
    }
}

impl Pane {
    fn new(pty: Option<PtyHandle>) -> Self {
        Self { pty }
    }

    pub fn scrollback(&self) -> &Arc<ScrollbackBuffer> {
        &unsafe { self.pty.as_ref().unwrap_unchecked() }.scrollback
    }
}

pub fn resize_throttle_ms(total_panes: usize) -> u64 {
    let cores = core_count();
    let panes = (total_panes as u64).max(1);
    if panes >= cores {
        RESIZE_THROTTLE_MAX_MS
    } else if cores <= 1 {
        RESIZE_THROTTLE_MIN_MS
    } else {
        RESIZE_THROTTLE_MIN_MS
            + (RESIZE_THROTTLE_MAX_MS - RESIZE_THROTTLE_MIN_MS) * (panes - 1) / (cores - 1)
    }
}

fn core_count() -> u64 {
    use std::sync::OnceLock;
    static CORES: OnceLock<u64> = OnceLock::new();
    *CORES.get_or_init(|| {
        std::thread::available_parallelism()
            .map(|n| n.get() as u64)
            .unwrap_or(4)
    })
}

/// Calculates PTY columns and rows from pane dimensions using the
/// monospace glyph metrics from the terminal font.
fn calculate_pty_size(rect: &Rect, glyph_w: f32, glyph_h: f32, padding: f32) -> (u16, u16) {
    let inner_w = rect.w - 2.0 * padding;
    let inner_h = rect.h - 2.0 * padding;
    let cols = (inner_w / glyph_w).max(2.0) as u16;
    let rows = (inner_h / glyph_h).max(1.0) as u16;
    (cols, rows)
}
