use winit::window::Theme;

use crate::gui::{Context, render::Engine};

/// Responds to system-wide theme changes.
pub struct ThemeChangedHandler;

impl ThemeChangedHandler {
    /// Updates the application theme and triggers a redraw.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, theme: Theme) {
        ctx.is_dark = Context::determine_is_dark(
            ctx.window.as_ref().as_ref(),
            ctx.config.appearance,
            Some(theme),
        );
        #[cfg(target_os = "macos")]
        ctx.sync_macos_appearance();
        ctx.publish_theme_colors();
        engine.update_appearance(ctx);
        ctx.window.request_redraw();
    }
}
