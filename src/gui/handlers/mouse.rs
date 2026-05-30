use cursor_icon::CursorIcon;
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton, MouseScrollDelta},
    event_loop::ActiveEventLoop,
};

use crate::gui::{
    Context,
    handlers::{Action, ActionHandler, HitObject, close_window},
    render::{
        Engine,
        operators::{FloatingPaneOperator, MenuOperator, PaneOperator, TabOperator},
    },
    uniforms::TOOLBAR_HEIGHT,
    widgets::{
        MenuCacheKey, MenuItem, PANE_BORDER_HIT_AREA, SCROLLBAR_WHEEL_STEP,
        TABS_LEFT_INSET_SHOW_BUTTONS,
    },
};

fn send_mouse_event(
    ctx: &Context,
    engine: &Engine,
    col: f32,
    row: f32,
    button: u8,
    press: bool,
    mods: u8,
) {
    if ctx.keyboard_encoder.mouse_tracking_mode == 0 {
        return;
    }
    let cell_w = ctx.glyph_size.0.max(1.0);
    let cell_h = ctx.glyph_size.1.max(1.0);
    let cell_col = ((col).max(0.0) / cell_w) as u16;
    let cell_row = ((row).max(0.0) / cell_h) as u16;
    if let Some(seq) = ctx.keyboard_encoder.encode_mouse(
        cell_col,
        cell_row,
        button,
        press,
        mods,
        cell_w as u16,
        cell_h as u16,
    ) {
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        for pty in tab_bar.active_ptys() {
            if let Err(err) = pty.write(seq.as_bytes()) {
                tracing::error!(error = %err, "failed to write mouse event");
            }
        }
    }
}

fn mouse_mods(ctx: &Context) -> u8 {
    let mods = ctx.key_modifiers;
    let mut m = 0u8;
    if mods.shift_key() {
        m |= 4;
    }
    if mods.alt_key() {
        m |= 8;
    }
    if mods.control_key() {
        m |= 16;
    }
    m
}

/// Responds to mouse movement.
pub struct PointerMovedHandler;

/// Responds to mouse button clicks and presses.
pub struct PointerButtonHandler;

/// Responds to mouse wheel scrolling.
pub struct MouseWheelHandler;

impl PointerMovedHandler {
    /// Updates mouse position and handles hover and drag interactions.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, position: PhysicalPosition<f64>) {
        let x = position.x as f32;
        let y = position.y as f32;
        let scale_factor = ctx.screen.scale_factor;

        if ctx.keyboard_encoder.mouse_tracking_mode >= 3 {
            let pane_x = x / scale_factor;
            let pane_y = y / scale_factor - TOOLBAR_HEIGHT;
            if pane_y >= 0.0 {
                let mods = mouse_mods(ctx);
                let btn = 0u8;
                send_mouse_event(ctx, engine, pane_x, pane_y, btn, true, mods);
            }
        }

