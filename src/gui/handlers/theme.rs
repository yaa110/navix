use winit::window::Theme as WindowTheme;

use crate::gui::{Context, render::Engine};

/// Responds to system-wide theme changes.
pub struct ThemeChangedHandler;

impl ThemeChangedHandler {
    /// Updates the adaptive theme when inherited and refreshes UI colors.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, theme: WindowTheme) {
        let os_dark = matches!(theme, WindowTheme::Dark);
        if ctx.os_dark == os_dark {
            return;
        }
        ctx.os_dark = os_dark;
        if !ctx.config.theme.is_inherit() {
            return;
        }
        let theme = ctx.config.resolve_theme(os_dark);
        if theme == ctx.theme {
            return;
        }
        ctx.theme = theme;
        #[cfg(target_os = "macos")]
        ctx.sync_native_theme();
        ctx.publish_theme_colors();
        engine.update_theme(ctx);
        ctx.window.request_redraw();
    }
}
