use crate::{
    gui::{Context, Screen, uniforms::ScreenUniform, widgets::Menu},
    manifest::Theme,
};

pub struct MenuBindings {
    pub screen: ScreenUniform,
    pub menu: Menu,
}

impl MenuBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            menu: Menu::new(ctx.is_dark),
        }
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.resolution = [screen.width as f32, screen.height as f32];
        self.screen.scale_factor = screen.scale_factor;
    }

    pub fn update_appearance(&mut self, is_dark: bool, _theme: &Theme) {
        self.menu.uniform.set_color(is_dark);
    }
}
