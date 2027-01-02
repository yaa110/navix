use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use navix_bsp_tree::{Direction, NodeId, Split};
use winit::event_loop::ActiveEventLoop;

use crate::gui::{
    Context,
    render::{Engine, EventListener},
    session,
    widgets::{PANE_BORDER_HIT_AREA, PaneCloseResult, PaneCloseTarget},
};

/// State for an ongoing pane border drag interaction.
#[derive(Debug, Clone)]
pub struct PaneBorderDrag {
    borders: Vec<(NodeId, Direction)>,
    last_x: f32,
    last_y: f32,
    last_render: Instant,
}

/// High-level operations for managing terminal panes and splits.
pub trait PaneOperator {
    fn pane_is_border_dragging(&self) -> bool;
    fn pane_border_drag_begin(
        &mut self,
        split_id: NodeId,
        split: Split,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    );
    fn pane_border_drag_count(&self) -> usize;
    fn pane_border_drag_direction(&self) -> Option<Direction>;
    fn pane_border_drag_end(&mut self);
    fn pane_border_drag_to(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool;
    fn pane_broadcast(&mut self, ctx: &Context);
    fn pane_close_others(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> bool;
    fn pane_close(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> PaneCloseResult;
    fn pane_close_target(&mut self, ctx: &Context, target: PaneCloseTarget) -> PaneCloseResult;
    fn pane_equalize(&mut self, ctx: &Context) -> bool;
    fn pane_focus(&mut self, ctx: &Context, id: NodeId) -> bool;
    fn pane_goto(&mut self, ctx: &Context, direction: Direction) -> bool;
    fn pane_resize(&mut self, ctx: &Context, direction: Direction) -> bool;
    fn pane_split(
        &mut self,
        ctx: &Context,
        split: Split,
        mouse_pos: Option<(usize, usize)>,
    ) -> bool;
    fn pane_stack_activate(&mut self, ctx: &Context, direction: Direction) -> bool;
    fn pane_stack_select_at(&mut self, ctx: &Context, id: NodeId, logical_y: f32) -> bool;
    fn pane_stack_close_at(&mut self, ctx: &Context, id: NodeId, index: usize) -> PaneCloseResult;
    fn pane_stack_update_hover(
        &mut self,
        ctx: &Context,
        logical_x: f32,
        logical_y: f32,
    ) -> (bool, bool);
    fn pane_stack_add(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> bool;
    fn pane_stack_close(
        &mut self,
        ctx: &Context,
        mouse_pos: Option<(usize, usize)>,
    ) -> PaneCloseResult;
    fn pane_swap(&mut self, ctx: &Context, direction: Direction) -> bool;
    fn pane_zoom(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> bool;
    fn close_exited_panes(&mut self, ctx: &Context, event_loop: &dyn ActiveEventLoop) -> bool;
}

impl Engine {
    /// Returns `true` when the selected tab is a Linux Machine tab and the VM
    /// is not yet ready, preventing splits and layout mutations while leaving
    /// normal host tabs unaffected.
    pub(crate) fn is_linux_layout_locked(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            let tab_bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
            let is_linux = tab_bar
                .tabs
                .iter()
                .any(|t| t.id == tab_bar.state.selected && t.is_linux);
            is_linux && !crate::linux_vm::client::is_vm_ready()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

impl PaneOperator for Engine {
    fn pane_stack_activate(&mut self, ctx: &Context, direction: Direction) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .pane_stack_activate(direction);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_stack_select_at(&mut self, ctx: &Context, id: NodeId, logical_y: f32) -> bool {
        if self.is_linux_layout_locked() {
            return false;
        }
        let selected = {
            let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
            tab_bar
                .panes
                .get_mut(&tab_bar.state.selected)
                .and_then(|pane_state| pane_state.stack_select_at(id, logical_y))
        };
        if selected.is_some() {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
            true
        } else {
            false
        }
    }

    fn pane_stack_close_at(&mut self, ctx: &Context, id: NodeId, index: usize) -> PaneCloseResult {
        self.renderer.on_escape(ctx, &self.device, &self.queue);
        let res = {
            let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
            tab_bar
                .panes
                .get_mut(&tab_bar.state.selected)
                .map(|pane_state| pane_state.stack_close_at(id, index))
                .unwrap_or(PaneCloseResult::CloseTab)
        };
        if matches!(res, PaneCloseResult::Merge) {
            if let Some(pane) = self.renderer.chrome.pipeline.bindings.tab_bar.panes.get(
                &self
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .state
                    .selected,
            ) {
                self.renderer.term.prune_dirty_tracker(pane);
            }
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        res
    }

    fn pane_stack_update_hover(
        &mut self,
        ctx: &Context,
        logical_x: f32,
        logical_y: f32,
    ) -> (bool, bool) {
        let (changed, hovering) = {
            let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
            match tab_bar.panes.get_mut(&tab_bar.state.selected) {
                Some(pane_state) => {
                    let changed = pane_state.update_stack_hover(logical_x, logical_y);
                    (changed, pane_state.hovered_stack_header.is_some())
                },
                None => (false, false),
            }
        };
        if changed {
            let tab_bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
            if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
                self.renderer.text.render_panes(
                    ctx,
                    &self.queue,
                    pane_state,
                    &self.renderer.pane.pipeline.bindings.pane,
                );
            }
        }
        (changed, hovering)
    }

    fn pane_equalize(&mut self, ctx: &Context) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .equalize_panes(ctx.config.pane.equalize_mode);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_goto(&mut self, ctx: &Context, direction: Direction) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .goto_pane(direction);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_resize(&mut self, ctx: &Context, direction: Direction) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .resize_pane(direction, ctx.config.pane.resize_step);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_swap(&mut self, ctx: &Context, direction: Direction) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .swap_pane(direction);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_zoom(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .zoom_pane(mouse_pos);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_focus(&mut self, ctx: &Context, id: NodeId) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .pane_focus(id);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_close(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> PaneCloseResult {
        self.renderer.on_escape(ctx, &self.device, &self.queue);
        let res = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_pane(mouse_pos);
        if matches!(res, PaneCloseResult::Merge) {
            if let Some(pane) = self.renderer.chrome.pipeline.bindings.tab_bar.panes.get(
                &self
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .state
                    .selected,
            ) {
                self.renderer.term.prune_dirty_tracker(pane);
            }
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        res
    }

    fn pane_stack_close(
        &mut self,
        ctx: &Context,
        mouse_pos: Option<(usize, usize)>,
    ) -> PaneCloseResult {
        self.renderer.on_escape(ctx, &self.device, &self.queue);
        let res = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_pane_stack(mouse_pos);
        if matches!(res, PaneCloseResult::Merge) {
            if let Some(pane) = self.renderer.chrome.pipeline.bindings.tab_bar.panes.get(
                &self
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .state
                    .selected,
            ) {
                self.renderer.term.prune_dirty_tracker(pane);
            }
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        res
    }

    fn pane_close_target(&mut self, ctx: &Context, target: PaneCloseTarget) -> PaneCloseResult {
        self.renderer.on_escape(ctx, &self.device, &self.queue);
        let res = {
            let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
            tab_bar
                .panes
                .get_mut(&target.tab_id)
                .map(|pane_state| pane_state.close_target(target.node_id, target.scope))
                .unwrap_or(PaneCloseResult::CloseTab)
        };
        if matches!(res, PaneCloseResult::Merge) {
            if let Some(pane) = self
                .renderer
                .chrome
                .pipeline
                .bindings
                .tab_bar
                .panes
                .get(&target.tab_id)
            {
                self.renderer.term.prune_dirty_tracker(pane);
            }
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        res
    }

    fn pane_stack_add(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .pane_stack_add(mouse_pos);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_close_others(&mut self, ctx: &Context, mouse_pos: Option<(usize, usize)>) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_other_panes(mouse_pos);
        if dirty {
            if let Some(pane) = self.renderer.chrome.pipeline.bindings.tab_bar.panes.get(
                &self
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .state
                    .selected,
            ) {
                self.renderer.term.prune_dirty_tracker(pane);
            }
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_split(
        &mut self,
        ctx: &Context,
        split: Split,
        mouse_pos: Option<(usize, usize)>,
    ) -> bool {
        if self.is_linux_layout_locked() {
            return self.renderer.on_escape(ctx, &self.device, &self.queue);
        }
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .split(mouse_pos, split);
        if dirty {
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn pane_border_drag_begin(
        &mut self,
        split_id: NodeId,
        split: Split,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) {
        if self.is_linux_layout_locked() {
            return;
        }
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get_mut(&tab_bar.state.selected) {
            let mut borders = Vec::new();
            if let Some(info) = pane_state.border_drag_info(split_id, split) {
                borders.push(info);
            }

            let found =
                pane_state.find_borders(logical_mouse_x, logical_mouse_y, PANE_BORDER_HIT_AREA);

            for (id, s) in found {
                if id == split_id {
                    continue;
                }
                if let Some(info) = pane_state.border_drag_info(id, s) {
                    borders.push(info);
                }
            }

            if !borders.is_empty() {
                // Live reflow while dragging: `sync_rects` throttles PTY
                // resizes, but does not suppress them until drag end.
                self.pane_border_drag = Some(PaneBorderDrag {
                    borders,
                    last_x: logical_mouse_x,
                    last_y: logical_mouse_y,
                    last_render: Instant::now(),
                });
            }
        }
    }

    fn pane_border_drag_to(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool {
        if self.is_linux_layout_locked() {
            self.pane_border_drag = None;
            return false;
        }
        let Some(ref mut drag) = self.pane_border_drag else {
            return false;
        };
        let dx = logical_mouse_x - drag.last_x;
        let dy = logical_mouse_y - drag.last_y;
        if dx.abs() < 0.5 && dy.abs() < 0.5 {
            return false;
        }
        let throttle = Duration::from_millis(8); // 125 FPS smooth dragging
        if drag.last_render.elapsed() < throttle {
            return false;
        }

        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get_mut(&tab_bar.state.selected) {
            for &(leaf_id, direction) in &drag.borders {
                let delta = match direction {
                    Direction::Right | Direction::Left => dx,
                    Direction::Up | Direction::Down => dy,
                };
                pane_state.resize_delta(leaf_id, direction, delta);
            }
        }
        drag.last_x = logical_mouse_x;
        drag.last_y = logical_mouse_y;
        drag.last_render = Instant::now();
        self.renderer
            .render_pane_chrome(ctx, &self.device, &self.queue);
        true
    }

    fn pane_border_drag_end(&mut self) {
        let was_dragging = self.pane_border_drag.take().is_some();
        // Flush the deferred PTY resize now that drag has ended.
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get_mut(&tab_bar.state.selected) {
            pane_state.flush_pty_resize();
        }
        if was_dragging {
            session::save_session_async(self);
        }
    }

    fn pane_is_border_dragging(&self) -> bool {
        self.pane_border_drag.is_some()
    }

    fn pane_border_drag_direction(&self) -> Option<Direction> {
        self.pane_border_drag
            .as_ref()
            .and_then(|drag| drag.borders.first())
            .map(|(_, dir)| *dir)
    }

    fn pane_border_drag_count(&self) -> usize {
        self.pane_border_drag
            .as_ref()
            .map(|drag| drag.borders.len())
            .unwrap_or(0)
    }

    fn pane_broadcast(&mut self, ctx: &Context) {
        if self.is_linux_layout_locked() {
            self.renderer.on_escape(ctx, &self.device, &self.queue);
            return;
        }
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .broadcast_panes();
        self.renderer
            .render_pane_chrome(ctx, &self.device, &self.queue);
        self.renderer.on_escape(ctx, &self.device, &self.queue);
    }

    fn close_exited_panes(&mut self, ctx: &Context, _event_loop: &dyn ActiveEventLoop) -> bool {
        let mut closed_any = false;

        // Clean up exited floating pane PTY so it doesn't stay permanently dead.
        if let Some(ref fp_pty) = self.floating_pane_pty
            && fp_pty
                .scrollback
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .is_closed
                .load(Ordering::Acquire)
        {
            self.floating_pane_pty = None;
            let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
            fp.hide();
            self.renderer.floating_pane.update_buffer(&self.queue);
            closed_any = true;
        }

        let bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;

        // Linux Machine panes and tabs only close explicitly — never auto-close
        // them when a VM stops, restarts, or kills their PTY.
        let linux_tabs: rustc_hash::FxHashSet<crate::gui::widgets::TabId> = bar
            .tabs
            .iter()
            .filter(|t| t.is_linux)
            .map(|t| t.id)
            .collect();
        let mut empty_stacks = Vec::new(); // Vec<(TabId, NodeId)>

        for (&tab_id, pane_state) in &mut bar.panes {
            if linux_tabs.contains(&tab_id) {
                continue;
            }
            for (&node_id, stack) in &mut pane_state.stacks {
                let before = stack.panes.len();
                stack.panes.retain(|pane| {
                    !pane.pty.as_ref().is_some_and(|pty| {
                        pty.scrollback
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .is_closed
                            .load(Ordering::Acquire)
                    })
                });
                if stack.panes.len() != before {
                    closed_any = true;
                    if stack.panes.is_empty() {
                        empty_stacks.push((tab_id, node_id));
                    } else if stack.active >= stack.panes.len() {
                        stack.active = stack.panes.len() - 1;
                    }
                }
            }
        }

        // Close stacks that have no remaining panes (and tabs that become empty).
        for (tab_id, node_id) in empty_stacks {
            if bar.panes.contains_key(&tab_id) {
                let mut close_tab = false;
                if let Some(pane_state) = bar.panes.get_mut(&tab_id) {
                    let close_res = pane_state.close_stack(Some(node_id));
                    if matches!(close_res, PaneCloseResult::CloseTab) {
                        close_tab = true;
                    }
                }

                if close_tab {
                    bar.close(tab_id);
                }
            }
        }

        let is_empty = bar.is_empty();

        if closed_any {
            self.renderer.chrome.pipeline.bindings.update_tab_bar();
            if is_empty {
                // The caller applies the mode policy: main exits, Quick resets
                // and hides its detached helper while keeping it alive.
            } else {
                let selected = self
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .state
                    .selected;
                if let Some(pane) = self
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .panes
                    .get(&selected)
                {
                    self.renderer.term.prune_dirty_tracker(pane);
                }
                self.renderer.render_tabs(ctx, &self.queue);
                self.renderer
                    .render_pane_chrome(ctx, &self.device, &self.queue);
                self.renderer
                    .chrome
                    .pipeline
                    .bindings
                    .update_tabs_scrollbar();
                self.renderer.chrome.update_tabs_scrollbar(&self.queue);
                self.renderer.chrome.update_new_tab(&self.queue);
                session::save_session_async(self);
            }
        }

        closed_any
    }
}
