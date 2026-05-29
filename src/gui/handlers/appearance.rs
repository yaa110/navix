use winit::window::Theme;

use crate::{
    gui::{Context, render::Engine},
    manifest::Appearance,
};

/// Responds to system-wide theme changes.
pub struct ThemeChangedHandler;

impl ThemeChangedHandler {
    /// Updates the application theme and triggers a redraw.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, theme: Theme) {
        ctx.is_dark = match ctx.config.appearance {
            Appearance::System => matches!(theme, Theme::Dark),
            Appearance::Light => false,
            Appearance::Dark => true,
        };
        engine.update_appearance(ctx);
        ctx.window.request_redraw();
    }
}
