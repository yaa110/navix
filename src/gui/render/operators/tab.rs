use std::collections::HashMap;

use tracing::error;

use crate::{
    gui::{
        Context,
        render::{Engine, EventListener},
        session,
        widgets::{PaneState, TAB_DRAG_AUTOSCROLL_MAX, TAB_DRAG_EDGE_AUTOSCROLL, TabId},
    },
    manifest::{ShellIntegrationName, TabPosition},
    term::pty::Shell,
};

/// High-level operations for managing terminal tabs.
pub trait TabOperator {
    fn tab_bar_in_zone(&self, x_logical: f32, y_logical: f32) -> bool;
    fn tab_bounds_scissor(&self, ctx: &Context) -> Option<(u32, u32, u32, u32)>;
    fn tab_close_others(&mut self, ctx: &Context, id: Option<TabId>) -> bool;
    fn tab_close(&mut self, ctx: &Context, id: TabId);
    fn tab_create_new_button(&mut self, ctx: &Context);
    fn tab_create(
        &mut self,
        ctx: &Context,
        source_id: Option<TabId>,
        title: &str,
        position: TabPosition,
    );
    fn tab_create_in_dir(
        &mut self,
        ctx: &Context,
        source_id: Option<TabId>,
        title: &str,
        position: TabPosition,
        cwd: Option<&str>,
    );
    #[allow(clippy::too_many_arguments)]
    fn tab_create_with_program(
        &mut self,
        ctx: &Context,
        source_id: Option<TabId>,
        title: &str,
        position: TabPosition,
        program: &str,
        args: &[String],
        envs: &HashMap<String, String>,
    ) -> bool;
    fn tab_create_linux(
        &mut self,
        ctx: &Context,
        conf_path: &str,
        title: Option<&str>,
        position: TabPosition,
    ) -> bool;
    fn tab_create_linux_in_dir(
        &mut self,
        ctx: &Context,
        conf_path: &str,
        title: Option<&str>,
        position: TabPosition,
        guest_cwd: Option<&str>,
    ) -> bool;
    fn tab_restart_linux_tabs(&mut self, ctx: &Context, conf_path: &str) -> bool;
    fn tab_close_all_linux(&mut self, ctx: &Context) -> bool;
    fn has_linux_tabs(&self) -> bool;
    fn tab_drag_begin(
        &mut self,
        ctx: &Context,
        id: TabId,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool;
    fn tab_drag_end(&mut self, ctx: &Context) -> bool;
    fn tab_drag_to(&mut self, ctx: &Context, logical_mouse_x: f32, logical_mouse_y: f32) -> bool;
    fn tab_is_dragging(&self) -> bool;
    fn tab_is_empty(&self) -> bool;
    fn tab_is_pinned(&self, id: TabId) -> bool;
    fn tab_is_scrollbar_dragging(&self) -> bool;
    fn tab_pending_close_id(&self) -> Option<TabId>;
    fn tab_refresh_hover(&mut self, ctx: &Context);
    fn tab_refresh_select(&mut self, ctx: &Context);
    fn tab_reset_pending_close(&mut self);
    fn tab_scroll(&mut self, ctx: &Context, dx_logical: f32) -> bool;
    fn tab_scrollbar_drag_begin(&mut self);
    fn tab_scrollbar_drag_end(&mut self);
    fn tab_scrollbar_drag_to(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool;
    fn tab_scrollbar_jump(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool;
    fn tab_select_index(&mut self, ctx: &Context, index: usize) -> bool;
    fn tab_select_position(&mut self, ctx: &Context, position: TabPosition) -> bool;
    fn tab_select(&mut self, ctx: &Context, id: TabId) -> bool;
    fn tab_selected_id(&self) -> TabId;
    fn tab_set_pending_close(&mut self, id: TabId);
    fn tab_toggle_pin(&mut self, ctx: &Context, id: TabId) -> bool;
    fn tab_unpinned_scissor(&self, ctx: &Context) -> Option<(u32, u32, u32, u32)>;
}

impl TabOperator for Engine {
    fn tab_reset_pending_close(&mut self) {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close = None;
    }

    fn tab_selected_id(&self) -> TabId {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .selected
    }

    fn tab_is_pinned(&self, id: TabId) -> bool {
        self.renderer.chrome.pipeline.bindings.tab_bar.is_pinned(id)
    }

    fn tab_pending_close_id(&self) -> Option<TabId> {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close
    }

    fn tab_drag_end(&mut self, ctx: &Context) -> bool {
        let changed = self.renderer.tab_drag_end(ctx, &self.queue);
        if changed {
            session::save_session_async(self);
        }
        changed
    }

    fn tab_scrollbar_drag_end(&mut self) {
        self.renderer.tabs_scrollbar_drag_end(&self.queue);
    }

    fn tab_set_pending_close(&mut self, id: TabId) {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close = Some(id);
    }

    fn tab_toggle_pin(&mut self, ctx: &Context, id: TabId) -> bool {
        if !ctx.profile.tabs_enabled {
            return false;
        }

        let dirty = self.renderer.on_escape(ctx, &self.device, &self.queue);

        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if !tab_bar.toggle_pin(id) {
            return dirty;
        }

        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.renderer
            .chrome
            .pipeline
            .bindings
            .update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
        self.tab_refresh_hover(ctx);
        self.renderer.render_tabs(ctx, &self.queue);
        session::save_session_async(self);
        true
    }

    fn tab_create(
        &mut self,
        ctx: &Context,
        source_id: Option<TabId>,
        title: &str,
        position: TabPosition,
    ) {
        let cwd = {
            let tab_bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
            let ref_id = source_id.unwrap_or(tab_bar.state.selected);
            let is_ref_linux = tab_bar.tabs.iter().any(|t| t.id == ref_id && t.is_linux);
            if is_ref_linux {
                None
            } else {
                tab_bar
                    .panes
                    .get(&ref_id)
                    .and_then(|pane_state| pane_state.focused_working_dir())
            }
        };
        self.tab_create_in_dir(ctx, source_id, title, position, cwd.as_deref());
    }

    fn tab_create_in_dir(
        &mut self,
        ctx: &Context,
        source_id: Option<TabId>,
        title: &str,
        position: TabPosition,
        cwd: Option<&str>,
    ) {
        if !ctx.profile.tabs_enabled && !self.renderer.chrome.pipeline.bindings.tab_bar.is_empty() {
            return;
        }

        self.renderer.on_escape(ctx, &self.device, &self.queue);

        let pane = PaneState::new_in_dir(ctx, cwd);

        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let id = bindings.tab_bar.create(source_id, title, position, pane);

        bindings.update_tab_bar();
        if let Some(index) = bindings.tab_bar.position(id) {
            bindings.tab_bar.ensure_visible(index);
        }
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
        self.tab_refresh_hover(ctx);
        self.renderer.render_tabs(ctx, &self.queue);
        self.renderer
            .render_pane_chrome(ctx, &self.device, &self.queue);
        session::save_session_async(self);
    }

    fn tab_create_with_program(
        &mut self,
        ctx: &Context,
        source_id: Option<TabId>,
        title: &str,
        position: TabPosition,
        program: &str,
        args: &[String],
        envs: &HashMap<String, String>,
    ) -> bool {
        use std::sync::Arc;

        if !ctx.profile.tabs_enabled && !self.renderer.chrome.pipeline.bindings.tab_bar.is_empty() {
            return false;
        }

        self.renderer.on_escape(ctx, &self.device, &self.queue);

        let shell = Shell::new(program, args, envs, false, ShellIntegrationName::None)
            .map(Arc::new)
            .map_err(|err| {
                error!(error = %err, program, "failed to create settings shell");
                err
            })
            .ok();
        let Some(shell) = shell else {
            return false;
        };
        let pane = PaneState::new_with_shell(ctx, shell);

        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let id = bindings
            .tab_bar
            .create_with_flag(source_id, title, position, pane, true);

        bindings.update_tab_bar();
        if let Some(index) = bindings.tab_bar.position(id) {
            bindings.tab_bar.ensure_visible(index);
        }
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
        self.tab_refresh_hover(ctx);
        self.renderer.render_tabs(ctx, &self.queue);
        self.renderer
            .render_pane_chrome(ctx, &self.device, &self.queue);
        true
    }

    fn tab_create_new_button(&mut self, ctx: &Context) {
        self.tab_create(ctx, None, env!("CARGO_PKG_NAME"), TabPosition::Last);
    }

    fn has_linux_tabs(&self) -> bool {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .has_linux_tabs()
    }

    fn tab_create_linux(
        &mut self,
        ctx: &Context,
        conf_path: &str,
        title: Option<&str>,
        position: TabPosition,
    ) -> bool {
        let guest_cwd = {
            let tab_bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
            let selected = tab_bar.state.selected;
            let is_selected_linux = tab_bar.tabs.iter().any(|t| t.id == selected && t.is_linux);
            if is_selected_linux {
                tab_bar
                    .panes
                    .get(&selected)
                    .and_then(|pane_state| pane_state.focused_working_dir())
            } else {
                None
            }
        };
        self.tab_create_linux_in_dir(ctx, conf_path, title, position, guest_cwd.as_deref())
    }

    #[cfg(target_os = "macos")]
    fn tab_create_linux_in_dir(
        &mut self,
        ctx: &Context,
        conf_path: &str,
        title: Option<&str>,
        position: TabPosition,
        guest_cwd: Option<&str>,
    ) -> bool {
        use std::{env, sync::Arc};

        use crate::gui::AppMode;

        if !matches!(ctx.mode, AppMode::Main) {
            return false;
        }
        if !ctx.profile.tabs_enabled && !self.renderer.chrome.pipeline.bindings.tab_bar.is_empty() {
            return false;
        }

        let Ok(exe) = env::current_exe().map_err(|err| {
            error!(error = %err, "failed to resolve current exe for linux machine tab");
            err
        }) else {
            return false;
        };

        self.renderer.on_escape(ctx, &self.device, &self.queue);

        let mut args = vec![
            "linux-attach".to_owned(),
            "--config".to_owned(),
            conf_path.to_owned(),
            "--gui-pid".to_owned(),
            std::process::id().to_string(),
        ];
        if crate::linux_vm::client::active_slot().is_some() {
            let paths = crate::linux_vm::client::active_paths(
                ctx.config.linux_machine.resolved_storage_path(),
            );
            args.push("--socket".to_owned());
            args.push(paths.socket_path.to_string_lossy().into_owned());
        }
        let envs = HashMap::new();
        let Ok(shell) = Shell::new(
            &exe.to_string_lossy(),
            &args,
            &envs,
            false,
            ShellIntegrationName::None,
        )
        .map(Arc::new)
        .map_err(|err| {
            error!(error = %err, "failed to build linux machine attach shell");
            err
        }) else {
            return false;
        };

        let tab_title = title.unwrap_or(crate::gui::widgets::TAB_LINUX_DEFAULT_TITLE);
        let pane = PaneState::new_linux(ctx, shell, guest_cwd);

        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let id = bindings
            .tab_bar
            .create_linux(None, tab_title, position, pane);

        bindings.update_tab_bar();
        if let Some(index) = bindings.tab_bar.position(id) {
            bindings.tab_bar.ensure_visible(index);
        }
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
        self.tab_refresh_hover(ctx);
        self.renderer.render_tabs(ctx, &self.queue);
        self.renderer
            .render_pane_chrome(ctx, &self.device, &self.queue);
        crate::linux_vm::client::spawn_watch_boot_mounts(
            ctx.config.linux_machine.resolved_storage_path(),
            ctx.event_loop_proxy.clone(),
        );
        session::save_session_async(self);
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn tab_create_linux_in_dir(
        &mut self,
        _ctx: &Context,
        _conf_path: &str,
        _title: Option<&str>,
        _position: TabPosition,
        _guest_cwd: Option<&str>,
    ) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn tab_restart_linux_tabs(&mut self, ctx: &Context, conf_path: &str) -> bool {
        use std::{env, sync::Arc};

        let Ok(exe) = env::current_exe().map_err(|err| {
            error!(error = %err, "failed to resolve current exe for linux tab restart");
            err
        }) else {
            return false;
        };

        let mut args = vec![
            "linux-attach".to_owned(),
            "--config".to_owned(),
            conf_path.to_owned(),
            "--gui-pid".to_owned(),
            std::process::id().to_string(),
        ];
        if crate::linux_vm::client::active_slot().is_some() {
            let paths = crate::linux_vm::client::active_paths(
                ctx.config.linux_machine.resolved_storage_path(),
            );
            args.push("--socket".to_owned());
            args.push(paths.socket_path.to_string_lossy().into_owned());
        }
        let envs = HashMap::new();
        let Ok(shell) = Shell::new(
            &exe.to_string_lossy(),
            &args,
            &envs,
            false,
            ShellIntegrationName::None,
        )
        .map(Arc::new)
        .map_err(|err| {
            error!(error = %err, "failed to build linux attach shell for restart");
            err
        }) else {
            return false;
        };

        let default_title = crate::gui::widgets::TAB_LINUX_DEFAULT_TITLE.to_owned();
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        let mut restarted_any = false;
        let linux_ids: Vec<TabId> = tab_bar
            .tabs
            .iter()
            .filter(|t| t.is_linux)
            .map(|t| t.id)
            .collect();

        for tab in &mut tab_bar.tabs {
            if tab.is_linux {
                if !tab.custom_title {
                    tab.title = default_title.clone();
                    tab.last_shell_title_key = (0, 0);
                }
                restarted_any = true;
            }
        }
        for id in linux_ids {
            if let Some(pane_state) = tab_bar.panes.get_mut(&id) {
                pane_state.restart_all_panes(Arc::clone(&shell));
            }
        }

        if restarted_any {
            tab_bar.dirty = true;
            self.renderer.render_tabs(ctx, &self.queue);
            self.renderer
                .render_pane_chrome(ctx, &self.device, &self.queue);
            session::save_session_async(self);
        }
        restarted_any
    }

    #[cfg(not(target_os = "macos"))]
    fn tab_restart_linux_tabs(&mut self, _ctx: &Context, _conf_path: &str) -> bool {
        false
    }

    fn tab_close_others(&mut self, ctx: &Context, id: Option<TabId>) -> bool {
        #[cfg(target_os = "macos")]
        let had_linux = self.has_linux_tabs();

        let mut dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_others(id);

        #[cfg(target_os = "macos")]
        if had_linux && !self.has_linux_tabs() && !ctx.config.linux_machine.docker {
            shutdown_linux_vm_async(ctx);
        }

        let menu_dirty = self.renderer.on_escape(ctx, &self.device, &self.queue);
        if let Some(id) = id {
            dirty |= self.tab_select(ctx, id);
        }

        if dirty {
            self.renderer.chrome.pipeline.bindings.update_tab_bar();
            self.tab_refresh_hover(ctx);
            self.renderer.render_tabs(ctx, &self.queue);
            self.renderer
                .chrome
                .pipeline
                .bindings
                .update_tabs_scrollbar();
            self.renderer.chrome.update_tabs_scrollbar(&self.queue);
            self.renderer.chrome.update_new_tab(&self.queue);
            session::save_session_async(self);
        }

        menu_dirty || dirty
    }

    fn tab_select(&mut self, ctx: &Context, id: TabId) -> bool {
        let dirty = self.renderer.on_escape(ctx, &self.device, &self.queue);
        if self.renderer.chrome.pipeline.bindings.tab_bar.select(id) {
            self.tab_refresh_select(ctx);
            session::save_session_async(self);
            return true;
        }
        dirty
    }

    fn tab_select_index(&mut self, ctx: &Context, index: usize) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        if !ctx.profile.tabs_enabled && bindings.tab_bar.tabs.len() <= 1 {
            return false;
        }

        let dirty = if bindings.tab_bar.select_index(index) {
            self.tab_refresh_select(ctx);
            session::save_session_async(self);
            true
        } else {
            false
        };

        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn tab_select_position(&mut self, ctx: &Context, position: TabPosition) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        if !ctx.profile.tabs_enabled && bindings.tab_bar.tabs.len() <= 1 {
            return false;
        }

        let dirty = if bindings.tab_bar.select_position(position) {
            self.tab_refresh_select(ctx);
            session::save_session_async(self);
            true
        } else {
            false
        };

        self.renderer.on_escape(ctx, &self.device, &self.queue) || dirty
    }

    fn tab_is_empty(&self) -> bool {
        self.renderer.chrome.pipeline.bindings.tab_bar.is_empty()
    }

    fn tab_bounds_scissor(&self, ctx: &Context) -> Option<(u32, u32, u32, u32)> {
        if !ctx.config.window.toolbar {
            return None;
        }

        let tabs = &self.renderer.chrome.pipeline.bindings.tab_bar;
        let scale_factor = ctx.screen.scale_factor;

        let x = ((tabs.bounds.x * scale_factor).round() as i32).max(0) as u32;
        let y = ((tabs.bounds.y * scale_factor).round() as i32).max(0) as u32;
        let w = ((tabs.bounds.width * scale_factor).round() as i32).max(0) as u32;
        let h = ((tabs.bounds.height * scale_factor).round() as i32).max(0) as u32;

        if w == 0 || h == 0 {
            return None;
        }

        let w = w.min(self.config.width.saturating_sub(x));
        let h = h.min(self.config.height.saturating_sub(y));
        if w == 0 || h == 0 {
            return None;
        }

        Some((x, y, w, h))
    }

    fn tab_unpinned_scissor(&self, ctx: &Context) -> Option<(u32, u32, u32, u32)> {
        if !ctx.config.window.toolbar {
            return None;
        }

        let tabs = &self.renderer.chrome.pipeline.bindings.tab_bar;
        if tabs.state.pinned_count == 0 || tabs.pinned_scrolls() {
            return None;
        }

        let base = self.tab_bounds_scissor(ctx)?;
        let scale_factor = ctx.screen.scale_factor;
        if tabs.is_vertical() {
            let pinned_h_px = (tabs.pinned_region_extent() * scale_factor).round() as u32;
            let new_y = base.1.saturating_add(pinned_h_px);
            let new_h = base.3.saturating_sub(pinned_h_px);
            if new_h == 0 {
                return None;
            }
            return Some((base.0, new_y, base.2, new_h));
        }
        let pinned_w_px = (tabs.pinned_region_width() * scale_factor).round() as u32;
        let new_x = base.0.saturating_add(pinned_w_px);
        let new_w = base.2.saturating_sub(pinned_w_px);
        if new_w == 0 {
            return None;
        }
        Some((new_x, base.1, new_w, base.3))
    }

    fn tab_is_dragging(&self) -> bool {
        self.renderer.chrome.pipeline.bindings.tab_bar.is_dragging()
    }

    fn tab_drag_begin(
        &mut self,
        ctx: &Context,
        id: TabId,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool {
        let selected = self.tab_select(ctx, id);
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        let cursor = if tab_bar.is_vertical() {
            logical_mouse_y
        } else {
            logical_mouse_x
        };
        let started = tab_bar.begin_drag(id, cursor);
        if started {
            self.renderer.render_tabs(ctx, &self.queue);
        }
        selected || started
    }

    fn tab_drag_to(&mut self, ctx: &Context, logical_mouse_x: f32, logical_mouse_y: f32) -> bool {
        if !self.tab_is_dragging() {
            return false;
        }

        let (scroll_dirty, cursor_pos) = {
            let bindings = &mut self.renderer.chrome.pipeline.bindings;
            let is_vertical = bindings.tab_bar.is_vertical();
            let cursor_pos = if is_vertical {
                logical_mouse_y
            } else {
                logical_mouse_x
            };
            let drag_pinned = bindings
                .tab_bar
                .state
                .drag
                .as_ref()
                .is_some_and(|d| d.pinned);
            let pinned_scrolls = bindings.tab_bar.pinned_scrolls();
            let scrolled = if bindings.tab_bar.has_overflow() && (!drag_pinned || pinned_scrolls) {
                let bounds = &bindings.tab_bar.bounds;
                let (viewport_start, viewport_end) = if is_vertical {
                    let start = if pinned_scrolls {
                        bounds.y
                    } else {
                        bounds.y + bindings.tab_bar.pinned_region_extent()
                    };
                    (start, bounds.y + bounds.height)
                } else {
                    let start = if pinned_scrolls {
                        bounds.x
                    } else {
                        bounds.x + bindings.tab_bar.pinned_region_width()
                    };
                    (start, bounds.x + bounds.width)
                };
                let start_edge = viewport_start + TAB_DRAG_EDGE_AUTOSCROLL;
                let end_edge = viewport_end - TAB_DRAG_EDGE_AUTOSCROLL;

                let into_start = (start_edge - cursor_pos).max(0.0);
                let into_end = (cursor_pos - end_edge).max(0.0);
                let delta = (into_end - into_start)
                    .clamp(-TAB_DRAG_AUTOSCROLL_MAX, TAB_DRAG_AUTOSCROLL_MAX);

                delta.abs() > f32::EPSILON && bindings.tab_bar.scroll_by(delta)
            } else {
                false
            };
            (scrolled, cursor_pos)
        };
        if scroll_dirty {
            self.renderer
                .chrome
                .pipeline
                .bindings
                .update_tabs_scrollbar();
            self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        }

        let update = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .drag_to(cursor_pos);
        if !update.cursor_moved && !update.swapped && !scroll_dirty {
            return false;
        }
        self.renderer.render_tabs(ctx, &self.queue);
        true
    }

    fn tab_bar_in_zone(&self, x_logical: f32, y_logical: f32) -> bool {
        let bounds = &self.renderer.chrome.pipeline.bindings.tab_bar.bounds;
        x_logical >= bounds.x
            && x_logical <= bounds.x + bounds.width
            && y_logical >= bounds.y
            && y_logical <= bounds.y + bounds.height
    }

    fn tab_scroll(&mut self, ctx: &Context, dx_logical: f32) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;

        if !bindings.tab_bar.has_overflow() || !bindings.tab_bar.scroll_by(dx_logical) {
            return false;
        }

        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.tab_refresh_hover(ctx);
        self.renderer.render_tabs(ctx, &self.queue);
        session::save_session_async(self);
        true
    }

    fn tab_is_scrollbar_dragging(&self) -> bool {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tabs_scrollbar
            .is_dragging()
    }

    fn tab_scrollbar_drag_begin(&mut self) {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let pos = if bindings.tabs_scrollbar.is_vertical() {
            bindings.state.mouse_position[1] / bindings.state.scale_factor
        } else {
            bindings.state.mouse_position[0] / bindings.state.scale_factor
        };
        bindings.tabs_scrollbar.begin_drag(pos);
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
    }

    fn tab_scrollbar_drag_to(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let pos = if bindings.tabs_scrollbar.is_vertical() {
            logical_mouse_y
        } else {
            logical_mouse_x
        };
        let Some(t) = bindings.tabs_scrollbar.drag_to(pos) else {
            return false;
        };
        if !bindings
            .tab_bar
            .set_scroll_offset(t * bindings.tab_bar.max_scroll())
        {
            return false;
        }
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.render_tabs(ctx, &self.queue);
        true
    }

    fn tab_scrollbar_jump(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let pos = if bindings.tabs_scrollbar.is_vertical() {
            logical_mouse_y
        } else {
            logical_mouse_x
        };
        let Some(t) = bindings.tabs_scrollbar.jump_to(pos) else {
            return false;
        };
        let scrolled = bindings
            .tab_bar
            .set_scroll_offset(t * bindings.tab_bar.max_scroll());
        bindings.update_tabs_scrollbar();
        bindings.tabs_scrollbar.begin_drag(pos);
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        if scrolled {
            self.renderer.render_tabs(ctx, &self.queue);
        }
        scrolled
    }

    fn tab_refresh_select(&mut self, ctx: &Context) {
        self.selection_drag_pos = None;
        self.renderer
            .chrome
            .pipeline
            .bindings
            .update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.tab_refresh_hover(ctx);
        self.renderer.render_tabs(ctx, &self.queue);
        self.renderer
            .render_pane_chrome(ctx, &self.device, &self.queue);
        session::save_session_async(self);
    }

    fn tab_refresh_hover(&mut self, ctx: &Context) {
        let mouse_position = self.renderer.chrome.pipeline.bindings.state.mouse_position;
        let scale_factor = ctx.screen.scale_factor;
        self.renderer.chrome.pipeline.bindings.tab_bar.update_hover(
            mouse_position[0] / scale_factor,
            mouse_position[1] / scale_factor,
        );
    }

    fn tab_close_all_linux(&mut self, ctx: &Context) -> bool {
        self.renderer.on_escape(ctx, &self.device, &self.queue);
        let (linux_ids, has_normal_tab, prev_selected) = {
            let bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
            (
                bar.linux_tab_ids(),
                bar.has_non_linux_normal_tab(),
                bar.state.selected,
            )
        };
        if linux_ids.is_empty() {
            return false;
        }
        // Create a normal host tab before closing the Linux Machine tabs when
        // no regular host tab exists so the terminal window never exits.
        if !has_normal_tab {
            self.tab_create_in_dir(ctx, None, env!("CARGO_PKG_NAME"), TabPosition::First, None);
        }
        let bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        for id in &linux_ids {
            bar.close(*id);
        }
        if !linux_ids.contains(&prev_selected) && bar.position(prev_selected).is_some() {
            bar.select(prev_selected);
        }
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.tab_refresh_hover(ctx);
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
        true
    }

    fn tab_close(&mut self, ctx: &Context, id: TabId) {
        self.renderer.on_escape(ctx, &self.device, &self.queue);

        #[cfg(target_os = "macos")]
        let had_linux = self.has_linux_tabs();

        let bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if bar.position(id).is_none() {
            return;
        }
        bar.close(id);

        #[cfg(target_os = "macos")]
        if had_linux && !self.has_linux_tabs() && !ctx.config.linux_machine.docker {
            shutdown_linux_vm_async(ctx);
        }
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.tab_refresh_hover(ctx);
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

#[cfg(target_os = "macos")]
fn shutdown_linux_vm_async(ctx: &Context) {
    let paths =
        crate::linux_vm::client::active_paths(ctx.config.linux_machine.resolved_storage_path());
    crate::linux_vm::client::spawn_shutdown_vm(paths, !ctx.config.linux_machine.persist_vm, true);
}
