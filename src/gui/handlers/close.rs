use std::collections::BTreeMap;

use navix_bsp_tree::NodeId;
use tracing::error;
use winit::event_loop::ActiveEventLoop;

use crate::{
    gui::{
        AppMode, Context,
        handlers::Action,
        render::{
            Engine,
            operators::{MenuOperator, PaneOperator, TabOperator},
        },
        session,
        widgets::{
            CLOSE_DIALOG_WIDTH, DialogButton, MENU_PADDING, MENU_WIDTH, MenuCacheKey, MenuItem,
            PaneCloseResult, PaneCloseScope, PaneCloseTarget, TabId,
        },
    },
    quick_terminal::events::QuickEvent,
    term::pty::PtyHandle,
};

/// Target of a close operation that may require confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseTarget {
    Pane(PaneCloseTarget),
    Tab(TabId),
    Window,
}

impl CloseTarget {
    fn noun(self) -> &'static str {
        match self {
            Self::Pane(_) => "pane",
            Self::Tab(_) => "tab",
            Self::Window => "window",
        }
    }
}

/// State for the in-app busy-close confirmation dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseConfirmState {
    pub target: CloseTarget,
    pub never_ask_again: bool,
}

/// Responds to window close requests.
pub struct CloseRequestedHandler;

impl CloseRequestedHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
    ) {
        CloseHandler::request_window_close(ctx, engine, event_loop, conf_path);
    }
}

/// Whether a normal close request should exit the event loop for this mode.
pub fn should_exit_on_close(mode: AppMode) -> bool {
    matches!(mode, AppMode::Main)
}

/// Hides the window and signals the event loop to exit for the main app.
///
/// Quick Terminal never exits its helper on close: it requests a reset/hide
/// through the runtime event queue instead.
///
/// Making the window invisible before exit avoids visible lag (1-2 s)
/// while the PTY thread pool shuts down, since killing blocking
/// commands like `yes` may take time.
pub fn close_window(ctx: &Context, event_loop: &dyn ActiveEventLoop) {
    ctx.window.set_visible(false);
    if !should_exit_on_close(ctx.mode) {
        if let Some(events) = &ctx.quick_events {
            events.push(QuickEvent::ResetAndHide);
        }
        return;
    }
    event_loop.exit();
}

/// Busy-close confirmation policy shared by panes, tabs, and windows.
pub(crate) fn should_confirm_close(
    close_confirmation: bool,
    is_settings: bool,
    busy: bool,
) -> bool {
    close_confirmation && !is_settings && busy
}

/// Coordinates guarded close requests and the busy-close dialog.
pub struct CloseHandler;

impl CloseHandler {
    /// Requests closing a tab, preserving the pinned-tab double-confirm guard.
    pub(crate) fn request_tab_close(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        id: Option<TabId>,
        trigger: Action,
    ) -> bool {
        if engine.close_confirm.is_some() {
            return false;
        }
        let target = id.unwrap_or_else(|| engine.tab_selected_id());
        if engine.tab_is_pinned(target) && id.is_none() {
            if engine.tab_pending_close_id() == Some(target) {
                engine.tab_reset_pending_close();
                engine.hide_toast(ctx);
            } else {
                engine.tab_set_pending_close(target);
                let shortcut = ctx
                    .config
                    .keymap
                    .shortcut_for(trigger)
                    .or_else(|| ctx.config.keymap.shortcut_for(Action::TabClose(None)));
                let message = match shortcut {
                    Some(key) => format!("Pinned tab — press {key} again to close"),
                    None => "Pinned tab — press close shortcut again to close".to_owned(),
                };
                engine.show_toast(ctx, message, None);
                return true;
            }
        }
        Self::request_close(ctx, engine, event_loop, conf_path, CloseTarget::Tab(target))
    }

