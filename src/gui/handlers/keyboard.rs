use winit::{
    cursor::CursorIcon,
    event::{ElementState, KeyEvent, Modifiers},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
};

use crate::{
    gui::{
        Context, handlers,
        handlers::{
            Action, ActionHandler, CloseHandler, HelixController, SearchHandler, ShortcutsHandler,
        },
        render::{
            Engine,
            operators::{MenuOperator, TabOperator},
        },
        widgets::{DialogButton, MENU_ITEM_HEIGHT, MenuCacheKey},
    },
    manifest::KeyBinding,
};

/// Responds to physical keyboard input.
pub struct KeyboardInputHandler;

/// Responds to modifier key changes (Ctrl, Shift, etc.).
pub struct ModifiersChangedHandler;

impl KeyboardInputHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        event: KeyEvent,
    ) {
        let is_pressed = matches!(event.state, ElementState::Pressed);
        if is_pressed && engine.tab_drag_end(ctx) {
            ctx.window.request_redraw();
        }

        let PhysicalKey::Code(key) = event.physical_key else {
            return;
        };

        if is_pressed
            && !Self::is_modifier(key)
            && engine
                .renderer
                .chrome
                .pipeline
                .bindings
                .tab_bar
                .clear_selected_bell()
        {
            engine.renderer.render_tabs(ctx, &engine.queue);
            ctx.window.request_redraw();
        }

        let capture_dialog_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::CaptureDialog
        };
        if capture_dialog_open {
            if is_pressed && !event.repeat && !Self::is_modifier(key) && key == KeyCode::Escape {
                engine.escape(ctx);
                ctx.window.request_redraw();
            }
            return;
        }

        // Busy-close confirmation dialog is modal for keyboard input.
        let close_confirm_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::CloseConfirm
        };
        if close_confirm_open {
            if is_pressed && !event.repeat && !Self::is_modifier(key) {
                match key {
                    KeyCode::Escape => {
                        CloseHandler::dialog_button(
                            ctx,
                            engine,
                            event_loop,
                            conf_path,
                            DialogButton::Cancel,
                        );
                    },
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        CloseHandler::dialog_button(
                            ctx,
                            engine,
                            event_loop,
                            conf_path,
                            DialogButton::Confirm,
                        );
                    },
                    KeyCode::Space => {
                        CloseHandler::toggle_never_ask_again(ctx, engine);
                    },
                    _ => {},
                }
                ctx.window.request_redraw();
            }
            return;
        }

        // In-place tab title renaming (started by double-clicking a tab).
        if engine.tab_rename.is_some() {
            if is_pressed && !Self::is_modifier(key) {
                use crate::gui::render::{rename_backspace, rename_type};
                let mods = ctx.key_modifiers;
                match key {
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        engine.tab_rename_commit(ctx);
                        ctx.window.request_redraw();
                    },
                    KeyCode::Escape => {
                        engine.tab_rename_cancel(ctx);
                        ctx.window.request_redraw();
                    },
                    KeyCode::Backspace => {
                        if let Some(ref mut rename) = engine.tab_rename {
                            rename_backspace(rename, mods.meta_key() || mods.control_key());
                        }
                        engine.tab_rename_sync_display(ctx);
                        ctx.window.request_redraw();
                    },
                    KeyCode::KeyU if mods.control_key() => {
                        if let Some(ref mut rename) = engine.tab_rename {
                            rename_backspace(rename, true);
                        }
                        engine.tab_rename_sync_display(ctx);
                        ctx.window.request_redraw();
                    },
                    KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::Home | KeyCode::End => {
                        // Collapse the select-all without moving (cursor is
                        // conceptually at the end of the buffer).
                        if let Some(ref mut rename) = engine.tab_rename {
                            rename.selected = false;
                        }
                        engine.tab_rename_sync_display(ctx);
                        ctx.window.request_redraw();
                    },
                    _ => {
                        if !mods.control_key()
                            && !mods.meta_key()
                            && let Some(text) = event.text.as_deref()
                        {
                            let filtered: String =
                                text.chars().filter(|c| !c.is_control()).collect();
                            if !filtered.is_empty() {
                                if let Some(ref mut rename) = engine.tab_rename {
                                    rename_type(rename, &filtered);
                                }
                                engine.tab_rename_sync_display(ctx);
                                ctx.window.request_redraw();
                            }
                        }
                    },
                }
            }
            return;
        }

        // Searchable keyboard-shortcuts browser (reuses `TextInput`).
        if is_pressed && !Self::is_modifier(key) {
            let shortcuts_open = {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible && menu.cache_key == MenuCacheKey::Shortcuts
            };
            if shortcuts_open {
                use crate::gui::widgets::TextInputOutcome;
                match key {
                    KeyCode::Escape => {
                        if !engine.shortcuts.input.is_empty() {
                            engine.shortcuts.input.clear();
                            engine.shortcuts.selected = 0;
                            ShortcutsHandler::refresh_menu(ctx, engine, false);
                        } else {
                            engine.escape(ctx);
                            ctx.window.request_redraw();
                        }
                        return;
                    },
                    KeyCode::F1 => {
                        engine.escape(ctx);
                        ctx.window.request_redraw();
                        return;
                    },
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        if let Some(target) = ShortcutsHandler::selected_target(engine) {
                            engine.escape(ctx);
                            ShortcutsHandler::activate(ctx, engine, event_loop, conf_path, target);
                            ctx.window.request_redraw();
                        }
                        return;
                    },
                    KeyCode::ArrowDown => {
                        ShortcutsHandler::move_selection(ctx, engine, 1);
                        return;
                    },
                    KeyCode::ArrowUp => {
                        ShortcutsHandler::move_selection(ctx, engine, -1);
                        return;
                    },
                    KeyCode::PageDown => {
                        ShortcutsHandler::move_selection(ctx, engine, 8);
                        return;
                    },
                    KeyCode::PageUp => {
                        ShortcutsHandler::move_selection(ctx, engine, -8);
                        return;
                    },
                    KeyCode::Home | KeyCode::End if engine.shortcuts.input.is_empty() => {},
                    _ => {
                        match engine.shortcuts.input.handle_key(
                            key,
                            event.text.as_deref(),
                            ctx.key_modifiers,
                        ) {
                            TextInputOutcome::TextChanged => {
                                engine.shortcuts.selected = 0;
                                ShortcutsHandler::refresh_menu(ctx, engine, false);
                            },
                            TextInputOutcome::CursorChanged => {
                                ShortcutsHandler::refresh_menu(ctx, engine, true);
                            },
                            TextInputOutcome::Ignored => {},
                        }
                        // Consume other keys while browsing shortcuts.
                        return;
                    },
                }
            }
        }

        let app_modifier = ctx
            .key_modifiers
            .intersects(ModifiersState::CONTROL | ModifiersState::META | ModifiersState::ALT);

        // Helix F1 shortcut dialog is modal; Escape/F1 close it and arrows scroll it.
        let helix_dialog_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::HelixShortcuts
        };
        if is_pressed && !Self::is_modifier(key) && helix_dialog_open {
            if matches!(key, KeyCode::Escape | KeyCode::F1) {
                engine.escape(ctx);
                ctx.window.request_redraw();
                return;
            }
            if !app_modifier
                && !matches!(
                    key,
                    KeyCode::ArrowUp
                        | KeyCode::ArrowDown
                        | KeyCode::PageUp
                        | KeyCode::PageDown
                        | KeyCode::Home
                        | KeyCode::End
                )
            {
                return;
            }
        }

        // While a menu is open, arrow/Page/Home/End keys scroll it instead of
        // being forwarded to the shell. (The shortcuts table can be long.)
        // In Helix mode, an open non-modal context menu must not steal the
        // Helix cursor movement keys.
        let helix_focused = HelixController::is_active_focused(engine);
        let helix_context_menu_open = helix_focused
            && !matches!(
                engine.renderer.menu.pipeline.bindings.menu.cache_key,
                MenuCacheKey::Search | MenuCacheKey::HelixShortcuts | MenuCacheKey::Shortcuts
            );
        let helix_skip_menu_scroll = helix_focused
            && (app_modifier
                || engine.renderer.menu.pipeline.bindings.menu.cache_key == MenuCacheKey::Search);
        if is_pressed
            && !Self::is_modifier(key)
            && engine.renderer.menu.pipeline.bindings.menu.is_visible
            && !helix_context_menu_open
            && !helix_skip_menu_scroll
        {
            let moved = {
                let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
                let page = menu.visible_height.max(MENU_ITEM_HEIGHT);
                let delta = match key {
                    KeyCode::ArrowUp => -MENU_ITEM_HEIGHT,
                    KeyCode::ArrowDown => MENU_ITEM_HEIGHT,
                    KeyCode::PageUp => -page,
                    KeyCode::PageDown => page,
                    KeyCode::Home => -menu.max_scroll(),
                    KeyCode::End => menu.max_scroll(),
                    _ => 0.0,
                };
                delta != 0.0 && menu.scroll_by(delta)
            };
            if moved {
                engine.menu_render(ctx);
                ctx.window.request_redraw();
                return;
            }
            if matches!(
                key,
                KeyCode::ArrowUp
                    | KeyCode::ArrowDown
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End
            ) {
                return;
            }
        }

        // Per-pane Helix scrollback mode captures keys before prompt-mode
        // search, keymap, and PTY routing. Modified keys fall through to app
        // shortcuts unless the Helix search field is open. When a prefix
        // keymap is waiting for its second key, let the keymap resolve it
        // first so global prefix shortcuts keep working in Helix panes.
        let helix_prefix_pending = ctx.config.keymap.in_prefix_mode() && helix_focused;
        if is_pressed
            && !Self::is_modifier(key)
            && !helix_prefix_pending
            && let Some(dirty) = HelixController::handle_key(ctx, engine, key, &event)
        {
            if dirty {
                ctx.window.request_redraw();
            }
            return;
        }

        // Floating per-pane search bar input capture:
        // - Type to filter matches in the focused shell pane
        // - Enter closes the search bar and keeps the current match selected
        // - Esc closes the search bar and clears the match highlight
        // - SearchNext / SearchPrevious / SearchClear shortcuts still work
        if is_pressed && !Self::is_modifier(key) && !helix_prefix_pending && !helix_focused {
            let search_open = {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible && menu.cache_key == MenuCacheKey::Search
            };
            if search_open {
                use winit::keyboard::ModifiersState;
                // Allow search navigation/clear shortcuts while the search bar is open.
                let binding = KeyBinding {
                    key,
                    modifiers: ctx.key_modifiers,
                };
                if (ctx.config.keymap.in_prefix_mode()
                    || ctx.key_modifiers.intersects(
                        ModifiersState::CONTROL | ModifiersState::META | ModifiersState::ALT,
                    ))
                    && let Some(action) = ctx.config.keymap.action(binding)
                    && matches!(
                        action,
                        Action::Search
                            | Action::SearchNext
                            | Action::SearchPrevious
                            | Action::SearchClear
                            | Action::PrefixMode
                            | Action::PrefixInvalidCombination
                    )
                {
                    if ActionHandler::handle(ctx, engine, event_loop, conf_path, action) {
                        ctx.window.request_redraw();
                    }
                    return;
                }

                match key {
                    KeyCode::Escape => {
                        SearchHandler::clear(ctx, engine, true);
                        return;
                    },
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        // Close the search bar while keeping the current match selected.
                        engine.escape(ctx);
                        ctx.window.request_redraw();
                        return;
                    },
                    // Alt+C toggles case sensitivity inside the Find dialog.
                    KeyCode::KeyC
                        if ctx.key_modifiers.alt_key()
                            && !ctx.key_modifiers.control_key()
                            && !ctx.key_modifiers.meta_key() =>
                    {
                        SearchHandler::toggle_case(ctx, engine);
                        return;
                    },
                    _ => {
                        use crate::gui::widgets::TextInputOutcome;
                        let outcome = SearchHandler::focused_pane_pty_and_bounds(engine)
                            .map(|(pty, _)| {
                                pty.search.borrow_mut().input.handle_key(
                                    key,
                                    event.text.as_deref(),
                                    ctx.key_modifiers,
                                )
                            })
                            .unwrap_or(TextInputOutcome::Ignored);
                        match outcome {
                            TextInputOutcome::TextChanged => {
                                SearchHandler::update_query(ctx, engine);
                            },
                            TextInputOutcome::CursorChanged => {
                                SearchHandler::refresh_bar(ctx, engine);
                            },
                            TextInputOutcome::Ignored => {},
                        }
                        // Consume other keys while the search bar is open.
                        return;
                    },
                }
            }
        }

        let binding = KeyBinding {
            key,
            modifiers: ctx.key_modifiers,
        };

        // When the focused PTY explicitly requested Kitty `REPORT_ALL_KEYS_AS_ESCAPE_CODES`
        // (e.g. while recording a keybinding in `navix config`), bypass the terminal's own
        // keymap so shortcuts like Cmd+T, Cmd+W, Cmd+Q, Cmd+C, etc. reach the TUI directly.
        let pty_captures_all_keys = {
            let fp_visible = engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane
                .is_visible;
            if fp_visible {
                engine
                    .floating_pane_pty
                    .as_ref()
                    .is_some_and(|pty| pty.keyboard_encoder().kitty.flags.report_all)
            } else {
                engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .tab_bar
                    .active_ptys()
                    .first()
                    .is_some_and(|pty| pty.keyboard_encoder().kitty.flags.report_all)
            }
        };

        if is_pressed
            && !Self::is_modifier(key)
            && !pty_captures_all_keys
            && let Some(action) = ctx.config.keymap.action(binding)
        {
            let shell_screen = SearchHandler::focused_pane_pty_and_bounds(engine)
                .is_some_and(|(pty, _)| SearchHandler::is_shell_screen(pty));
            if !Self::should_bypass_helix_toggle(action, shell_screen) {
                if !event.repeat || Self::allow_repeat(action) {
                    let dirty = ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                    if dirty {
                        ctx.window.request_redraw();
                        return;
                    }
                    // If Escape had no UI overlay/menu to dismiss, forward it to the PTY!
                    if !matches!(action, Action::Escape) {
                        return;
                    }
                } else {
                    return;
                }
            }
        }

        // In Helix mode, unhandled modified keys must never reach the PTY.
        if is_pressed && HelixController::is_active_focused(engine) {
            return;
        }

        if is_pressed {
            // Pressing Enter in a shell clears any active search highlight/selection
            // while preserving the pane's last query for SearchNext / SearchPrevious.
            if matches!(key, KeyCode::Enter | KeyCode::NumpadEnter)
                && ctx.key_modifiers.is_empty()
                && let Some((pty, _)) = SearchHandler::focused_pane_pty_and_bounds(engine)
                && SearchHandler::is_shell_screen(pty)
                && pty.search.borrow().highlight_active
            {
                SearchHandler::clear(ctx, engine, false);
            }

            // Reset blink epoch so cursor is always visible right after a keystroke.
            engine.renderer.term.reset_blink_epoch();

            // If the floating pane is visible, route keyboard input to its PTY.
            let fp_visible = engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane
                .is_visible;
            if fp_visible {
                if let Some(fp_pty) = &engine.floating_pane_pty {
                    let encoder = fp_pty.keyboard_encoder();
                    let encoded = encoder.encode_press(
                        key,
                        event.text.as_deref(),
                        ctx.key_modifiers,
                        event.repeat,
                    );
                    if !encoded.is_empty() {
                        if Self::should_clear_selection_on_enter(
                            key,
                            ctx.key_modifiers,
                            !SearchHandler::is_shell_screen(fp_pty),
                            encoder.mouse_tracking_mode,
                        ) {
                            let mut sel = fp_pty.selection.get();
                            if sel.active {
                                sel.active = false;
                                fp_pty.selection.set(sel);
                                fp_pty.is_selecting.set(false);
                            }
                        }
                        fp_pty.scroll_target.set(None);
                        let _ = fp_pty.set_scroll_pos(0.0);
                        fp_pty.write(encoded.as_bytes());
                    }
                    ctx.window.request_redraw();
                }
                return;
            }

            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            let mut needs_redraw = false;
            for pty in tab_bar.active_ptys() {
                let encoder = pty.keyboard_encoder();
                let encoded = encoder.encode_press(
                    key,
                    event.text.as_deref(),
                    ctx.key_modifiers,
                    event.repeat,
                );
                if !encoded.is_empty() {
                    if Self::should_clear_selection_on_enter(
                        key,
                        ctx.key_modifiers,
                        !SearchHandler::is_shell_screen(pty),
                        encoder.mouse_tracking_mode,
                    ) {
                        let mut sel = pty.selection.get();
                        if sel.active {
                            sel.active = false;
                            pty.selection.set(sel);
                            pty.is_selecting.set(false);
                            needs_redraw = true;
                        }
                    }
                    pty.scroll_target.set(None);
                    needs_redraw |= pty.set_scroll_pos(0.0);
                    pty.write(encoded.as_bytes());
                }
            }
            if needs_redraw {
                ctx.window.request_redraw();
            }
            return;
        }

        if HelixController::is_active_focused(engine) {
            return;
        }

        // Release events: also check floating pane first.
        let fp_visible = engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_visible;
        if fp_visible {
            if let Some(fp_pty) = &engine.floating_pane_pty
                && let Some(encoded) = fp_pty
                    .keyboard_encoder()
                    .encode_release(key, ctx.key_modifiers)
            {
                fp_pty.write(encoded.as_bytes());
            }
            return;
        }

        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        for pty in tab_bar.active_ptys() {
            if let Some(encoded) = pty
                .keyboard_encoder()
                .encode_release(key, ctx.key_modifiers)
            {
                pty.write(encoded.as_bytes());
            }
        }
    }

    /// Full-screen / alt-screen programs own all keyboard input, so the Helix
    /// toggle binding must fall through to the PTY instead of being handled by
    /// the app keymap (or showing an entry-failure toast).
    fn should_bypass_helix_toggle(action: Action, shell_screen: bool) -> bool {
        matches!(action, Action::ToggleHelixMode) && !shell_screen
    }

    fn allow_repeat(action: Action) -> bool {
        matches!(
            action,
            Action::PaneResizeDown
                | Action::PaneResizeLeft
                | Action::PaneResizeRight
                | Action::PaneResizeUp
                | Action::PaneGotoDown
                | Action::PaneGotoLeft
                | Action::PaneGotoRight
                | Action::PaneGotoUp
        )
    }

    /// Returns true when pressing Enter should clear an active history selection:
    /// only on the normal shell screen (never in alternate-screen apps like
    /// Vim/Neovim/Helix/less or apps with mouse tracking enabled).
    fn should_clear_selection_on_enter(
        key: KeyCode,
        mods: ModifiersState,
        is_alt: bool,
        mouse_tracking_mode: u8,
    ) -> bool {
        matches!(key, KeyCode::Enter | KeyCode::NumpadEnter)
            && mods.is_empty()
            && !is_alt
            && mouse_tracking_mode == 0
    }

    fn is_modifier(key: KeyCode) -> bool {
        matches!(
            key,
            KeyCode::AltLeft
                | KeyCode::AltRight
                | KeyCode::ControlLeft
                | KeyCode::ControlRight
                | KeyCode::MetaLeft
                | KeyCode::MetaRight
                | KeyCode::ShiftLeft
                | KeyCode::ShiftRight
        )
    }
}

