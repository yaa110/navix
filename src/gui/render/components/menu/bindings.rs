use crate::{
    gui::{Context, Screen, uniforms::ScreenUniform, widgets::Menu},
    manifest::Theme,
};

/// High-level CPU-side state for the menu renderer.
pub struct MenuBindings {
    pub screen: ScreenUniform,
    pub menu: Menu,
}

impl MenuBindings {
    /// Creates new menu bindings based on the application context.
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            menu: Menu::new_with_theme(ctx.is_dark, ctx.config.theme(ctx.is_dark)),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates appearance-specific properties (colors).
    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.menu.uniform.set_color(is_dark, theme);
    }
}
