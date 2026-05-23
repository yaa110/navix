use crate::gui::{Context, Screen, uniforms::ScreenUniform, widgets::FloatingPane};
use crate::manifest::Theme;

pub struct FloatingPaneBindings {
    pub screen: ScreenUniform,
    pub floating_pane: FloatingPane,
    pub theme: Option<Theme>,
}

impl FloatingPaneBindings {
    pub fn new(ctx: &Context) -> Self {
        let theme = ctx.config.theme(ctx.is_dark);
        let mut fp = FloatingPane::new(ctx.is_dark);
        fp.update_appearance(ctx.is_dark, theme);
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            floating_pane: fp,
            theme: Some(theme.clone()),
        }
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.resolution = [screen.width as f32, screen.height as f32];
        self.screen.scale_factor = screen.scale_factor;
    }

    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.floating_pane.update_appearance(is_dark, theme);
        self.theme = Some(theme.clone());
    }
}
