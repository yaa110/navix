use crate::{
    gui::{
        Context, Screen,
        uniforms::{ButtonUniform, OverflowUniform, StateUniform, TOOLBAR_HEIGHT, ToolbarUniform},
        widgets::{
            Menu, Scrollbar, TAB_HEIGHT, TABS_LEFT_INSET_HIDE_BUTTONS,
            TABS_LEFT_INSET_SHOW_BUTTONS, TabBar, TabBarBounds, TabId,
        },
    },
    manifest::{Action, Decorations, Theme},
};

pub struct ChromeBindings {
    pub state: StateUniform,
    pub button: ButtonUniform,
    pub toolbar: ToolbarUniform,
    pub overflow: OverflowUniform,
    pub menu: Menu,
    pub tab_bar: TabBar,
    pub tabs_scrollbar: Scrollbar,
    prev_hover_class: u8,
    mouse_seen: bool,
}

pub enum HitObject {
    CloseButton,
    MaximizeButton,
    MinimizeButton,
    MenuAction(Action),
    MenuOutside,
    MenuSplitter,
    Overflow,
    Tab(TabId),
    TabCloseButton(TabId),
    TabsScrollbarThumb,
    TabsScrollbarTrack,
    Toolbar,
    None,
}

impl ChromeBindings {
    pub fn new(ctx: &Context) -> Self {
        let mut bindings = Self {
            state: StateUniform::new(
                &ctx.config.theme(ctx.is_dark).surface.primary.background,
                &ctx.screen,
                matches!(ctx.config.window.decorations, Decorations::Native),
                matches!(ctx.config.window.decorations, Decorations::Custom),
                ctx.config.window.toolbar,
            ),
            button: ButtonUniform::new(ctx.is_dark),
            toolbar: ToolbarUniform::new(ctx.is_dark),
            overflow: OverflowUniform::new(ctx.is_dark),
            menu: Menu::new(ctx.is_dark),
            tab_bar: TabBar::new(),
            tabs_scrollbar: Scrollbar::new(ctx.is_dark),
            prev_hover_class: 0,
            mouse_seen: false,
        };
        bindings.update_tab_bar();
        bindings
    }

    pub fn update_visibility(
        &mut self,
        native_decorations: bool,
        custom_buttons: bool,
        show_toolbar: bool,
    ) {
        self.state
            .set_visiblity(native_decorations, custom_buttons, show_toolbar);
        self.update_tabs_scrollbar();
    }

    pub fn update_tab_bar(&mut self) {
        if self.state.show_toolbar < 0.5 {
            self.tab_bar.relayout(TabBarBounds::default());
            return;
        }

        let logical_w = self.state.resolution[0] / self.state.scale_factor;
        let x = if self.state.custom_buttons > 0.5 {
            TABS_LEFT_INSET_SHOW_BUTTONS
        } else {
            TABS_LEFT_INSET_HIDE_BUTTONS
        };

        let right = (logical_w - self.overflow.margin_right * 2.0 - self.overflow.size)
            .max(x + self.overflow.margin_right);
        self.tab_bar.relayout(TabBarBounds {
            x,
            y: TOOLBAR_HEIGHT - TAB_HEIGHT,
            width: right - x,
            height: TAB_HEIGHT,
        });
        self.update_tabs_scrollbar();
    }

    pub fn update_tabs_scrollbar(&mut self) -> bool {
        let mouse_y_logical = if self.mouse_seen {
            self.state.mouse_position[1] / self.state.scale_factor
        } else {
            f32::MAX
        };
        self.tabs_scrollbar.update(
            self.state.resolution[0] / self.state.scale_factor,
            self.tab_bar.bounds.width,
            self.tab_bar.content_width(),
            self.tab_bar.state.scroll_offset,
            self.tab_bar.has_overflow(),
            self.state.show_toolbar > 0.5,
            mouse_y_logical,
        )
    }

    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.state.set_color(&theme.surface.primary.background);
        self.button.set_color(is_dark);
        self.toolbar.set_color(is_dark);
        self.overflow.set_color(is_dark);
        self.menu.uniform.set_color(is_dark);
        self.tabs_scrollbar.uniform.set_color(is_dark);
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.state.update_screen(screen);
        self.update_tabs_scrollbar();
    }

    pub fn update_mouse_position(&mut self, x: f32, y: f32) -> bool {
        self.state.mouse_position = [x, y];
        self.mouse_seen = true;
        let new_hover_class = self.hover_class();
        let mut dirty = new_hover_class != self.prev_hover_class;
        self.prev_hover_class = new_hover_class;
        dirty |= self.update_tabs_scrollbar();
        dirty
    }

    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.state.left_is_pressed = is_pressed.into();
    }

    pub fn update_theme(&mut self, theme: &Theme) {
        self.state.set_color(&theme.surface.primary.background);
    }

    pub fn hit_test(&self) -> HitObject {
        let logical_mouse_x = self.state.mouse_position[0] / self.state.scale_factor;
        let logical_mouse_y = self.state.mouse_position[1] / self.state.scale_factor;

        if self.menu.is_visible {
            return self
                .menu
                .hit_test(logical_mouse_x, logical_mouse_y)
                .map(|id| {
                    id.map(HitObject::MenuAction)
                        .unwrap_or(HitObject::MenuSplitter)
                })
                .unwrap_or(HitObject::MenuOutside);
        }

        if self.state.custom_buttons > 0.5 {
            match self.button.hit_test(
                self.state.scale_factor,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                HitObject::None => (),
                object => return object,
            };
        }

        if self.state.show_toolbar > 0.5 {
            match self
                .tabs_scrollbar
                .hit_test(logical_mouse_x, logical_mouse_y)
            {
                HitObject::None => (),
                object => return object,
            };

            if self.overflow.hit_test(
                self.state.scale_factor,
                self.state.resolution[0],
                self.toolbar.height,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                return HitObject::Overflow;
            }

            if let Some(object) = self.tab_bar.hit_test(logical_mouse_x, logical_mouse_y) {
                return object;
            }

            if self
                .toolbar
                .hit_test(self.state.scale_factor, self.state.mouse_position[1])
            {
                return HitObject::Toolbar;
            }
        }

        HitObject::None
    }

    fn hover_class(&self) -> u8 {
        if self.state.custom_buttons > 0.5
            && self.button.in_zone(
                self.state.scale_factor,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            )
        {
            return 1;
        }

        if self.state.show_toolbar > 0.5
            && self.overflow.hit_test(
                self.state.scale_factor,
                self.state.resolution[0],
                self.toolbar.height,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            )
        {
            return 2;
        }

        0
    }
}