        if engine.floating_pane_is_dragging() {
            engine.floating_pane_drag_to(ctx, x / scale_factor, y / scale_factor);
            ctx.window.request_redraw();
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        if engine.floating_pane_is_resizing() {
            engine.floating_pane_resize_to(ctx, x / scale_factor, y / scale_factor);
            ctx.window.request_redraw();
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            if fp.is_visible
                && matches!(
                    fp.hit_test(x / scale_factor, y / scale_factor, ctx.screen.scale_factor),
                    HitObject::FloatingPaneResize
                )
            {
                ctx.window
                    .set_cursor(winit::cursor::Cursor::Icon(CursorIcon::NwseResize));
            } else {
                ctx.window
                    .set_cursor(winit::cursor::Cursor::Icon(CursorIcon::Default));
            }
        }

        if engine.tab_is_dragging() {
            if engine.tab_drag_to(ctx, x / scale_factor) {
                ctx.window.request_redraw();
            }
            engine.update_mouse_position(ctx, x, y);
            return;
        }

        if engine.pane_is_border_dragging() {
            if engine.pane_border_drag_to(ctx, x / scale_factor, y / scale_factor) {
                ctx.window.request_redraw();
            }
            engine.update_mouse_position(ctx, x, y);
            let border_count = engine.pane_border_drag_count();

            let cursor = if engine.renderer.menu.pipeline.bindings.menu.is_visible {
                CursorIcon::Default
            } else if border_count >= 2 {
                CursorIcon::Move
            } else if let Some(direction) = engine.pane_border_drag_direction() {
                use navix_bsp_tree::Direction;
                match direction {
                    Direction::Up | Direction::Down => CursorIcon::NsResize,
                    Direction::Left | Direction::Right => CursorIcon::EwResize,
                }
            } else {
                CursorIcon::Default
            };
            ctx.window.set_cursor(winit::cursor::Cursor::Icon(cursor));

            return;
        }

        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            let borders =
                pane_state.find_borders(x / scale_factor, y / scale_factor, PANE_BORDER_HIT_AREA);
            if !borders.is_empty() {
                let cursor = if engine.renderer.menu.pipeline.bindings.menu.is_visible {
                    CursorIcon::Default
                } else if borders.len() >= 2 {
                    CursorIcon::Move
                } else if let Some((_, split)) = borders.first() {
                    use navix_bsp_tree::Split;
                    match split {
                        Split::Vertical => CursorIcon::EwResize,
                        Split::Horizontal => CursorIcon::NsResize,
                    }
                } else {
                    CursorIcon::Default
                };
                ctx.window.set_cursor(winit::cursor::Cursor::Icon(cursor));
            } else {
                let fp = &engine
                    .renderer
                    .floating_pane
                    .pipeline
                    .bindings
                    .floating_pane;
                if fp.is_visible
                    && matches!(
                        fp.hit_test(x / scale_factor, y / scale_factor, ctx.screen.scale_factor),
                        HitObject::FloatingPaneResize
                    )
                {
                    ctx.window
                        .set_cursor(winit::cursor::Cursor::Icon(CursorIcon::NwseResize));
                } else {
                    ctx.window
                        .set_cursor(winit::cursor::Cursor::Icon(CursorIcon::Default));
                }
            }
        } else {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            if fp.is_visible
                && matches!(
                    fp.hit_test(x / scale_factor, y / scale_factor, ctx.screen.scale_factor),
                    HitObject::FloatingPaneResize
                )
            {
                ctx.window
                    .set_cursor(winit::cursor::Cursor::Icon(CursorIcon::NwseResize));
            } else {
                ctx.window
                    .set_cursor(winit::cursor::Cursor::Icon(CursorIcon::Default));
            }
        }

        let mut dirty = engine.floating_pane_update_hover(x / scale_factor, y / scale_factor);

        if engine.tab_is_scrollbar_dragging() {
            dirty |= engine.tab_scrollbar_drag_to(ctx, x / scale_factor);
        } else if engine.renderer.menu.pipeline.bindings.menu.is_visible {
            dirty = engine
                .renderer
                .menu
                .pipeline
                .bindings
                .menu
                .update_hover(x / scale_factor, y / scale_factor);
            if dirty {
                engine.menu_update();
            }
        }

        dirty |= engine.update_mouse_position(ctx, x, y);

        if dirty {
            ctx.window.request_redraw();
        }
    }
}

