use crate::{
    gui::{
        AppMode, Context, Screen,
        handlers::HitObject,
        uniforms::{
            ButtonUniform, NEW_TAB_GAP, NEW_TAB_SIZE_FIXED, NewTabUniform, OverflowUniform,
            SIDEBAR_WIDTH, StateUniform, TOOLBAR_HEIGHT, ToolbarUniform, WINDOW_RADIUS,
        },
        widgets::{
            Scrollbar, TAB_HEIGHT, TABS_LEFT_INSET_HIDE_BUTTONS, TABS_LEFT_INSET_SHOW_BUTTONS,
            TabBar, TabBarBounds,
        },
    },
    manifest::{QuickTerminalPosition, TabBarPosition, Theme},
    utils::click::DoubleClick,
};

/// High-level CPU-side state for the chrome renderer.
pub struct ChromeBindings {
    pub state: StateUniform,
    pub button: ButtonUniform,
    pub toolbar: ToolbarUniform,
    pub overflow: OverflowUniform,
    pub new_tab: NewTabUniform,
    pub tab_bar: TabBar,
    pub tabs_scrollbar: Scrollbar,
    pub toolbar_double_click: DoubleClick,
    pub toolbar_double_clicked: bool,
    /// Whether the control-button area must be reserved in layout, even when
    /// AppKit draws the native traffic lights instead of our GPU buttons.
    control_area: bool,
    prev_hover_class: u8,
    mouse_seen: bool,
}

impl ChromeBindings {
    /// Creates new chrome bindings based on the application context.
    pub fn new(ctx: &Context) -> Self {
        let decorations = ctx.config.window.decorations_state();
        let theme = ctx.config.theme(ctx.is_dark);
        let mut bindings = Self {
            state: StateUniform::new(
                &theme.surface.primary.background,
                &ctx.screen,
                decorations.native,
                decorations.draw_custom_buttons,
                decorations.toolbar,
            ),
            button: ButtonUniform::new(ctx.is_dark, theme),
            toolbar: ToolbarUniform::new(ctx.is_dark, theme, ctx.config.tab.position),
            overflow: OverflowUniform::with_theme(ctx.is_dark, theme),
            new_tab: NewTabUniform::with_theme(ctx.is_dark, theme),
            tab_bar: {
                let mut tb = TabBar::new();
                tb.position = ctx.config.tab.position;
                tb
            },
            tabs_scrollbar: Scrollbar::new(ctx.is_dark, theme),
            toolbar_double_click: DoubleClick::new(),
            toolbar_double_clicked: false,
            control_area: decorations.custom_buttons,
            prev_hover_class: 0,
            mouse_seen: false,
        };
        bindings.update_quick_style(ctx);
        bindings.update_tab_bar();
        bindings
    }

    /// Applies Quick Terminal's square-corner and exposed-edge border policy.
    pub fn update_quick_style(&mut self, ctx: &Context) {
        let theme = ctx.config.theme(ctx.is_dark);
        let radius = if ctx.profile.square_corners {
            0.0
        } else {
            WINDOW_RADIUS
        };
        self.state.set_window_radius(radius);
        if matches!(ctx.mode, AppMode::Quick) {
            let edge = match ctx.config.quick_terminal.position {
                QuickTerminalPosition::Top => 1.0,
                QuickTerminalPosition::Bottom => 2.0,
            };
            self.state
                .set_quick_border(StateUniform::quick_border_color(ctx.is_dark, theme), edge);
        } else {
            self.state.set_quick_border([0.0; 4], 0.0);
        }
    }

    /// Updates visibility flags for chrome elements.
    pub fn update_visibility(
        &mut self,
        screen: &Screen,
        native_decorations: bool,
        draw_custom_buttons: bool,
        control_area: bool,
        show_toolbar: bool,
    ) {
        self.control_area = control_area;
        self.state
            .set_visiblity(native_decorations, draw_custom_buttons, show_toolbar);
        self.tab_bar
            .update_panes(screen, show_toolbar, control_area);
        self.update_tabs_scrollbar();
    }

    /// Updates the tab bar orientation (`top` or `left`) and relayouts.
    pub fn set_tab_bar_position(&mut self, position: TabBarPosition, screen: &Screen) {
        if self.tab_bar.position == position {
            return;
        }
        self.tab_bar.position = position;
        self.tab_bar.state.scroll_offset = 0.0;
        self.toolbar.set_position(position);
        self.update_tab_bar();
        self.update_pane_layout(screen);
    }

