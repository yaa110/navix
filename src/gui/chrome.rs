use crate::{
    gui::{
        Context, Screen,
        decorations::{ButtonUniform, OverflowUniform, StateUniform, ToolbarUniform},
    },
    manifest::{Config, Theme},
};

pub struct Chrome {
    pub state: StateUniform,
    pub button: ButtonUniform,
    pub toolbar: ToolbarUniform,
    pub overflow: OverflowUniform,
}

pub enum HitObject {
    None,
    CloseButton,
    MinimizeButton,
    MaximizeButton,
    Toolbar,
    Overflow,
}

impl Chrome {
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
        }
    }

    pub fn update_visibility(&mut self, buttons: bool, decorations: bool) {
        self.state.set_visiblity(buttons, decorations);
    }

    pub fn update_appearance(&mut self, is_dark: bool) {
        self.button.set_color(is_dark);
        self.toolbar.set_color(is_dark);
        self.overflow.set_color(is_dark);
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.state.update_screen(screen);
    }

    pub fn update_mouse_position(&mut self, x: f32, y: f32) {
        self.state.mouse_position = [x, y];
    }

    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.state.left_is_pressed = if is_pressed { 1.0 } else { 0.0 };
    }

    pub fn update_theme(&mut self, theme: &Theme) {
        self.state.set_color(&theme.surface.primary.background);
    }

    pub fn hit_test(&self, conf: &Config) -> HitObject {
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
            if self.overflow.hit_test(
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
}
