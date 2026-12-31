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
            tab: TabUniform::new(ctx.active_theme()),
            vertices: Vec::new(),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates theme-derived properties (colors).
    pub fn update_theme(&mut self, theme: &Theme) {
        self.tab.set_color(theme);
    }
}