    /// Recomputes the tab bar layout.
    pub fn update_tab_bar(&mut self) {
        if !self.show_toolbar() {
            self.tab_bar.relayout(TabBarBounds::default());
            return;
        }

        let logical_w = self.state.resolution[0] / self.state.scale_factor;
        let logical_h = self.state.resolution[1] / self.state.scale_factor;

        if self.tab_bar.is_vertical() {
            let x = match self.tab_bar.position {
                TabBarPosition::Right => (logical_w - SIDEBAR_WIDTH).max(0.0),
                _ => 0.0,
            };
            let y = TOOLBAR_HEIGHT + 4.0;
            let height = (logical_h - y - 4.0).max(0.0);
            self.tab_bar.relayout(TabBarBounds {
                x,
                y,
                width: SIDEBAR_WIDTH,
                height,
            });
            self.new_tab
                .update_position(&self.tab_bar, &self.overflow, logical_h);
            self.update_tabs_scrollbar();
            return;
        }

        // Horizontal tab rows start after the window-control cluster whenever
        // the chrome reserves a control area (GPU buttons or native macOS
        // traffic lights, including when they follow the tab bar to the
        // bottom). Quick Terminal has no controls and keeps the compact inset.
        let x = if self.control_area {
            TABS_LEFT_INSET_SHOW_BUTTONS
        } else {
            TABS_LEFT_INSET_HIDE_BUTTONS
        };

        let buttons_space = self.overflow.margin_right
            + self.overflow.size
            + NEW_TAB_GAP
            + NEW_TAB_SIZE_FIXED * 2.0
            + NEW_TAB_GAP;
        let width = (logical_w - buttons_space - x).max(0.0);
        let y = match self.tab_bar.position {
            TabBarPosition::Bottom => (logical_h - TOOLBAR_HEIGHT).max(0.0),
            _ => TOOLBAR_HEIGHT - TAB_HEIGHT,
        };
        self.tab_bar.relayout(TabBarBounds {
            x,
            y,
            width,
            height: TAB_HEIGHT,
        });
        self.new_tab
            .update_position(&self.tab_bar, &self.overflow, logical_h);
        self.update_tabs_scrollbar();
    }

    /// Updates the scrollbar state.
    pub fn update_tabs_scrollbar(&mut self) -> bool {
        let (logical_mouse_x, logical_mouse_y) = if self.mouse_seen {
            (
                self.state.mouse_position[0] / self.state.scale_factor,
                self.state.mouse_position[1] / self.state.scale_factor,
            )
        } else {
            (f32::MAX, f32::MAX)
        };
        self.tabs_scrollbar.update(
            self.state.resolution[0] / self.state.scale_factor,
            self.state.resolution[1] / self.state.scale_factor,
            &self.tab_bar,
            self.show_toolbar(),
            logical_mouse_x,
            logical_mouse_y,
        )
    }