    /// Requests closing a pane pointed to by a mouse position (or the focused pane).
    pub(crate) fn request_pane_close(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        mouse_pos: Option<(usize, usize)>,
        scope: PaneCloseScope,
        trigger: Action,
    ) -> bool {
        let Some(target) = Self::resolve_pane_target(engine, mouse_pos, scope) else {
            return false;
        };
        Self::request_pane_target(ctx, engine, event_loop, conf_path, target, trigger)
    }

    /// Requests closing a specific stacked pane (stack header close button).
    pub(crate) fn request_stack_pane_close(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        node_id: NodeId,
        index: usize,
    ) -> bool {
        let tab_id = engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .selected;
        let target = PaneCloseTarget {
            tab_id,
            node_id,
            scope: PaneCloseScope::StackPane(index),
        };
        Self::request_pane_target(
            ctx,
            engine,
            event_loop,
            conf_path,
            target,
            Action::PaneClose(None),
        )
    }

    fn resolve_pane_target(
        engine: &Engine,
        mouse_pos: Option<(usize, usize)>,
        scope: PaneCloseScope,
    ) -> Option<PaneCloseTarget> {
        let bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let tab_id = bar.state.selected;
        let pane_state = bar.panes.get(&tab_id)?;
        let node_id = mouse_pos
            .and_then(|(x, y)| pane_state.find(x as f32, y as f32))
            .unwrap_or(pane_state.focused);
        Some(PaneCloseTarget {
            tab_id,
            node_id,
            scope,
        })
    }

    fn request_pane_target(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        target: PaneCloseTarget,
        trigger: Action,
    ) -> bool {
        if engine.close_confirm.is_some() {
            return false;
        }
        if pane_target_closes_tab(engine, target) {
            return Self::request_tab_close(ctx, engine, event_loop, conf_path, None, trigger);
        }
        Self::request_close(
            ctx,
            engine,
            event_loop,
            conf_path,
            CloseTarget::Pane(target),
        )
    }

    /// Requests closing the application window (Quit / OS close / custom close button).
    pub(crate) fn request_window_close(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
    ) -> bool {
        if engine.close_confirm.is_some() {
            return false;
        }
        Self::request_close(ctx, engine, event_loop, conf_path, CloseTarget::Window)
    }

    fn request_close(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        target: CloseTarget,
    ) -> bool {
        let is_settings = target_is_settings(engine, target);
        let busy = target_is_busy(ctx, engine, target);
        if should_confirm_close(ctx.config.terminal.close_confirmation, is_settings, busy) {
            if engine.toast.is_some() {
                engine.hide_toast(ctx);
            }
            engine.close_confirm = Some(CloseConfirmState {
                target,
                never_ask_again: false,
            });
            Self::render_dialog(ctx, engine);
            ctx.window.request_redraw();
            return true;
        }
        Self::execute(ctx, engine, event_loop, conf_path, target)
    }

    fn render_dialog(ctx: &Context, engine: &mut Engine) {
        let Some(state) = engine.close_confirm else {
            return;
        };
        let items = MenuItem::close_confirm_items(state.target.noun(), state.never_ask_again);
        let max_width = (ctx.screen.logical_width() - 2.0 * MENU_PADDING).max(MENU_WIDTH);
        let width = CLOSE_DIALOG_WIDTH.min(max_width).max(MENU_WIDTH);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(MenuCacheKey::CloseConfirm, items);
        menu.set_width(width);
        let menu_w = menu.width;
        let menu_h = menu.height();
        let x = ((ctx.screen.logical_width() - menu_w) * 0.5).max(MENU_PADDING);
        let y = ((ctx.screen.logical_height() - menu_h) * 0.5).max(MENU_PADDING);
        menu.show(ctx, x, y);
        engine.menu_render(ctx);
    }

    fn hide_dialog(ctx: &Context, engine: &mut Engine) {
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.hide();
        engine.menu_render(ctx);
        ctx.window.request_redraw();
    }

