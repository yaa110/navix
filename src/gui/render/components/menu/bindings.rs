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
            menu: Menu::new(ctx.active_theme()),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates theme-derived properties (colors).
    pub fn update_theme(&mut self, theme: &Theme) {
        self.menu.set_theme(theme);
    }
}