    /// Updates colors for all chrome elements.
    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.state.set_color(&theme.surface.primary.background);
        self.button.set_color(is_dark, theme);
        self.toolbar.set_color(is_dark, theme);
        self.overflow.set_color(is_dark, theme);
        self.new_tab.set_color(is_dark, theme);
        self.tabs_scrollbar.uniform.set_color(is_dark, theme);
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.state.update_screen(screen);
        self.update_tabs_scrollbar();
    }

    /// Triggers a layout update for all panes.
    pub fn update_pane_layout(&mut self, screen: &Screen) {
        self.tab_bar
            .update_panes(screen, self.show_toolbar(), self.control_area);
    }

    /// Updates the mouse position and re-evaluates hover states.
    pub fn update_mouse_position(&mut self, x: f32, y: f32) -> bool {
        self.state.mouse_position = [x, y];
        self.mouse_seen = true;
        let new_hover_class = self.hover_class();
        let mut dirty = new_hover_class != self.prev_hover_class;
        self.prev_hover_class = new_hover_class;
        dirty |= self.update_tabs_scrollbar();
        dirty
    }

    /// Updates the primary mouse button state.
    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.state.left_is_pressed = is_pressed.into();
    }

    /// Updates the theme-specific background color.
    pub fn update_theme(&mut self, theme: &Theme) {
        self.state.set_color(&theme.surface.primary.background);
    }

    /// Performs picking on chrome elements.
    pub fn hit_test(&self, logical_mouse_x: f32, logical_mouse_y: f32) -> HitObject {
        if self.custom_buttons() {
            let (bx, by) = self.toolbar.button_origin_px(
                self.state.scale_factor,
                self.state.resolution[0],
                self.state.resolution[1],
            );
            match self.button.hit_test(
                self.state.scale_factor,
                bx,
                by,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                HitObject::None => (),
                object => return object,
            };
        }

        if self.show_toolbar() {
            match self
                .tabs_scrollbar
                .hit_test(logical_mouse_x, logical_mouse_y)
            {
                HitObject::None => (),
                object => return object,
            };

            let (ox, oy) = self.toolbar.overflow_center_px(
                self.state.scale_factor,
                self.state.resolution[0],
                self.state.resolution[1],
                self.overflow.margin_right,
            );
            if self.overflow.hit_test(
                self.state.scale_factor,
                ox,
                oy,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                return HitObject::Overflow;
            }

            if self.new_tab.hit_test(
                self.state.scale_factor,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                return HitObject::TabNewButton;
            }
        }

        let toolbar_hit = self.show_toolbar()
            && self.toolbar.hit_test(
                self.state.scale_factor,
                self.state.resolution[0],
                self.state.resolution[1],
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            );

        match self.tab_bar.hit_test(
            logical_mouse_x,
            logical_mouse_y,
            self.show_toolbar(),
            self.custom_buttons(),
        ) {
            HitObject::None => (),
            HitObject::Pane(_) | HitObject::PaneBorder(..) if toolbar_hit => {
                return HitObject::Toolbar;
            },
            object => return object,
        };

        if toolbar_hit {
            return HitObject::Toolbar;
        }

        HitObject::None
    }

    fn show_toolbar(&self) -> bool {
        self.state.show_toolbar > 0.5
    }

    fn custom_buttons(&self) -> bool {
        self.state.custom_buttons > 0.5
    }

    fn hover_class(&self) -> u8 {
        if self.custom_buttons() {
            let (bx, by) = self.toolbar.button_origin_px(
                self.state.scale_factor,
                self.state.resolution[0],
                self.state.resolution[1],
            );
            if self.button.in_zone(
                self.state.scale_factor,
                bx,
                by,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                return 1;
            }
        }

        let (ox, oy) = self.toolbar.overflow_center_px(
            self.state.scale_factor,
            self.state.resolution[0],
            self.state.resolution[1],
            self.overflow.margin_right,
        );
        if self.show_toolbar()
            && self.overflow.hit_test(
                self.state.scale_factor,
                ox,
                oy,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            )
        {
            return 2;
        }

        if self.show_toolbar()
            && self.new_tab.hit_test(
                self.state.scale_factor,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            )
        {
            return 3;
        }

        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bindings_for_inset_test(
        position: TabBarPosition,
        native_decorations: bool,
        draw_custom_buttons: bool,
        control_area: bool,
    ) -> ChromeBindings {
        let theme = Theme::default_dark();
        let screen = Screen {
            scale_factor: 1.0,
            width: 1000,
            height: 800,
        };
        let mut bindings = ChromeBindings {
            state: StateUniform::new(
                &theme.surface.primary.background,
                &screen,
                native_decorations,
                draw_custom_buttons,
                true,
            ),
            button: ButtonUniform::new(false, &theme),
            toolbar: ToolbarUniform::new(false, &theme, position),
            overflow: OverflowUniform::new(false),
            new_tab: NewTabUniform::new(false),
            tab_bar: {
                let mut tab_bar = TabBar::new();
                tab_bar.position = position;
                tab_bar
            },
            tabs_scrollbar: Scrollbar::new(false, &theme),
            toolbar_double_click: DoubleClick::new(),
            toolbar_double_clicked: false,
            control_area,
            prev_hover_class: 0,
            mouse_seen: false,
        };
        bindings.update_visibility(
            &screen,
            native_decorations,
            draw_custom_buttons,
            control_area,
            true,
        );
        bindings.update_tab_bar();
        bindings
    }

    #[test]
    fn update_appearance_refreshes_toolbar_action_icon_colors() {
        let theme = Theme::default_dark();
        let screen = Screen {
            scale_factor: 1.0,
            width: 1000,
            height: 800,
        };
        let mut bindings = ChromeBindings {
            state: StateUniform::new(
                &theme.surface.primary.background,
                &screen,
                false,
                false,
                true,
            ),
            button: ButtonUniform::new(true, &theme),
            toolbar: ToolbarUniform::new(true, &theme, TabBarPosition::Top),
            overflow: OverflowUniform::new(true),
            new_tab: NewTabUniform::new(true),
            tab_bar: TabBar::new(),
            tabs_scrollbar: Scrollbar::new(true, &theme),
            toolbar_double_click: DoubleClick::new(),
            toolbar_double_clicked: false,
            control_area: false,
            prev_hover_class: 0,
            mouse_seen: false,
        };
        let mut spec = (*theme).clone();
        spec.surface.primary.foreground = crate::color::Color::new(12, 34, 56, 1.0);
        let custom = Theme::Owned(Box::new(spec));
        bindings.update_appearance(false, &custom);
        let expected: [f32; 4] = (&custom.surface.primary.foreground).into();
        assert_eq!(bindings.overflow.icon_rgba, expected);
        assert_eq!(bindings.new_tab.icon_rgba, expected);
    }

    #[test]
    fn bottom_tab_bar_reserves_space_for_native_controls() {
        let bindings = bindings_for_inset_test(TabBarPosition::Bottom, true, false, true);
        assert_eq!(bindings.tab_bar.bounds.x, TABS_LEFT_INSET_SHOW_BUTTONS);
    }

    #[test]
    fn bottom_tab_bar_reserves_space_for_custom_controls() {
        let bindings = bindings_for_inset_test(TabBarPosition::Bottom, false, true, true);
        assert_eq!(bindings.tab_bar.bounds.x, TABS_LEFT_INSET_SHOW_BUTTONS);
    }

    #[test]
    fn bottom_tab_bar_without_controls_keeps_compact_inset() {
        let bindings = bindings_for_inset_test(TabBarPosition::Bottom, false, false, false);
        assert_eq!(bindings.tab_bar.bounds.x, TABS_LEFT_INSET_HIDE_BUTTONS);
    }
}
