use crate::gui::{
    Context,
    handlers::{Action, ActionHandler, HitObject},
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
use cursor_icon::CursorIcon;
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton, MouseScrollDelta},
    event_loop::ActiveEventLoop,
};

pub struct PointerMovedHandler;

pub struct PointerButtonHandler;

pub struct MouseWheelHandler;

impl PointerMovedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, position: PhysicalPosition<f64>) {
        let x = position.x as f32;
        let y = position.y as f32;
        let scale_factor = ctx.screen.scale_factor;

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

        // Check hover on pane borders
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
                // Cursor: diagonal resize when hovering resize area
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
            // Cursor: diagonal resize when hovering resize area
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

        if is_pressed {
            if matches!(button, ButtonSource::Mouse(MouseButton::Left)) {
                dirty |= Self::on_press(ctx, engine, position);
            }
        } else {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_click(ctx, engine, event_loop, conf_path, position);
                }
                ButtonSource::Mouse(MouseButton::Right) => {
                    // TODO show context menu when mouse is_pressed (not when released). It should handle movement.
                    dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                }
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

        // Floating pane takes priority over pane and tab hits.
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
                }
                HitObject::FloatingPaneTopBar => {
                    engine.floating_pane_drag_begin(logical_mouse_x, logical_mouse_y);
                    return true;
                }
                HitObject::FloatingPaneResize => {
                    engine.floating_pane_resize_begin(logical_mouse_x, logical_mouse_y);
                    return true;
                }
                HitObject::FloatingPaneBody => {
                    return true;
                }
                _ => (),
            }
        }

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;
        match bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::Toolbar => {
                let _ = ctx.window.drag_window().map_err(|err| {
                    tracing::error!(error = %err, "failed to drag window");
                });
                false
            }
            HitObject::TabsScrollbarThumb => {
                engine.tab_scrollbar_drag_begin();
                true
            }
            HitObject::TabsScrollbarTrack => {
                engine.tab_scrollbar_jump(ctx, logical_mouse_x);
                true
            }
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
            }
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
            }
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => return engine.escape(ctx),
            _ => (),
        };

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;
        match bindings.hit_test(logical_mouse_x, logical_mouse_y) {
            HitObject::CloseButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::Quit)
            }
            HitObject::MinimizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMinimize)
            }
            HitObject::MaximizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMaximize)
            }
            HitObject::Overflow => {
                menu.set_items(MenuCacheKey::OverflowMenu, MenuItem::overflow_items())
                    .show(
                        ctx,
                        ctx.screen.logical_width(),
                        bindings.toolbar.height - bindings.overflow.line_gap,
                    );
                engine.menu_render(ctx);
                true
            }
            HitObject::TabCloseButton(id) => {
                engine.tab_close(ctx, id);
                if engine.tab_is_empty() {
                    event_loop.exit();
                }
                true
            }
            HitObject::TabNewButton => {
                engine.tab_create_new_button(ctx);
                true
            }
            HitObject::Toolbar => {
                if bindings
                    .toolbar_double_click
                    .check(logical_mouse_x, logical_mouse_y)
                {
                    return ActionHandler::handle(
                        ctx,
                        engine,
                        event_loop,
                        conf_path,
                        Action::WindowMaximize,
                    );
                }
                false
            }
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

        // Check floating pane first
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
            }
            HitObject::MenuSplitter => return false,
            HitObject::MenuOutside => (),
            _ => (),
        };

        let bindings = &mut engine.renderer.chrome.pipeline.bindings;

        // Show tab menu.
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

        // Show context menu.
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
    pub fn handle(
        ctx: &Context,
        engine: &mut Engine,
        delta: MouseScrollDelta,
        position: PhysicalPosition<f64>,
    ) {
        let scale_factor = ctx.screen.scale_factor;
        let x = position.x as f32 / scale_factor;
        let y = position.y as f32 / scale_factor;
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

        // Wheel right (positive dx) → scroll content left → scroll_offset increases.
        if engine.tab_scroll(ctx, -dx) {
            ctx.window.request_redraw();
        }
    }
}
