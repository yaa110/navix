use crate::{
    gui::{
        Context, Screen,
        render::components::tab::TabVertex,
        uniforms::{ScreenUniform, TabUniform},
    },
    manifest::Theme,
};

/// High-level CPU-side state for the tab renderer.
pub struct TabBindings {
    pub screen: ScreenUniform,
    pub tab: TabUniform,
    pub vertices: Vec<TabVertex>,
}

impl TabBindings {
    /// Creates new tab bindings based on the application context.
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            tab: TabUniform::new(ctx.is_dark, ctx.config.theme(ctx.is_dark)),
            vertices: Vec::new(),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates appearance-specific properties (colors).
    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.tab.set_color(is_dark, theme);
    }
}
