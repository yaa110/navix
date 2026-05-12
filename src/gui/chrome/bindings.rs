use crate::{
    gui::{
        Context, Screen,
        uniforms::{ButtonUniform, OverflowUniform, StateUniform, ToolbarUniform},
        widgets::{Menu, MenuID},
    },
    manifest::{Config, Theme},
};

pub struct ChromeBindings {
    pub state: StateUniform,
    pub button: ButtonUniform,
    pub toolbar: ToolbarUniform,
    pub overflow: OverflowUniform,
    pub menu: Menu,
    prev_hover_class: u8,
}

pub enum HitObject {
    None,
    CloseButton,
    MinimizeButton,
    MaximizeButton,
    Toolbar,
    Overflow,
    MenuAction(MenuID),
    MenuSplitter,
    MenuOutside,
}

impl ChromeBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            state: StateUniform::new(
                &ctx.config.theme.surface.primary.background,
                &ctx.screen,
                ctx.config.window.buttons,
                ctx.config.window.decorations,
            ),
            button: ButtonUniform::new(ctx.is_dark),
            toolbar: ToolbarUniform::new(ctx.is_dark),
            overflow: OverflowUniform::new(ctx.is_dark),
            menu: Menu::new(ctx.is_dark),
            prev_hover_class: 0,
        }
    }

    pub fn update_visibility(&mut self, buttons: bool, decorations: bool) {
        self.state.set_visiblity(buttons, decorations);
    }

    pub fn update_appearance(&mut self, is_dark: bool) {
        self.button.set_color(is_dark);
        self.toolbar.set_color(is_dark);
        self.overflow.set_color(is_dark);
        self.menu.uniform.set_color(is_dark);
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.state.update_screen(screen);
    }

    pub fn update_mouse_position(&mut self, x: f32, y: f32) -> bool {
        self.state.mouse_position = [x, y];
        let new_hover_class = self.hover_class();
        let dirty = new_hover_class != self.prev_hover_class;
        self.prev_hover_class = new_hover_class;
        dirty
    }

    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.state.left_is_pressed = is_pressed.into();
    }

    pub fn update_theme(&mut self, theme: &Theme) {
        self.state.set_color(&theme.surface.primary.background);
    }

    pub fn hit_test(&self, conf: &Config) -> HitObject {
        if self.menu.is_visible {
            return self
                .menu
                .hit_test(
                    self.state.mouse_position[0] / self.state.scale_factor,
                    self.state.mouse_position[1] / self.state.scale_factor,
                )
                .map(|id| {
                    id.map(HitObject::MenuAction)
                        .unwrap_or(HitObject::MenuSplitter)
                })
                .unwrap_or(HitObject::MenuOutside);
        }

        if conf.window.buttons {
            match self.button.hit_test(
                self.state.scale_factor,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                1 => return HitObject::CloseButton,
                2 => return HitObject::MinimizeButton,
                3 => return HitObject::MaximizeButton,
                _ => (),
            };
        }

        if conf.window.decorations {
            if self.overflow.in_zone(
                self.state.scale_factor,
                self.state.resolution[0],
                self.toolbar.height,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            ) {
                return HitObject::Overflow;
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
        if self.state.show_buttons > 0.5
            && self.button.in_zone(
                self.state.scale_factor,
                self.state.mouse_position[0],
                self.state.mouse_position[1],
            )
        {
            return 1;
        }

        if self.state.show_decorations > 0.5
            && self.overflow.in_zone(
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
