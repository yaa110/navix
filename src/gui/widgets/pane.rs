use std::{
    mem,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use navix_bsp_tree::{BspTree, Direction, NodeId, Rect, Split};
use rustc_hash::{FxHashMap, FxHashSet};
use tracing::error;

use crate::{
    gui::{
        Context, Screen,
        uniforms::{SIDEBAR_WIDTH, TOOLBAR_HEIGHT},
        widgets::TabId,
    },
    manifest::{DecorationsState, PaneBorderStyle, PaneEqualizeMode, TabBarPosition},
    term::pty::{PtyHandle, Shell, ThreadPool},
};

pub const PANE_BORDER_HIT_AREA: f32 = 5.0;
pub const PANE_BORDER_THICKNESS: f32 = 1.0;
pub const PANE_BORDER_RADIUS: f32 = 6.0;
pub const PANE_OUTER_GAP: f32 = 8.0;
pub const PANE_STACK_OFFSET: f32 = 26.0;
pub const PANE_TITLE_FONT_SIZE: f32 = 12.0;
pub const PANE_TITLE_GAP_PADDING: f32 = 6.0;
pub const BROADCAST_ICON_SIZE: f32 = 14.0;
pub const BROADCAST_ICON_PADDING: f32 = 4.0;
/// Minimum interval (ms) between resize updates for a single pane.
/// Scales linearly with pane count up to [`RESIZE_THROTTLE_MAX_MS`].
const RESIZE_THROTTLE_MIN_MS: u64 = 8; // 120 FPS live reflow!
/// Maximum interval (ms) reached when pane count equals CPU core count.
const RESIZE_THROTTLE_MAX_MS: u64 = 50; // 20 FPS reflow limit under massive loads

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
    pub pty_cols: u16,
    pub pty_rows: u16,
}

/// Manages the layout and focus of all panes within a single tab.
#[derive(Debug)]
pub struct PaneState {
    pub focused: NodeId,
    pub zoomed: Option<NodeId>,
    pub broadcast: bool,
    pub stacks: FxHashMap<NodeId, PaneStack>,
    pub(crate) bsp: BspTree,
    pool: Arc<ThreadPool>,
    shell: Arc<Shell>,
    is_linux: bool,
    scrollback_size: u64,
    glyph_w: f32,
    glyph_h: f32,
    scale_factor: f32,
    last_pty_resize: Instant,
    pending_resize: bool,
    /// Configured padding plus the border style.
    padding: PanePadding,
    /// Padding the current PTY sizes were computed with. The effective
    /// padding also depends on pane count and zoom, which change without a
    /// rect sync, so `process_pending_resize` re-syncs when it drifts.
    applied_padding: f32,
    /// Currently hovered stacked-pane header: `(node_id, pane_index, over_close)`.
    pub hovered_stack_header: Option<(NodeId, usize, bool)>,
}

/// Outcome of a pane close operation.
pub enum PaneCloseResult {
    /// The entire tab should be closed.
    CloseTab,
    /// A single pane was closed, and remaining panes should be merged.
    Merge,
}

/// Which pane(s) a close operation targets inside a stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneCloseScope {
    Active,
    Stack,
    StackPane(usize),
}

/// Concrete pane close target resolved before a confirmation dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneCloseTarget {
    pub tab_id: TabId,
    pub node_id: NodeId,
    pub scope: PaneCloseScope,
}

impl PaneState {
    /// Creates a new pane state, initializing the BSP tree.
    pub fn new(ctx: &Context) -> Self {
        Self::new_in_dir(ctx, None)
    }

    /// Creates a new pane state, optionally starting its shell in `cwd`.
    pub fn new_in_dir(ctx: &Context, cwd: Option<&str>) -> Self {
        Self::new_inner(
            Arc::clone(&ctx.pty_pool),
            Arc::clone(&ctx.shell),
            false,
            ctx.config.terminal.scrollback_size,
            ctx.glyph_size.0,
            ctx.glyph_size.1,
            ctx.config.pane.padding,
            ctx.config.pane.border,
            ctx.config.window.decorations_state(),
            ctx.config.tab.position,
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            ctx.screen.scale_factor,
            cwd,
        )
    }

    /// Creates a pane state running an explicit program instead of the user shell.
    pub fn new_with_shell(ctx: &Context, shell: Arc<Shell>) -> Self {
        Self::new_inner(
            Arc::clone(&ctx.pty_pool),
            shell,
            false,
            ctx.config.terminal.scrollback_size,
            ctx.glyph_size.0,
            ctx.glyph_size.1,
            ctx.config.pane.padding,
            ctx.config.pane.border,
            ctx.config.window.decorations_state(),
            ctx.config.tab.position,
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            ctx.screen.scale_factor,
            None,
        )
    }