    pub(crate) fn toggle_never_ask_again(ctx: &Context, engine: &mut Engine) -> bool {
        let Some(state) = engine.close_confirm.as_mut() else {
            return false;
        };
        state.never_ask_again = !state.never_ask_again;
        Self::render_dialog(ctx, engine);
        ctx.window.request_redraw();
        true
    }

    pub(crate) fn cancel(ctx: &Context, engine: &mut Engine) -> bool {
        if engine.close_confirm.take().is_none() {
            return false;
        }
        Self::hide_dialog(ctx, engine);
        true
    }

    pub(crate) fn confirm(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
    ) -> bool {
        let Some(state) = engine.close_confirm.take() else {
            return false;
        };
        Self::hide_dialog(ctx, engine);
        if state.never_ask_again {
            Self::persist_never_ask_again(ctx, conf_path);
        }
        let dirty = Self::execute(ctx, engine, event_loop, conf_path, state.target);
        ctx.window.request_redraw();
        dirty
    }

    pub(crate) fn dialog_button(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        button: DialogButton,
    ) -> bool {
        match button {
            DialogButton::Cancel => Self::cancel(ctx, engine),
            DialogButton::Confirm => Self::confirm(ctx, engine, event_loop, conf_path),
            DialogButton::CapturePane | DialogButton::CaptureTab => false,
        }
    }

    fn persist_never_ask_again(ctx: &mut Context, conf_path: &str) {
        ctx.config.terminal.close_confirmation = false;
        let edits =
            BTreeMap::from([("terminal.close_confirmation".to_owned(), "false".to_owned())]);
        if let Err(err) = navix_settings::save_config(conf_path, &edits) {
            error!(
                error = %err,
                path = conf_path,
                "failed to persist close confirmation preference"
            );
        }
    }

    fn execute(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        target: CloseTarget,
    ) -> bool {
        match target {
            CloseTarget::Tab(tab_id) => {
                Self::execute_tab(ctx, engine, event_loop, conf_path, tab_id)
            },
            CloseTarget::Pane(target) => {
                let tab_id = target.tab_id;
                let result = engine.pane_close_target(ctx, target);
                if matches!(result, PaneCloseResult::CloseTab) {
                    Self::execute_tab(ctx, engine, event_loop, conf_path, tab_id)
                } else {
                    true
                }
            },
            CloseTarget::Window => {
                session::save_session(engine);
                close_window(ctx, event_loop);
                false
            },
        }
    }

    fn execute_tab(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        tab_id: TabId,
    ) -> bool {
        if !tab_exists(engine, tab_id) {
            return false;
        }
        engine.sync_config_if_modified(ctx, conf_path);
        let closed_settings = tab_is_settings(engine, tab_id);
        engine.tab_close(ctx, tab_id);
        if engine.tab_is_empty() {
            close_window(ctx, event_loop);
        } else if closed_settings {
            match ctx.reload_config(engine, conf_path) {
                Ok(_) => notify_quick_reload(ctx),
                Err(err) => {
                    error!(
                        error = %err,
                        path = conf_path,
                        "failed to reload config after settings tab closed"
                    );
                },
            }
        }
        true
    }
}

fn notify_quick_reload(ctx: &Context) {
    if matches!(ctx.mode, AppMode::Quick)
        && let Some(events) = &ctx.quick_events
    {
        events.push(QuickEvent::ReloadConfig);
    }
}

fn tab_exists(engine: &Engine, tab_id: TabId) -> bool {
    engine
        .renderer
        .chrome
        .pipeline
        .bindings
        .tab_bar
        .tabs
        .iter()
        .any(|tab| tab.id == tab_id)
}

fn tab_is_settings(engine: &Engine, tab_id: TabId) -> bool {
    engine
        .renderer
        .chrome
        .pipeline
        .bindings
        .tab_bar
        .tabs
        .iter()
        .any(|tab| tab.id == tab_id && tab.is_settings)
}