impl PointerButtonHandler {
    /// Handles mouse button events by performing picking and dispatching actions.
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        state: ElementState,
        button: ButtonSource,
        position: PhysicalPosition<f64>,
    ) {
        let is_pressed = matches!(state, ElementState::Pressed);
        let mut dirty = false;

        let scale_factor = ctx.screen.scale_factor;
        let x = position.x as f32;
        let y = position.y as f32;
        let pane_x = x / scale_factor;
        let pane_y = y / scale_factor - TOOLBAR_HEIGHT;

        if pane_y >= 0.0 && ctx.keyboard_encoder.mouse_tracking_mode > 0 {
            let mods = mouse_mods(ctx);
            let (btn, scroll) = mouse_button_kind(&button);
            if scroll {
                let scr_btn = if btn == 5 { 5u8 } else { 4u8 };
                send_mouse_event(ctx, engine, pane_x, pane_y, scr_btn, true, mods);
            } else {
                send_mouse_event(ctx, engine, pane_x, pane_y, btn, is_pressed, mods);
            }
        }

        if is_pressed {
            if matches!(button, ButtonSource::Mouse(MouseButton::Left)) {
                dirty |= Self::on_press(ctx, engine, position);
            }
        } else {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_click(ctx, engine, event_loop, conf_path, position);
                },
                ButtonSource::Mouse(MouseButton::Right) => {
                    // TODO show context menu when mouse is_pressed (not when released). It should
                    // handle movement.
                    dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                },
                _ => (),
            };
        }

        engine.update_mouse_pressed(ctx, is_pressed);

        if dirty {
            ctx.window.request_redraw();
        }
    }

    fn on_press(ctx: &Context, engine: &mut Engine, position: PhysicalPosition<f64>) -> bool {
        if engine.renderer.menu.pipeline.bindings.menu.is_visible {
            return false;
        }

        engine.tab_reset_pending_close();

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            match fp.hit_test(logical_mouse_x, logical_mouse_y, ctx.screen.scale_factor) {
                HitObject::FloatingPaneClose => {
                    engine.floating_pane_close_pressed();
                    return true;
                },
                HitObject::FloatingPaneTopBar => {
                    engine.floating_pane_drag_begin(logical_mouse_x, logical_mouse_y);
                    return true;
                },
                HitObject::FloatingPaneResize => {
                    engine.floating_pane_resize_begin(logical_mouse_x, logical_mouse_y);
                    return true;
                },
                HitObject::FloatingPaneBody => {
                    return true;
                },
                _ => (),
            }
        }

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;
        match bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::Toolbar => {
                bindings.toolbar_double_clicked = bindings
                    .toolbar_double_click
                    .check(logical_mouse_x, logical_mouse_y);
                if !bindings.toolbar_double_clicked {
                    let _ = ctx.window.drag_window().map_err(|err| {
                        tracing::error!(error = %err, "failed to drag window");
                    });
                }
                false
            },
            HitObject::TabsScrollbarThumb => {
                engine.tab_scrollbar_drag_begin();
                true
            },
            HitObject::TabsScrollbarTrack => {
                engine.tab_scrollbar_jump(ctx, logical_mouse_x);
                true
            },
            HitObject::Tab(id, _) => engine.tab_drag_begin(ctx, id, logical_mouse_x),
            HitObject::Pane(id) => engine.pane_focus(ctx, id),
            HitObject::PaneBorder(split_id, direction) => {
                engine.pane_border_drag_begin(
                    split_id,
                    direction,
                    logical_mouse_x,
                    logical_mouse_y,
                );
                true
            },
            HitObject::CloseButton | HitObject::MaximizeButton | HitObject::MinimizeButton => true,
            _ => false,
        }
    }

    fn on_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
    ) -> bool {
        if engine.floating_pane_is_dragging() {
            engine.floating_pane_drag_end();
            return true;
        }

        if engine.floating_pane_is_resizing() {
            engine.floating_pane_resize_end();
            return true;
        }

        if engine.floating_pane_close_is_pressed() {
            engine.floating_pane_close(ctx);
            return true;
        }

        if engine.tab_is_dragging() {
            return engine.tab_drag_end(ctx);
        }

        if engine.pane_is_border_dragging() {
            engine.pane_border_drag_end();
            return true;
        }

        if engine.tab_is_scrollbar_dragging() {
            engine.tab_scrollbar_drag_end();
            return true;
        }

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        match menu.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::MenuAction(action) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                return dirty;
            },
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => return engine.escape(ctx),
            _ => (),
        };

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;
        match bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::CloseButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::Quit)
            },
            HitObject::MinimizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMinimize)
            },
            HitObject::MaximizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMaximize)
            },
            HitObject::Overflow => {
                menu.set_items(MenuCacheKey::OverflowMenu, MenuItem::overflow_items())
                    .show(
                        ctx,
                        ctx.screen.logical_width(),
                        bindings.toolbar.height - bindings.overflow.line_gap,
                    );
                engine.menu_render(ctx);
                true
            },
            HitObject::TabCloseButton(id) => {
                engine.tab_close(ctx, id);
                if engine.tab_is_empty() {
                    close_window(ctx, event_loop);
                }
                true
            },
            HitObject::TabNewButton => {
                engine.tab_create_new_button(ctx);
                true
            },
            HitObject::Toolbar => {
                if bindings.toolbar_double_clicked {
                    bindings.toolbar_double_clicked = false;
                    return ActionHandler::handle(
                        ctx,
                        engine,
                        event_loop,
                        conf_path,
                        Action::WindowMaximize,
                    );
                }
                false
            },
            _ => false,
        }
    }

    fn on_right_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
    ) -> bool {
        engine.tab_reset_pending_close();

        let logical_mouse_x = position.x as f32 / ctx.screen.scale_factor;
        let logical_mouse_y = position.y as f32 / ctx.screen.scale_factor;

        {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            let hit = fp.hit_test(logical_mouse_x, logical_mouse_y, ctx.screen.scale_factor);
            if hit == HitObject::FloatingPaneBody {
                let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
                menu.set_items(MenuCacheKey::FloatingPane, MenuItem::floating_pane_items())
                    .show(ctx, logical_mouse_x, logical_mouse_y);
                engine.menu_render(ctx);
                return true;
            }
            if !matches!(hit, HitObject::None) {
                engine.escape(ctx);
                return true;
            }
        }

        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        match menu.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::MenuAction(action) => {
                let mut dirty = engine.escape(ctx);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                return dirty;
            },
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => (),
            _ => (),
        };

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;

        if let HitObject::Tab(id, pinned) = bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            menu.set_items(
                if pinned {
                    MenuCacheKey::PinnedTabMenu
                } else {
                    MenuCacheKey::TabMenu
                },
                MenuItem::tab_items(id, pinned),
            )
            .show(ctx, logical_mouse_x, logical_mouse_y);
            engine.menu_render(ctx);
            return true;
        };

        let decorations = ctx.config.window.decorations_state();
        if logical_mouse_y < TOOLBAR_HEIGHT
            && (decorations.toolbar
                || (decorations.custom_buttons && logical_mouse_x < TABS_LEFT_INSET_SHOW_BUTTONS))
        {
            return engine.escape(ctx);
        }

        menu.set_items(
            MenuCacheKey::ContextMenu,
            MenuItem::context_items(logical_mouse_x, logical_mouse_y),
        )
        .show(ctx, logical_mouse_x, logical_mouse_y);
        engine.menu_render(ctx);
        true
    }
}