    /// Creates a pane state whose panes all attach to the built-in Linux VM.
    pub fn new_linux(ctx: &Context, shell: Arc<Shell>, guest_cwd: Option<&str>) -> Self {
        Self::new_inner(
            Arc::clone(&ctx.pty_pool),
            shell,
            true,
            ctx.config.terminal.scrollback_size,
            ctx.glyph_size.0,
            ctx.glyph_size.1,
            ctx.config.pane.padding,
            ctx.config.pane.border,
            ctx.config.window.decorations_state(),
            ctx.config.tab.position,
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            ctx.screen.scale_factor,
            guest_cwd,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_inner(
        pool: Arc<ThreadPool>,
        shell: Arc<Shell>,
        is_linux: bool,
        scrollback_size: u64,
        glyph_w: f32,
        glyph_h: f32,
        padding: f32,
        border_style: PaneBorderStyle,
        decorations: DecorationsState,
        tab_bar_position: TabBarPosition,
        logical_width: f32,
        logical_height: f32,
        scale_factor: f32,
        cwd: Option<&str>,
    ) -> Self {
        let left = Self::left(decorations.toolbar, tab_bar_position);
        let right = Self::right_inset(decorations.toolbar, tab_bar_position);
        let top = Self::top(
            decorations.toolbar,
            decorations.custom_buttons,
            tab_bar_position,
        );
        let bottom = Self::bottom_inset(decorations.toolbar, tab_bar_position);
        let bsp = BspTree::new(
            left,
            top,
            (logical_width - left - right).max(0.0),
            (logical_height - top - bottom).max(0.0),
        );

        let policy = PanePadding::new(padding, border_style);
        let total_panes = bsp.iter().count();

        let mut stacks = FxHashMap::default();
        for (id, rect) in bsp.iter() {
            let (cols, rows) = policy.pty_size(&rect, glyph_w, glyph_h, total_panes, false);
            let Ok(pty) = Self::create_pty_in_dir(
                &pool,
                shell.as_ref(),
                is_linux,
                scrollback_size,
                (glyph_w * scale_factor).round().max(1.0),
                (glyph_h * scale_factor).round().max(1.0),
                (cols, rows),
                cwd,
            )
            .map_err(|err| {
                error!(error = %err, "failed to create pty for the pane");
                err
            }) else {
                continue;
            };
            stacks.insert(id, PaneStack::new(rect, pty, cols, rows));
        }

        Self {
            focused: bsp.root_id(),
            zoomed: None,
            broadcast: false,
            stacks,
            bsp,
            pool,
            shell,
            is_linux,
            scrollback_size,
            glyph_w,
            glyph_h,
            scale_factor,
            last_pty_resize: Instant::now(),
            pending_resize: false,
            padding: policy,
            applied_padding: policy.effective(total_panes, false),
            hovered_stack_header: None,
        }
    }

    pub fn set_padding(&mut self, padding: f32) {
        self.padding = self.padding.with_base(padding);
        self.sync_rects_inner(true);
    }

    /// Updates the border style.
    pub fn set_border_style(&mut self, border_style: PaneBorderStyle) {
        self.padding = self.padding.with_border(border_style);
        self.sync_rects_inner(true);
    }

    /// Rebuilds `self.stacks` and spawns PTYs for a restored BSP tree layout,
    /// reusing the initial root PTY for the first leaf to avoid spawning an
    /// unnecessary extra shell.
    pub fn sync_restored_layout(
        &mut self,
        leaves: &[(NodeId, usize, usize, Vec<Option<String>>)],
        focused_leaf: usize,
    ) {
        if leaves.is_empty() {
            return;
        }
        let mut reused_pty = self
            .stacks
            .drain()
            .next()
            .and_then(|(_, mut s)| s.panes.drain(..).next())
            .and_then(|p| p.pty);

        let rects: FxHashMap<NodeId, Rect> = self.bsp.iter().collect();
        // Size every restored pane for the final layout, not the empty one
        // `self.stacks` holds while it is being rebuilt.
        let policy = self.padding;
        let total_panes: usize = leaves.iter().map(|(_, count, _, _)| (*count).max(1)).sum();
        let root = rects.get(&self.bsp.root_id()).copied();
        for (leaf_id, stack_count, active_stack, cwds) in leaves {
            let Some(&rect) = rects.get(leaf_id) else {
                continue;
            };
            let count = (*stack_count).max(1);
            let content = frame_content_rect(
                rect,
                root.unwrap_or(rect),
                count,
                *active_stack,
                false,
                policy.border(),
                total_panes,
            );
            let (cols, rows) =
                policy.pty_size(&content, self.glyph_w, self.glyph_h, total_panes, false);
            let mut panes = Vec::with_capacity(count);
            for stack_idx in 0..count {
                let cwd = cwds
                    .get(stack_idx)
                    .and_then(|c| c.as_deref())
                    .filter(|p| self.is_linux || Path::new(p).is_dir());
                let pty = if let Some(existing) = reused_pty.take() {
                    let _ = self.pool.resize(&existing, cols, rows);
                    Some(existing)
                } else {
                    Self::create_pty_in_dir(
                        &self.pool,
                        self.shell.as_ref(),
                        self.is_linux,
                        self.scrollback_size,
                        (self.glyph_w * self.scale_factor).round().max(1.0),
                        (self.glyph_h * self.scale_factor).round().max(1.0),
                        (cols, rows),
                        cwd,
                    )
                    .map_err(|err| {
                        error!(error = %err, "failed to create pty for restored pane");
                        err
                    })
                    .ok()
                };
                if let Some(pty) = pty {
                    panes.push(Pane::new(Some(pty)));
                }
            }
            if !panes.is_empty() {
                let active = (*active_stack).min(panes.len().saturating_sub(1));
                self.stacks.insert(
                    *leaf_id,
                    PaneStack {
                        bounds: rect,
                        panes,
                        active,
                        pty_cols: cols,
                        pty_rows: rows,
                    },
                );
            }
        }

        if let Some((target_leaf, _, _, _)) = leaves.get(focused_leaf).or_else(|| leaves.first()) {
            self.focused = *target_leaf;
        }
        self.sync_rects_inner(true);
    }

    /// Replaces the shell and restarts every pane across this tab's BSP tree
    /// and stacks while preserving all split ratios, stack counts, and focus.
    pub fn restart_all_panes(&mut self, new_shell: Arc<Shell>) {
        self.shell = new_shell;
        let policy = self.padding;
        let total_panes = self.total_panes().max(1);
        let root = self.bsp.get_rect(self.bsp.root_id());
        let zoomed = self.zoomed.is_some();
        let is_linux = self.is_linux;
        for stack in self.stacks.values_mut() {
            let count = stack.panes.len().max(1);
            let cwds: Vec<Option<String>> = stack
                .panes
                .iter()
                .map(|pane| {
                    let pty = pane.pty.as_ref()?;
                    let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                    let dir = sb.working_dir()?;
                    (is_linux || Path::new(&dir).is_dir()).then_some(dir)
                })
                .collect();
            let content = frame_content_rect(
                stack.bounds,
                root.unwrap_or(stack.bounds),
                count,
                stack.active,
                zoomed,
                policy.border(),
                total_panes,
            );
            let (cols, rows) =
                policy.pty_size(&content, self.glyph_w, self.glyph_h, total_panes, zoomed);
            let mut new_panes = Vec::with_capacity(count);
            for stack_idx in 0..count {
                let cwd = cwds.get(stack_idx).and_then(|c| c.as_deref());
                let pty = Self::create_pty_in_dir(
                    &self.pool,
                    self.shell.as_ref(),
                    is_linux,
                    self.scrollback_size,
                    (self.glyph_w * self.scale_factor).round().max(1.0),
                    (self.glyph_h * self.scale_factor).round().max(1.0),
                    (cols, rows),
                    cwd,
                )
                .map_err(|err| {
                    error!(error = %err, "failed to recreate pty on linux VM restart");
                    err
                })
                .ok();
                new_panes.push(Pane::new(pty));
            }
            stack.panes = new_panes;
            stack.pty_cols = cols;
            stack.pty_rows = rows;
        }
        self.sync_rects_inner(true);
    }

    pub fn padding(&self) -> f32 {
        self.padding
            .effective(self.total_panes(), self.zoomed.is_some())
    }

    /// Configured padding.
    pub fn base_padding(&self) -> f32 {
        self.padding.base()
    }

    /// Binary name of the shell spawned for new panes (e.g. `fish`).
    /// Used as the pane title fallback until the shell publishes its
    /// first OSC 0/2 title, so panes never sit on the generic product name.
    pub fn shell_name(&self) -> &str {
        &self.shell.shell_name
    }

    pub fn is_linux(&self) -> bool {
        self.is_linux
    }

    pub fn glyph_w(&self) -> f32 {
        self.glyph_w
    }

    pub fn glyph_h(&self) -> f32 {
        self.glyph_h
    }

    /// Returns the shell-reported working directory (OSC 7) of the active pane
    /// in the specified stack (defaulting to the focused stack).
    pub fn working_dir_of(&self, id: Option<NodeId>) -> Option<String> {
        let target = id.unwrap_or(self.focused);
        let stack = self.stacks.get(&target)?;
        let pty = stack.panes.get(stack.active)?.pty.as_ref()?;
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let dir = sb.working_dir()?;
        if self.is_linux {
            Some(dir)
        } else {
            Path::new(&dir).is_dir().then_some(dir)
        }
    }

    /// Returns the shell-reported working directory (OSC 7) of the focused pane.
    pub fn focused_working_dir(&self) -> Option<String> {
        self.working_dir_of(None)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_pty_in_dir(
        pool: &Arc<ThreadPool>,
        shell: &Shell,
        is_linux: bool,
        scrollback_size: u64,
        glyph_w: f32,
        glyph_h: f32,
        (cols, rows): (u16, u16),
        cwd: Option<&str>,
    ) -> Result<PtyHandle> {
        if is_linux {
            let mut args = shell.args.clone();
            if let Some(guest_dir) = cwd.filter(|d| !d.trim().is_empty()) {
                args.push("--cwd".to_owned());
                args.push(guest_dir.to_owned());
            }
            return pool.create_pty_in_dir(
                (&shell.command, &args, &shell.envs),
                shell.login,
                (cols, rows),
                scrollback_size,
                (glyph_w, glyph_h),
                None,
            );
        }
        pool.create_pty_in_dir(
            (&shell.command, &shell.args, &shell.envs),
            shell.login,
            (cols, rows),
            scrollback_size,
            (glyph_w, glyph_h),
            cwd,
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
        let was_zoomed = self.zoomed.take().is_some();
        if self.stacks.len() < 2 {
            return false;
        }

        let moved = self
            .bsp
            .navigate(self.focused, direction)
            .map(|focused| {
                let dirty = self.focused != focused;
                self.focused = focused;
                dirty
            })
            .unwrap_or(false);
        if was_zoomed {
            self.sync_rects_inner(true);
        }
        moved || was_zoomed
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
        let was_zoomed = self.zoomed.take().is_some();
        if self.stacks.len() < 2 {
            return false;
        }

        let dirty = self.bsp.resize(self.focused, direction, step_size as _);
        if dirty || was_zoomed {
            self.sync_rects_inner(was_zoomed);
        }
        dirty || was_zoomed
    }

    /// Resizes a specific leaf node.
    pub fn resize_delta(&mut self, leaf_id: NodeId, direction: Direction, delta: f32) -> bool {
        let was_zoomed = self.zoomed.take().is_some();
        if self.stacks.len() < 2 {
            return false;
        }
        let dirty = self.bsp.resize(leaf_id, direction, delta);
        if dirty || was_zoomed {
            self.sync_rects_inner(was_zoomed);
        }
        dirty || was_zoomed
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
        self.sync_rects_inner(false);
    }

    /// Flush the final PTY resize unconditionally (used at drag end).
    pub fn flush_pty_resize(&mut self) {
        self.sync_rects_inner(true);
    }

    fn sync_rects_inner(&mut self, force_resize: bool) {
        let valid_ids: FxHashSet<NodeId> = self.bsp.iter().map(|(id, _)| id).collect();
        self.stacks.retain(|id, _| valid_ids.contains(id));

        let policy = self.padding;
        let total_panes = self.total_panes();
        let zoomed_id = self.zoomed;
        let zoomed = zoomed_id.is_some();
        let root_rect = self.bsp.get_rect(self.bsp.root_id());
        let throttle = Duration::from_millis(resize_throttle_ms(
            self.stacks.values().map(|s| s.panes.len()).sum(),
        ));
        let can_resize = force_resize || self.last_pty_resize.elapsed() >= throttle;
        let mut had_size_change = false;
        self.bsp.iter().for_each(|(id, bsp_rect)| {
            // A zoomed pane occupies the entire tab root area so its terminal
            // grid reflows and the shell receives the zoomed window dimensions.
            let rect = if zoomed_id == Some(id) {
                root_rect.unwrap_or(bsp_rect)
            } else {
                bsp_rect
            };
            let content = frame_content_rect(
                rect,
                root_rect.unwrap_or(rect),
                self.stacks.get(&id).map_or(1, |stack| stack.panes.len()),
                self.stacks.get(&id).map_or(0, |stack| stack.active),
                zoomed,
                policy.border(),
                total_panes,
            );
            if let Some(stack) = self.stacks.get_mut(&id) {
                let (cols, rows) =
                    policy.pty_size(&content, self.glyph_w, self.glyph_h, total_panes, zoomed);
                if stack.pty_cols != cols || stack.pty_rows != rows {
                    had_size_change = true;
                    if can_resize {
                        for pane in &mut stack.panes {
                            if let Some(pty) = &mut pane.pty {
                                pty.scroll_accum.set(0.0);
                                pty.scroll_target.set(None);
                                if let Err(err) = self.pool.resize(pty, cols, rows) {
                                    error!(error = %err, cols, rows, "failed to resize pty");
                                }
                            }
                        }
                        stack.pty_cols = cols;
                        stack.pty_rows = rows;
                    }
                }
                stack.bounds = rect;
            } else {
                let (cols, rows) =
                    policy.pty_size(&content, self.glyph_w, self.glyph_h, total_panes, zoomed);
                self.stacks.insert(id, PaneStack::empty(rect, cols, rows));
            }
        });
        self.applied_padding = policy.effective(total_panes, zoomed);
        if can_resize {
            self.last_pty_resize = Instant::now();
            self.pending_resize = false;
        } else if had_size_change {
            self.pending_resize = true;
        }
    }

    /// Updates glyph metrics (e.g. after font size change) and resizes PTYs.
    pub fn set_glyph_metrics(&mut self, glyph_w: f32, glyph_h: f32) {
        self.glyph_w = glyph_w;
        self.glyph_h = glyph_h;
        self.last_pty_resize = Instant::now();
        self.pending_resize = false;
        let policy = self.padding;
        let total_panes = self.total_panes();
        let zoomed_id = self.zoomed;
        let zoomed = zoomed_id.is_some();
        let root_rect = self.bsp.get_rect(self.bsp.root_id());
        for (&node_id, stack) in &mut self.stacks {
            let rect = if zoomed_id == Some(node_id) {
                root_rect.unwrap_or(stack.bounds)
            } else {
                stack.bounds
            };
            let content = frame_content_rect(
                rect,
                root_rect.unwrap_or(rect),
                stack.panes.len(),
                stack.active,
                zoomed,
                policy.border(),
                total_panes,
            );
            let (cols, rows) = policy.pty_size(&content, glyph_w, glyph_h, total_panes, zoomed);
            if stack.pty_cols != cols || stack.pty_rows != rows {
                for pane in &mut stack.panes {
                    if let Some(pty) = &mut pane.pty
                        && let Err(err) = self.pool.resize(pty, cols, rows)
                    {
                        error!(error = %err, cols, rows, "failed to resize pty");
                    }
                }
                stack.pty_cols = cols;
                stack.pty_rows = rows;
            }
        }
        self.applied_padding = policy.effective(total_panes, zoomed);
    }

    /// Processes any PTY resize that was deferred during a resize burst.
    ///
    /// Call this periodically (e.g. before each frame) to ensure that a
    /// throttled resize is eventually applied once the throttle period
    /// has elapsed, even if no further resize events arrive.
    pub fn process_pending_resize(&mut self) -> bool {
        // Re-sync if the applied padding drifts so PTY sizes always match the
        // drawn content area.
        if (self.padding() - self.applied_padding).abs() > f32::EPSILON {
            self.sync_rects_inner(true);
        }
        let throttle = Duration::from_millis(resize_throttle_ms(
            self.stacks.values().map(|s| s.panes.len()).sum(),
        ));
        if self.pending_resize && self.last_pty_resize.elapsed() >= throttle {
            self.sync_rects();
        }
        self.pending_resize
    }

    /// Swaps the focused pane with an adjacent neighbor.
    pub fn swap(&mut self, direction: Direction) -> bool {
        let was_zoomed = self.zoomed.take().is_some();
        if self.stacks.len() < 2 {
            return false;
        }

        let swapped = self
            .bsp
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
            .unwrap_or(false);
        if swapped || was_zoomed {
            self.sync_rects_inner(true);
        }
        swapped || was_zoomed
    }

    /// Splits the specified pane.
    pub fn split(&mut self, id: Option<NodeId>, split: Split) {
        self.zoomed = None;
        let policy = self.padding;
        // Size every PTY for the layout *after* the split: a multi-pane
        // layout must never start at single-pane padding.
        let total_panes = self.total_panes() + 1;
        let id = id.unwrap_or(self.focused);
        let cwd = self.working_dir_of(Some(id));
        let new_id = self.bsp.split(id, split);

        let first_id = self.bsp.sibling(new_id).unwrap();

        let old_stack = self.stacks.remove(&id);

        if let Some(mut stack) = old_stack {
            stack.bounds = self.bsp.get_rect(first_id).unwrap_or_default();
            self.stacks.insert(first_id, stack);
        } else {
            let rect = self.bsp.get_rect(first_id).unwrap_or_default();
            let (cols, rows) =
                policy.pty_size(&rect, self.glyph_w, self.glyph_h, total_panes, false);
            self.stacks
                .insert(first_id, PaneStack::empty(rect, cols, rows));
        }

        if let Some(stack) = self.stacks.get_mut(&first_id) {
            let (cols, rows) = policy.pty_size(
                &stack.bounds,
                self.glyph_w,
                self.glyph_h,
                total_panes,
                false,
            );
            for pane in &mut stack.panes {
                if let Some(pty) = &mut pane.pty
                    && let Err(err) = self.pool.resize(pty, cols, rows)
                {
                    error!(error = %err, cols, rows, "failed to resize pty on split");
                }
            }
            stack.pty_cols = cols;
            stack.pty_rows = rows;
        }

        let rect = self.bsp.get_rect(new_id).unwrap_or_default();
        let (cols, rows) = policy.pty_size(&rect, self.glyph_w, self.glyph_h, total_panes, false);
        let Ok(pty) = Self::create_pty_in_dir(
            &self.pool,
            self.shell.as_ref(),
            self.is_linux,
            self.scrollback_size,
            (self.glyph_w * self.scale_factor).round().max(1.0),
            (self.glyph_h * self.scale_factor).round().max(1.0),
            (cols, rows),
            cwd.as_deref(),
        )
        .map_err(|err| {
            error!(error = %err, "failed to create pty on split");
            err
        }) else {
            return;
        };
        self.stacks
            .insert(new_id, PaneStack::new(rect, pty, cols, rows));

        self.focused = new_id;
        self.zoomed = None;
        // Re-derive every stack from the final layout.
        self.sync_rects_inner(true);
    }

    /// Toggles zoom for the specified pane.
    pub fn zoom(&mut self, id: Option<NodeId>) -> bool {
        if self.stacks.len() < 2 {
            return false;
        }

        if let Some(zoomed) = self.zoomed {
            self.zoomed = None;
            self.focused = zoomed;
            // A zoomed pane hides its frame, so its padding changes with it.
            self.sync_rects_inner(true);
            return true;
        }

        let id = id.unwrap_or(self.focused);
        self.zoomed = Some(id);
        self.focused = id;
        self.sync_rects_inner(true);
        true
    }

    /// Closes a pane or stack using a target resolved before a modal prompt.
    pub fn close_target(&mut self, node_id: NodeId, scope: PaneCloseScope) -> PaneCloseResult {
        match scope {
            PaneCloseScope::Active => self.close(Some(node_id)),
            PaneCloseScope::Stack => self.close_stack(Some(node_id)),
            PaneCloseScope::StackPane(index) => self.stack_close_at(node_id, index),
        }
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
            error!(error = %err, "failed to close pty");
        }

        stack.active %= stack.panes.len();
        // The pane count just dropped: re-layout remaining panes.
        self.sync_rects_inner(true);
        PaneCloseResult::Merge
    }

    /// Deletes the entire pane stack and removes it from the BSP tree.
    pub fn close_stack(&mut self, id: Option<NodeId>) -> PaneCloseResult {
        self.zoomed = None;
        let target = id.unwrap_or(self.focused);

        if let Some(stack) = self.stacks.get(&target) {
            for pty in stack.panes.iter().filter_map(|p| p.pty.as_ref()) {
                if let Err(err) = self.pool.close(pty) {
                    error!(error = %err, "failed to close pty on stack");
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
        let target = id.unwrap_or(self.focused);
        let has_other_stacked = self.stacks.get(&target).is_some_and(|s| s.panes.len() > 1);
        if self.stacks.len() < 2 && !has_other_stacked {
            return false;
        }

        self.focused = target;
        self.bsp.begin_batch();

        let valid_ids_before: FxHashSet<NodeId> = self.stacks.keys().copied().collect();
        for id in valid_ids_before {
            if id != self.focused {
                if let Some(stack) = self.stacks.get(&id) {
                    for pty in stack.panes.iter().filter_map(|p| p.pty.as_ref()) {
                        if let Err(err) = self.pool.close(pty) {
                            error!(error = %err, "failed to close pty on close others");
                        }
                    }
                }

                self.bsp.delete(id);
            }
        }

        self.bsp.end_batch();

        let valid_ids: FxHashSet<NodeId> = self.bsp.iter().map(|(id, _)| id).collect();
        self.stacks.retain(|id, _| valid_ids.contains(id));

        if let Some(stack) = self.stacks.get_mut(&self.focused) {
            stack.bounds = self.bsp.get_rect(self.focused).unwrap_or_default();
            stack.panes.swap(0, stack.active);
            stack.panes.truncate(1);
            stack.active = 0;
        }

        // Only one pane is left: re-derive sizes for the single-pane layout.
        self.sync_rects_inner(true);
        true
    }

    /// Updates the layout based on new screen dimensions.
    pub fn update(
        &mut self,
        screen: &Screen,
        show_toolbar: bool,
        custom_buttons: bool,
        tab_bar_position: TabBarPosition,
    ) {
        self.scale_factor = screen.scale_factor;
        let left = Self::left(show_toolbar, tab_bar_position);
        let right = Self::right_inset(show_toolbar, tab_bar_position);
        let top = Self::top(show_toolbar, custom_buttons, tab_bar_position);
        let bottom = Self::bottom_inset(show_toolbar, tab_bar_position);
        self.bsp.relayout(
            left,
            top,
            (screen.logical_width() - left - right).max(0.0),
            (screen.logical_height() - top - bottom).max(0.0),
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
        let was_zoomed = self.zoomed.take().is_some();
        if self.stacks.len() < 2 {
            self.broadcast = false;
            return;
        }

        self.broadcast = !self.broadcast;
        if was_zoomed {
            self.sync_rects_inner(true);
        }
    }

    /// Adds a new terminal pane to the stack at the specified location.
    pub fn stack_add(&mut self, id: Option<NodeId>) -> bool {
        self.zoomed = None;
        let policy = self.padding;
        // Size the new pane for the layout *after* it is added.
        let total_panes = self.total_panes() + 1;
        let target = id.unwrap_or(self.focused);
        let cwd = self.working_dir_of(Some(target));
        let Some(stack) = self.stacks.get_mut(&target) else {
            return false;
        };
        self.focused = target;
        let new_len = stack.panes.len() + 1;
        let root = self
            .bsp
            .get_rect(self.bsp.root_id())
            .unwrap_or(stack.bounds);
        let content = frame_content_rect(
            stack.bounds,
            root,
            new_len,
            new_len - 1,
            false,
            policy.border(),
            total_panes,
        );
        let (cols, rows) =
            policy.pty_size(&content, self.glyph_w, self.glyph_h, total_panes, false);
        stack.panes.push(Pane::new(
            Self::create_pty_in_dir(
                &self.pool,
                self.shell.as_ref(),
                self.is_linux,
                self.scrollback_size,
                (self.glyph_w * self.scale_factor).round().max(1.0),
                (self.glyph_h * self.scale_factor).round().max(1.0),
                (cols, rows),
                cwd.as_deref(),
            )
            .map_err(|err| {
                error!(error = %err, "failed to create pty for the first pane");
                err
            })
            .ok(),
        ));
        stack.active = stack.panes.len() - 1;
        // Re-derive every stack from the final layout.
        self.sync_rects_inner(true);
        true
    }

    /// Cycles focus between panes within the active stack (wrapping around).
    pub fn stack_activate(&mut self, direction: Direction) -> bool {
        let was_zoomed = self.zoomed.take().is_some();
        let Some(stack) = self.stacks.get_mut(&self.focused) else {
            return false;
        };
        let len = stack.panes.len();
        if len < 2 {
            if was_zoomed {
                self.sync_rects_inner(true);
            }
            return was_zoomed;
        }

        let changed = match direction {
            Direction::Down | Direction::Right => {
                stack.active = (stack.active + 1) % len;
                true
            },
            Direction::Up | Direction::Left => {
                stack.active = (stack.active + len - 1) % len;
                true
            },
        };
        if was_zoomed {
            self.sync_rects_inner(true);
        }
        changed || was_zoomed
    }

    /// Returns the terminal content rectangle for a pane stack, inset
    /// vertically by stacked pane header strips and horizontally by the frame
    /// border inset when multiple panes are drawn in a titled frame.
    pub fn stack_content_rect(&self, node_id: NodeId) -> Option<Rect> {
        let stack = self.stacks.get(&node_id)?;
        let root = self
            .bsp
            .get_rect(self.bsp.root_id())
            .unwrap_or(stack.bounds);
        let zoomed = self.zoomed.is_some();
        Some(frame_content_rect(
            stack.bounds,
            root,
            stack.panes.len(),
            stack.active,
            zoomed,
            self.padding.border(),
            self.total_panes(),
        ))
    }

    /// Returns `Some((pane_index, over_close))` when `(logical_x, logical_y)`
    /// lies inside a stacked-pane header strip of `node_id`.
    pub fn stack_header_hit(
        &self,
        node_id: NodeId,
        logical_x: f32,
        logical_y: f32,
    ) -> Option<(usize, bool)> {
        if self.zoomed.is_some() {
            return None;
        }
        let stack = self.stacks.get(&node_id)?;
        let num = stack.panes.len();
        if num < 2 {
            return None;
        }
        let root = self
            .bsp
            .get_rect(self.bsp.root_id())
            .unwrap_or(stack.bounds);
        let boxed = frame_box_rect(
            stack.bounds,
            root,
            self.padding.border(),
            self.total_panes(),
            false,
        );
        if logical_x < boxed.x || logical_x > boxed.x + boxed.w {
            return None;
        }
        let top_h = (stack.active + 1) as f32 * PANE_STACK_OFFSET;
        let bottom_count = num - 1 - stack.active;
        let bottom_h = bottom_count as f32 * PANE_STACK_OFFSET;

        let idx = if logical_y >= boxed.y && logical_y < boxed.y + top_h {
            let i = ((logical_y - boxed.y) / PANE_STACK_OFFSET).floor() as usize;
            Some(i.min(stack.active))
        } else if bottom_count > 0
            && logical_y >= boxed.y + boxed.h - bottom_h
            && logical_y <= boxed.y + boxed.h
        {
            let rel = logical_y - (boxed.y + boxed.h - bottom_h);
            let offset = (rel / PANE_STACK_OFFSET).floor() as usize;
            Some((stack.active + 1 + offset).min(num - 1))
        } else {
            None
        }?;

        let close_left = boxed.x + boxed.w - 28.0;
        let close_right = boxed.x + boxed.w - 4.0;
        let over_close = logical_x >= close_left && logical_x <= close_right;
        Some((idx, over_close))
    }

    /// Updates `hovered_stack_header` from logical pointer coordinates.
    /// Returns `true` when the hovered header or close-button state changed.
    pub fn update_stack_hover(&mut self, logical_x: f32, logical_y: f32) -> bool {
        let next = self.find(logical_x, logical_y).and_then(|node_id| {
            self.stack_header_hit(node_id, logical_x, logical_y)
                .map(|(idx, over_close)| (node_id, idx, over_close))
        });
        if self.hovered_stack_header != next {
            self.hovered_stack_header = next;
            true
        } else {
            false
        }
    }

    /// Closes a specific pane index inside a stack (used by the header `×` button).
    pub fn stack_close_at(&mut self, node_id: NodeId, index: usize) -> PaneCloseResult {
        self.hovered_stack_header = None;
        self.zoomed = None;
        let Some(stack) = self.stacks.get_mut(&node_id) else {
            return PaneCloseResult::CloseTab;
        };
        if stack.panes.len() < 2 {
            return self.close_stack(Some(node_id));
        }
        if index >= stack.panes.len() {
            return PaneCloseResult::Merge;
        }
        if let Some(pty) = stack.panes.remove(index).pty
            && let Err(err) = self.pool.close(&pty)
        {
            error!(error = %err, "failed to close stacked pty");
        }
        if stack.active >= stack.panes.len() {
            stack.active = stack.panes.len() - 1;
        } else if index < stack.active {
            stack.active -= 1;
        }
        self.focused = node_id;
        self.sync_rects_inner(true);
        PaneCloseResult::Merge
    }

    /// If `logical_y` falls on a stacked pane header strip in `node_id`,
    /// activates that pane in the stack and returns `Some(index)`.
    pub fn stack_select_at(&mut self, node_id: NodeId, logical_y: f32) -> Option<usize> {
        if self.zoomed.is_some() {
            return None;
        }
        let total_panes = self.total_panes();
        let border = self.padding.border();
        let root = self.bsp.get_rect(self.bsp.root_id());
        let stack = self.stacks.get_mut(&node_id)?;
        let num = stack.panes.len();
        if num < 2 {
            return None;
        }
        let boxed = frame_box_rect(
            stack.bounds,
            root.unwrap_or(stack.bounds),
            border,
            total_panes,
            false,
        );
        let top_h = (stack.active + 1) as f32 * PANE_STACK_OFFSET;
        let bottom_count = num - 1 - stack.active;
        let bottom_h = bottom_count as f32 * PANE_STACK_OFFSET;

        let target_idx = if logical_y >= boxed.y && logical_y < boxed.y + top_h {
            let idx = ((logical_y - boxed.y) / PANE_STACK_OFFSET).floor() as usize;
            Some(idx.min(stack.active))
        } else if bottom_count > 0
            && logical_y >= boxed.y + boxed.h - bottom_h
            && logical_y <= boxed.y + boxed.h
        {
            let rel = logical_y - (boxed.y + boxed.h - bottom_h);
            let offset = (rel / PANE_STACK_OFFSET).floor() as usize;
            Some((stack.active + 1 + offset).min(num - 1))
        } else {
            None
        }?;

        self.focused = node_id;
        stack.active = target_idx;
        Some(target_idx)
    }

    /// Returns the logical X coordinate where panes start.
    pub fn left(show_toolbar: bool, tab_bar_position: TabBarPosition) -> f32 {
        if show_toolbar && matches!(tab_bar_position, TabBarPosition::Left) {
            SIDEBAR_WIDTH
        } else {
            0.0
        }
    }

    /// Returns the logical right inset reserved for a right-docked tab bar.
    pub fn right_inset(show_toolbar: bool, tab_bar_position: TabBarPosition) -> f32 {
        if show_toolbar && matches!(tab_bar_position, TabBarPosition::Right) {
            SIDEBAR_WIDTH
        } else {
            0.0
        }
    }

    /// Returns the logical Y coordinate where panes start.
    pub fn top(show_toolbar: bool, custom_buttons: bool, tab_bar_position: TabBarPosition) -> f32 {
        if show_toolbar && !matches!(tab_bar_position, TabBarPosition::Top) {
            #[cfg(target_os = "macos")]
            if custom_buttons && !matches!(tab_bar_position, TabBarPosition::Left) {
                // Native macOS traffic lights always sit at the window's top-left,
                // so keep panes clear of them for bottom/right tab bars too.
                return TOOLBAR_HEIGHT;
            }
            0.0
        } else if show_toolbar || custom_buttons {
            TOOLBAR_HEIGHT
        } else {
            0.0
        }
    }

    /// Returns the logical bottom inset reserved for a bottom-docked tab bar.
    pub fn bottom_inset(show_toolbar: bool, tab_bar_position: TabBarPosition) -> f32 {
        if show_toolbar && matches!(tab_bar_position, TabBarPosition::Bottom) {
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
    fn new(bounds: Rect, pty: PtyHandle, pty_cols: u16, pty_rows: u16) -> Self {
        Self {
            bounds,
            panes: vec![Pane::new(Some(pty))],
            active: 0,
            pty_cols,
            pty_rows,
        }
    }

    fn empty(bounds: Rect, pty_cols: u16, pty_rows: u16) -> Self {
        Self {
            bounds,
            panes: vec![Pane::new(None)],
            active: 0,
            pty_cols,
            pty_rows,
        }
    }
}

impl Pane {
    fn new(pty: Option<PtyHandle>) -> Self {
        Self { pty }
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
        thread::available_parallelism()
            .map(|n| n.get() as u64)
            .unwrap_or(4)
    })
}

/// Padding applied inside a pane. The configured padding is used directly for
/// every border style and pane count so framed/stacked panes do not silently
/// inflate the configured spacing.
pub fn pane_content_padding(
    base: f32,
    _total_panes: usize,
    _zoomed: bool,
    _border: PaneBorderStyle,
) -> f32 {
    base
}

/// Padding policy for a pane layout: the configured padding together with
/// the border style.
///
/// Every PTY sizing call goes through [`PanePadding::pty_size`] so the grid
/// and rendered viewport always use the same configured padding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanePadding {
    base: f32,
    border: PaneBorderStyle,
}

impl PanePadding {
    pub fn new(base: f32, border: PaneBorderStyle) -> Self {
        Self { base, border }
    }

    /// Configured padding.
    pub fn base(&self) -> f32 {
        self.base
    }

    pub fn border(&self) -> PaneBorderStyle {
        self.border
    }

    pub fn with_base(&self, base: f32) -> Self {
        Self { base, ..*self }
    }

    pub fn with_border(&self, border: PaneBorderStyle) -> Self {
        Self { border, ..*self }
    }

    /// Padding applied inside panes for the given layout state.
    pub fn effective(&self, total_panes: usize, zoomed: bool) -> f32 {
        pane_content_padding(self.base, total_panes, zoomed, self.border)
    }

    /// PTY grid size for `rect` under the given layout state.
    pub fn pty_size(
        &self,
        rect: &Rect,
        glyph_w: f32,
        glyph_h: f32,
        total_panes: usize,
        zoomed: bool,
    ) -> (u16, u16) {
        calculate_pty_size(rect, glyph_w, glyph_h, self.effective(total_panes, zoomed))
    }
}

/// Returns the frame border insets `(left, top, right, bottom)` applied to a
/// stack when a frame/outline border is drawn around multiple panes. The
/// configured padding is measured inside this border edge on every side so
/// terminal text never touches or overlaps the frame/title.
fn frame_insets(
    bounds: Rect,
    root: Rect,
    border: PaneBorderStyle,
    total_panes: usize,
    zoomed: bool,
) -> (f32, f32, f32, f32) {
    if total_panes < 2
        || zoomed
        || !matches!(border, PaneBorderStyle::Frame | PaneBorderStyle::Outline)
    {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let gap = PANE_OUTER_GAP;
    let inner = gap * 0.5;
    let is_left_edge = (bounds.x - root.x).abs() < 1.0;
    let is_top_edge = (bounds.y - root.y).abs() < 1.0;
    let is_right_edge = (bounds.x + bounds.w - (root.x + root.w)).abs() < 1.0;
    let is_bottom_edge = (bounds.y + bounds.h - (root.y + root.h)).abs() < 1.0;
    (
        if is_left_edge { gap } else { inner },
        if is_top_edge { gap } else { inner },
        if is_right_edge { gap } else { inner },
        if is_bottom_edge { gap } else { inner },
    )
}

/// Returns the drawn border box for a stack: framed/outline layouts inset
/// from the pane bounds, while compact/borderless layouts use the bounds
/// directly.
fn frame_box_rect(
    bounds: Rect,
    root: Rect,
    border: PaneBorderStyle,
    total_panes: usize,
    zoomed: bool,
) -> Rect {
    let (left, top, right, bottom) = frame_insets(bounds, root, border, total_panes, zoomed);
    Rect {
        x: bounds.x + left,
        y: bounds.y + top,
        w: (bounds.w - left - right).max(0.0),
        h: (bounds.h - top - bottom).max(0.0),
    }
}

/// Returns the terminal content rectangle inside a stack: first inset the
/// pane bounds to the drawn frame border (for framed/outline layouts), then
/// reserve stacked-pane header strips. Compact and borderless panes keep
/// their padding inside the pane bounds without any outer frame inset.
fn frame_content_rect(
    bounds: Rect,
    root: Rect,
    num_panes: usize,
    active: usize,
    zoomed: bool,
    border: PaneBorderStyle,
    total_panes: usize,
) -> Rect {
    let framed = frame_box_rect(bounds, root, border, total_panes, zoomed);
    stack_content_rect_for(framed, num_panes, active, zoomed)
}

/// Computes the active terminal content rectangle inside a pane stack's outer
/// `bounds`, reserving `PANE_STACK_OFFSET` per header strip above and below
/// when `num_panes > 1` and not zoomed.
pub fn stack_content_rect_for(bounds: Rect, num_panes: usize, active: usize, zoomed: bool) -> Rect {
    if num_panes <= 1 || zoomed {
        return bounds;
    }
    let active = active.min(num_panes - 1);
    // Trim 6px from the top inset so the active header sits tightly above its
    // terminal content instead of stacking header bottom-margin + pane padding.
    let top_inset = ((active + 1) as f32 * PANE_STACK_OFFSET - 6.0).max(0.0);
    let bottom_inset = (num_panes - 1 - active) as f32 * PANE_STACK_OFFSET;
    Rect {
        x: bounds.x,
        y: bounds.y + top_inset,
        w: bounds.w,
        h: (bounds.h - top_inset - bottom_inset).max(0.0),
    }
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

#[cfg(test)]
mod content_padding_tests {
    use navix_bsp_tree::Rect;

    use super::{PanePadding, PaneState, pane_content_padding};
    use crate::{
        gui::uniforms::{SIDEBAR_WIDTH, TOOLBAR_HEIGHT},
        manifest::{PaneBorderStyle, TabBarPosition},
    };

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < f32::EPSILON,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn test_framed_multi_pane_keeps_configured_padding() {
        assert_close(
            pane_content_padding(8.0, 2, false, PaneBorderStyle::Frame),
            8.0,
        );
    }

    #[test]
    fn test_single_pane_keeps_base_padding() {
        // One pane shows no frame and no title.
        assert_close(
            pane_content_padding(8.0, 1, false, PaneBorderStyle::Frame),
            8.0,
        );
    }

    #[test]
    fn test_non_frame_styles_keep_base_padding() {
        for style in [
            PaneBorderStyle::Outline,
            PaneBorderStyle::Compact,
            PaneBorderStyle::Borderless,
        ] {
            assert_close(pane_content_padding(8.0, 3, false, style), 8.0);
        }
    }

    #[test]
    fn test_zoomed_pane_keeps_base_padding() {
        // A zoomed pane hides its frame and title, so it is not frame form.
        assert_close(
            pane_content_padding(8.0, 3, true, PaneBorderStyle::Frame),
            8.0,
        );
    }

    #[test]
    fn test_zero_padding_stays_zero() {
        assert_close(
            pane_content_padding(0.0, 4, false, PaneBorderStyle::Frame),
            0.0,
        );
    }

    fn rect() -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 300.0,
        }
    }

    #[test]
    fn test_pty_size_uses_same_padding_for_framed_and_single_panes() {
        let policy = PanePadding::new(8.0, PaneBorderStyle::Frame);
        let single = policy.pty_size(&rect(), 10.0, 20.0, 1, false);
        let framed = policy.pty_size(&rect(), 10.0, 20.0, 2, false);

        // (400 - 2*8) / 10 and (300 - 2*8) / 20.
        assert_eq!(single, (38, 14));
        assert_eq!(framed, single);
    }

    #[test]
    fn frame_insets_keep_padding_inside_frame_border_on_every_side() {
        use super::frame_content_rect;
        let padding = 8.0;
        let root = Rect {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 600.0,
        };
        let left = Rect {
            x: 0.0,
            y: 0.0,
            w: 500.0,
            h: 600.0,
        };
        let right = Rect {
            x: 500.0,
            y: 0.0,
            w: 500.0,
            h: 600.0,
        };
        for (rect, border_left, border_top, border_right, border_bottom) in [
            (left, 8.0, 8.0, 496.0, 592.0),
            (right, 504.0, 8.0, 992.0, 592.0),
        ] {
            let content = frame_content_rect(rect, root, 1, 0, false, PaneBorderStyle::Frame, 2);
            let inner_left = content.x + padding;
            let inner_top = content.y + padding;
            let inner_right = content.x + content.w - padding;
            let inner_bottom = content.y + content.h - padding;
            assert_close(inner_left - border_left, padding);
            assert_close(inner_top - border_top, padding);
            assert_close(border_right - inner_right, padding);
            assert_close(border_bottom - inner_bottom, padding);
        }

        let compact = frame_content_rect(left, root, 1, 0, false, PaneBorderStyle::Compact, 2);
        assert_close(compact.x, 0.0);
        assert_close(compact.y, 0.0);
        assert_close(compact.w, 500.0);
        assert_close(compact.h, 600.0);

        let single = frame_content_rect(left, root, 1, 0, false, PaneBorderStyle::Frame, 1);
        assert_close(single.x, 0.0);
        assert_close(single.y, 0.0);
        assert_close(single.w, 500.0);
        assert_close(single.h, 600.0);
    }

    #[test]
    fn test_pty_size_is_independent_of_border_style_and_pane_count() {
        let framed = PanePadding::new(8.0, PaneBorderStyle::Frame);
        let compact = PanePadding::new(8.0, PaneBorderStyle::Compact);
        let zoomed = framed.pty_size(&rect(), 10.0, 20.0, 2, true);
        let single = framed.pty_size(&rect(), 10.0, 20.0, 1, false);

        assert_eq!(compact.pty_size(&rect(), 10.0, 20.0, 2, false), single);
        assert_eq!(zoomed, single);
    }

    #[test]
    fn hiding_tab_bar_releases_all_tab_bar_content_insets() {
        for position in [
            TabBarPosition::Top,
            TabBarPosition::Bottom,
            TabBarPosition::Left,
            TabBarPosition::Right,
        ] {
            assert_close(PaneState::left(false, position), 0.0);
            assert_close(PaneState::right_inset(false, position), 0.0);
            assert_close(PaneState::top(false, false, position), 0.0);
            assert_close(PaneState::bottom_inset(false, position), 0.0);
        }
        assert_close(PaneState::left(true, TabBarPosition::Left), SIDEBAR_WIDTH);
        assert_close(
            PaneState::right_inset(true, TabBarPosition::Right),
            SIDEBAR_WIDTH,
        );
        assert_close(
            PaneState::bottom_inset(true, TabBarPosition::Bottom),
            TOOLBAR_HEIGHT,
        );
    }

    #[test]
    fn test_macos_native_controls_reserve_top_strip_when_tab_bar_is_not_top() {
        let top = PaneState::top(true, true, TabBarPosition::Top);
        let left = PaneState::top(true, true, TabBarPosition::Left);
        let bottom = PaneState::top(true, true, TabBarPosition::Bottom);
        let right = PaneState::top(true, true, TabBarPosition::Right);
        assert_close(top, TOOLBAR_HEIGHT);
        assert_close(left, 0.0);
        if cfg!(target_os = "macos") {
            assert_close(bottom, TOOLBAR_HEIGHT);
            assert_close(right, TOOLBAR_HEIGHT);
        } else {
            assert_close(bottom, 0.0);
            assert_close(right, 0.0);
        }
    }

    #[test]
    fn test_policy_updates_keep_the_other_field() {
        let policy = PanePadding::new(8.0, PaneBorderStyle::Frame);
        let rebased = policy.with_base(4.0);
        assert_close(rebased.base(), 4.0);
        assert_eq!(rebased.border(), PaneBorderStyle::Frame);

        let restyled = policy.with_border(PaneBorderStyle::Compact);
        assert_close(restyled.base(), 8.0);
        assert_eq!(restyled.border(), PaneBorderStyle::Compact);
        assert_close(restyled.effective(2, false), 8.0);
    }
}
