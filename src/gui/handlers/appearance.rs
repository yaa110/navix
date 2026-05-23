use crate::{
    gui::{Context, Engine},
    manifest::Appearance,
};
use winit::window::Theme;

pub struct ThemeChangedHandler;

impl ThemeChangedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, theme: Theme) {
        ctx.is_dark = match ctx.config.appearance {
            Appearance::System => matches!(theme, Theme::Dark),
            Appearance::Light => false,
            Appearance::Dark => true,
        };
        engine.update_appearance(
            ctx.is_dark,
            ctx.config.theme(ctx.is_dark),
            &ctx.config.pane.focused_color,
        );
        ctx.window.request_redraw();
    }
}