impl ModifiersChangedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, modifiers: Modifiers) {
        ctx.key_modifiers = modifiers.state();
        let pos = engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .state
            .mouse_position;
        let scale = ctx.screen.scale_factor.max(f32::EPSILON);
        if handlers::update_hovered_url(ctx, engine, pos[0] / scale, pos[1] / scale) {
            if engine.renderer.term.hovered_url.is_some() {
                engine.set_cursor_icon(ctx, CursorIcon::Pointer);
            } else {
                handlers::sync_pane_pointer_cursor(ctx, engine);
            }
            ctx.window.request_redraw();
        } else if engine.renderer.term.hovered_url.is_none() {
            handlers::sync_pane_pointer_cursor(ctx, engine);
        }
    }
}

#[cfg(test)]
mod tests {
    use winit::keyboard::{KeyCode, ModifiersState};

    use super::KeyboardInputHandler;

    #[test]
    fn enter_clears_selection_in_normal_shell_prompt_only() {
        assert!(KeyboardInputHandler::should_clear_selection_on_enter(
            KeyCode::Enter,
            ModifiersState::empty(),
            false,
            0,
        ));
        assert!(KeyboardInputHandler::should_clear_selection_on_enter(
            KeyCode::NumpadEnter,
            ModifiersState::empty(),
            false,
            0,
        ));
        // Must not affect alternate-screen apps like Vim / Neovim / Helix / less.
        assert!(!KeyboardInputHandler::should_clear_selection_on_enter(
            KeyCode::Enter,
            ModifiersState::empty(),
            true,
            0,
        ));
        // Must not affect apps with active mouse tracking on the main screen.
        assert!(!KeyboardInputHandler::should_clear_selection_on_enter(
            KeyCode::Enter,
            ModifiersState::empty(),
            false,
            2,
        ));
        // Modified Enter or other keys must not clear.
        assert!(!KeyboardInputHandler::should_clear_selection_on_enter(
            KeyCode::Enter,
            ModifiersState::SHIFT,
            false,
            0,
        ));
        assert!(!KeyboardInputHandler::should_clear_selection_on_enter(
            KeyCode::KeyA,
            ModifiersState::empty(),
            false,
            0,
        ));
    }

    #[test]
    fn helix_toggle_bypasses_keymap_in_alt_screen_programs() {
        use crate::gui::handlers::Action;

        assert!(KeyboardInputHandler::should_bypass_helix_toggle(
            Action::ToggleHelixMode,
            false
        ));
        assert!(!KeyboardInputHandler::should_bypass_helix_toggle(
            Action::ToggleHelixMode,
            true
        ));
        // Other app shortcuts remain unaffected by this bypass rule.
        assert!(!KeyboardInputHandler::should_bypass_helix_toggle(
            Action::Copy,
            false
        ));
    }
}