fn pane_is_busy(pty: Option<&PtyHandle>) -> bool {
    pty.is_some_and(PtyHandle::is_busy)
}

fn linux_tab_in_error(ctx: &Context, is_linux: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        is_linux
            && crate::linux_vm::client::is_vm_in_error_or_unreachable(
                &ctx.config.linux_machine.resolved_storage_path(),
            )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (ctx, is_linux);
        false
    }
}

fn tab_is_busy(ctx: &Context, engine: &Engine, tab_id: TabId) -> bool {
    let bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let Some(tab) = bar.tabs.iter().find(|tab| tab.id == tab_id) else {
        return false;
    };
    if tab.is_settings || linux_tab_in_error(ctx, tab.is_linux) {
        return false;
    }
    let Some(pane_state) = bar.panes.get(&tab_id) else {
        return false;
    };
    pane_state
        .stacks
        .values()
        .flat_map(|stack| stack.panes.iter())
        .any(|pane| pane_is_busy(pane.pty.as_ref()))
}

fn pane_target_is_busy(ctx: &Context, engine: &Engine, target: PaneCloseTarget) -> bool {
    let bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let Some(tab) = bar.tabs.iter().find(|tab| tab.id == target.tab_id) else {
        return false;
    };
    if tab.is_settings || linux_tab_in_error(ctx, tab.is_linux) {
        return false;
    }
    let Some(pane_state) = bar.panes.get(&target.tab_id) else {
        return false;
    };
    let Some(stack) = pane_state.stacks.get(&target.node_id) else {
        return false;
    };
    match target.scope {
        PaneCloseScope::Active => {
            if stack.panes.len() < 2 {
                stack
                    .panes
                    .iter()
                    .any(|pane| pane_is_busy(pane.pty.as_ref()))
            } else {
                stack
                    .panes
                    .get(stack.active)
                    .is_some_and(|pane| pane_is_busy(pane.pty.as_ref()))
            }
        },
        PaneCloseScope::Stack => stack
            .panes
            .iter()
            .any(|pane| pane_is_busy(pane.pty.as_ref())),
        PaneCloseScope::StackPane(index) => stack
            .panes
            .get(index)
            .is_some_and(|pane| pane_is_busy(pane.pty.as_ref())),
    }
}

fn pane_target_closes_tab(engine: &Engine, target: PaneCloseTarget) -> bool {
    let bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let Some(pane_state) = bar.panes.get(&target.tab_id) else {
        return true;
    };
    if pane_state.stacks.len() >= 2 {
        return false;
    }
    match target.scope {
        PaneCloseScope::Active | PaneCloseScope::StackPane(_) => pane_state
            .stacks
            .get(&target.node_id)
            .is_some_and(|stack| stack.panes.len() < 2),
        PaneCloseScope::Stack => true,
    }
}

fn target_is_settings(engine: &Engine, target: CloseTarget) -> bool {
    match target {
        CloseTarget::Pane(target) => tab_is_settings(engine, target.tab_id),
        CloseTarget::Tab(tab_id) => tab_is_settings(engine, tab_id),
        CloseTarget::Window => false,
    }
}

fn target_is_busy(ctx: &Context, engine: &Engine, target: CloseTarget) -> bool {
    match target {
        CloseTarget::Pane(target) => pane_target_is_busy(ctx, engine, target),
        CloseTarget::Tab(tab_id) => tab_is_busy(ctx, engine, tab_id),
        CloseTarget::Window => {
            let bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            bar.tabs.iter().any(|tab| tab_is_busy(ctx, engine, tab.id))
                || engine
                    .floating_pane_pty
                    .as_ref()
                    .is_some_and(PtyHandle::is_busy)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_confirmation_policy_respects_busy_settings_and_opt_out() {
        assert!(should_confirm_close(true, false, true));
        assert!(!should_confirm_close(false, false, true));
        assert!(!should_confirm_close(true, false, false));
        assert!(!should_confirm_close(true, true, true));
    }
}
