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
        let theme = ctx.config.theme(ctx.is_dark);
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            floating_pane: FloatingPane::new(ctx.is_dark, theme),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates appearance-specific properties (colors).
    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.floating_pane.update_appearance(is_dark, theme);
    }
}