impl MouseWheelHandler {
    /// Handles mouse wheel scrolling, particularly for the tab bar.
    pub fn handle(
        ctx: &Context,
        engine: &mut Engine,
        delta: MouseScrollDelta,
        position: PhysicalPosition<f64>,
    ) {
        let scale_factor = ctx.screen.scale_factor;
        let x = position.x as f32 / scale_factor;
        let y = position.y as f32 / scale_factor;

        if y > TOOLBAR_HEIGHT && ctx.keyboard_encoder.mouse_tracking_mode > 0 {
            let pane_x = x;
            let pane_y = y - TOOLBAR_HEIGHT;
            let mods = mouse_mods(ctx);
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, dy) => dy,
                MouseScrollDelta::PixelDelta(p) => {
                    if p.y > 0.0 {
                        1.0
                    } else if p.y < 0.0 {
                        -1.0
                    } else {
                        0.0
                    }
                },
            };
            if dy > 0.0 {
                send_mouse_event(ctx, engine, pane_x, pane_y, 4, true, mods);
            } else if dy < 0.0 {
                send_mouse_event(ctx, engine, pane_x, pane_y, 5, true, mods);
            }
        }
        if engine.renderer.menu.pipeline.bindings.menu.is_visible || !engine.tab_bar_in_zone(x, y) {
            return;
        }

        let dx = match delta {
            MouseScrollDelta::LineDelta(dx, _) => dx * SCROLLBAR_WHEEL_STEP,
            MouseScrollDelta::PixelDelta(p) => p.x as f32,
        };
        if dx.abs() <= f32::EPSILON {
            return;
        }

        if engine.tab_scroll(ctx, -dx) {
            ctx.window.request_redraw();
        }
    }
}

fn mouse_button_kind(button: &ButtonSource) -> (u8, bool) {
    match button {
        ButtonSource::Mouse(MouseButton::Left) => (0, false),
        ButtonSource::Mouse(MouseButton::Middle) => (1, false),
        ButtonSource::Mouse(MouseButton::Right) => (2, false),
        ButtonSource::Mouse(MouseButton::Back) => (3, false),
        ButtonSource::Mouse(MouseButton::Forward) => (4, false),
        _ => (0, false),
    }
}
