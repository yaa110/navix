use winit::{
    event::{ElementState, KeyEvent, Modifiers},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
};

use crate::gui::{
    Context,
    handlers::ActionHandler,
    render::{
        Engine,
        operators::{MenuOperator, TabOperator},
    },
    widgets::{MENU_ITEM_HEIGHT, MenuCacheKey},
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

        // Searchable keyboard-shortcuts browser.
        if is_pressed && !Self::is_modifier(key) {
            let shortcuts_open = {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible && menu.cache_key == MenuCacheKey::Shortcuts
            };
            if shortcuts_open {
                match key {
                    KeyCode::Escape => {
                        if !engine.shortcuts.query.is_empty() {
                            engine.shortcuts.query.clear();
                            ActionHandler::refresh_shortcuts_menu(ctx, engine);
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
                    KeyCode::Backspace => {
                        if ctx.key_modifiers.meta_key() || ctx.key_modifiers.control_key() {
                            engine.shortcuts.query.clear();
                        } else {
                            engine.shortcuts.query.pop();
                        }
                        ActionHandler::refresh_shortcuts_menu(ctx, engine);
                        return;
                    },
                    KeyCode::KeyU if ctx.key_modifiers.control_key() => {
                        engine.shortcuts.query.clear();
                        ActionHandler::refresh_shortcuts_menu(ctx, engine);
                        return;
                    },
                    KeyCode::Enter | KeyCode::NumpadEnter => {
                        return;
                    },
                    // Let the generic menu-scroll block below handle these.
                    KeyCode::ArrowUp
                    | KeyCode::ArrowDown
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End => {},
                    _ => {
                        if let Some(text) = event.text.as_deref() {
                            let filtered: String =
                                text.chars().filter(|c| !c.is_control()).collect();
                            if !filtered.is_empty()
                                && !ctx.key_modifiers.intersects(
                                    winit::keyboard::ModifiersState::CONTROL
                                        | winit::keyboard::ModifiersState::META
                                        | winit::keyboard::ModifiersState::ALT,
                                )
                            {
                                engine.shortcuts.query.push_str(&filtered);
                                ActionHandler::refresh_shortcuts_menu(ctx, engine);
                                return;
                            }
                        }
                        // Consume other keys while browsing shortcuts.
                        return;
                    },
                }
            }
        }

        // While a menu is open, arrow/Page/Home/End keys scroll it instead of
        // being forwarded to the shell. (The shortcuts table can be long.)
        if is_pressed
            && !Self::is_modifier(key)
            && engine.renderer.menu.pipeline.bindings.menu.is_visible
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

        // Search UI input capture (functional search: type, Enter/Shift+Enter next/prev, Esc
        // close).
        if is_pressed && engine.search.active && !Self::is_modifier(key) {
            use winit::keyboard::{KeyCode, ModifiersState};
            match key {
                KeyCode::Escape => {
                    engine.search.active = false;
                    engine.search.query.clear();
                    engine.search.matches.clear();
                    engine.search.current = 0;
                    // Clear highlight
                    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                    for pty in tab_bar.active_ptys() {
                        let mut sel = pty.selection.get();
                        sel.active = false;
                        pty.selection.set(sel);
                    }
                    if let Some(ref pty) = engine.floating_pane_pty {
                        let mut sel = pty.selection.get();
                        sel.active = false;
                        pty.selection.set(sel);
                    }
                    ctx.window.request_redraw();
                    return;
                },
                KeyCode::Backspace => {
                    if ctx.key_modifiers.contains(ModifiersState::META) {
                        engine.search.query.clear();
                    } else {
                        engine.search.query.pop();
                    }
                    ActionHandler::update_search_matches(engine);
                    ActionHandler::apply_search_match(ctx, engine);
                    ctx.window.request_redraw();
                    return;
                },
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    if ctx.key_modifiers.contains(ModifiersState::SHIFT) {
                        ActionHandler::search_prev(engine, ctx);
                    } else if !engine.search.matches.is_empty() {
                        engine.search.current =
                            (engine.search.current + 1) % engine.search.matches.len();
                        ActionHandler::apply_search_match(ctx, engine);
                    }
                    ctx.window.request_redraw();
                    return;
                },
                _ => {
                    if let Some(text) = event.text.as_deref() {
                        // Ignore control chars except normal text input
                        let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                        if !filtered.is_empty()
                            && !ctx.key_modifiers.intersects(
                                ModifiersState::CONTROL
                                    | ModifiersState::META
                                    | ModifiersState::ALT,
                            )
                        {
                            engine.search.query.push_str(&filtered);
                            ActionHandler::update_search_matches(engine);
                            ActionHandler::apply_search_match(ctx, engine);
                            ctx.window.request_redraw();
                            return;
                        }
                    }
                },
            }
            // Consume non-shortcut keys while search is active so they don't leak to the PTY.
            if !ctx
                .key_modifiers
                .intersects(ModifiersState::CONTROL | ModifiersState::META | ModifiersState::ALT)
            {
                return;
            }
        }

        let binding = crate::manifest::KeyBinding {
            key,
            modifiers: ctx.key_modifiers,
        };

        if is_pressed
            && !Self::is_modifier(key)
            && let Some(action) = ctx.config.keymap.action(binding)
        {
            if !event.repeat || Self::allow_repeat(action) {
                let dirty = ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                if dirty {
                    ctx.window.request_redraw();
                    return;
                }
                // If Escape had no UI overlay/menu to dismiss, forward it to the PTY!
                if !matches!(action, crate::gui::handlers::Action::Escape) {
                    return;
                }
            } else {
                return;
            }
        }

        if is_pressed {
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
                    let encoded = fp_pty.keyboard_encoder().encode_press(
                        key,
                        event.text.as_deref(),
                        ctx.key_modifiers,
                        event.repeat,
                    );
                    if !encoded.is_empty() {
                        fp_pty.scroll_target.set(None);
                        let _ = fp_pty.set_scroll_pos(0.0);
                        fp_pty.write(encoded.as_bytes());
                    }
                    ctx.window.request_redraw();
                }
                return;
            }

            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            let mut scrolled_to_bottom = false;
            for pty in tab_bar.active_ptys() {
                let encoded = pty.keyboard_encoder().encode_press(
                    key,
                    event.text.as_deref(),
                    ctx.key_modifiers,
                    event.repeat,
                );
                if !encoded.is_empty() {
                    pty.scroll_target.set(None);
                    scrolled_to_bottom |= pty.set_scroll_pos(0.0);
                    pty.write(encoded.as_bytes());
                }
            }
            if scrolled_to_bottom {
                ctx.window.request_redraw();
            }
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

    fn allow_repeat(action: crate::gui::handlers::Action) -> bool {
        matches!(
            action,
            crate::gui::handlers::Action::PaneResizeDown
                | crate::gui::handlers::Action::PaneResizeLeft
                | crate::gui::handlers::Action::PaneResizeRight
                | crate::gui::handlers::Action::PaneResizeUp
                | crate::gui::handlers::Action::PaneGotoDown
                | crate::gui::handlers::Action::PaneGotoLeft
                | crate::gui::handlers::Action::PaneGotoRight
                | crate::gui::handlers::Action::PaneGotoUp
        )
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
    pub fn handle(ctx: &mut Context, modifiers: Modifiers) {
        ctx.key_modifiers = modifiers.state()
    }
}
