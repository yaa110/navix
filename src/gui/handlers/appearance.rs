use crate::{
    gui::{Context, Renderer},
    manifest::Appearance,
};
use winit::window::Theme;

pub struct ThemeChangedHandler;

impl ThemeChangedHandler {
    pub fn handle(ctx: &mut Context, renderer: &mut Renderer, theme: Theme) {
        ctx.is_dark = match ctx.config.appearance {
            Appearance::System => matches!(theme, Theme::Dark),
            Appearance::Light => false,
            Appearance::Dark => true,
        };
        renderer.update_appearance(ctx.is_dark);
        ctx.window.request_redraw();
    }
}
