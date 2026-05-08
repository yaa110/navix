use crate::{
    gui::{
        Context,
        decorations::{ButtonUniform, StateUniform},
    },
    manifest::Theme,
};

pub struct Chrome {
    pub state: StateUniform,
    pub button: ButtonUniform,
}

pub enum ClickEvent {
    None,
    Close,
    Minimize,
    Maximize,
}

impl Chrome {
    pub fn new(ctx: &Context) -> Self {
        Self {
            state: StateUniform::new(
                &ctx.config.theme.surface.primary.background,
                ctx.screen.scale_factor,
            ),
            button: ButtonUniform::new(ctx.is_dark),
        }
    }

    pub fn update_appearance(&mut self, is_dark: bool) {
        self.button.set_color(is_dark);
    }

    pub fn update_scale_factor(&mut self, scale_factor: f32) {
        self.state.scale_factor = scale_factor;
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

    pub fn hit_test(&self) -> ClickEvent {
        match self.button.hit_test(
            self.state.scale_factor,
            self.state.mouse_position[0],
            self.state.mouse_position[1],
        ) {
            1 => ClickEvent::Close,
            2 => ClickEvent::Minimize,
            3 => ClickEvent::Maximize,
            _ => ClickEvent::None,
        }
    }
}
