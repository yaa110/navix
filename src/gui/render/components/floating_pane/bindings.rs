use crate::{
    gui::{Context, Screen, uniforms::ScreenUniform, widgets::FloatingPane},
    manifest::Theme,
};

/// High-level CPU-side state for the floating pane renderer.
pub struct FloatingPaneBindings {
    pub screen: ScreenUniform,
    pub floating_pane: FloatingPane,
}

impl FloatingPaneBindings {
    /// Creates new floating pane bindings based on the application context.
    pub fn new(ctx: &Context) -> Self {
        let theme = ctx.active_theme();
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            floating_pane: FloatingPane::new(theme),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates theme-derived properties (colors).
    pub fn update_theme(&mut self, theme: &Theme) {
        self.floating_pane.update_theme(theme);
    }
}
