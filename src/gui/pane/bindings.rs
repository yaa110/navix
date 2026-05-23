use crate::{
    gui::{
        Context, Screen,
        pane::PaneVertex,
        uniforms::{PaneUniform, ScreenUniform},
    },
    manifest::{PaneBorderStyle, Theme, Tint},
};

pub struct PaneBindings {
    pub screen: ScreenUniform,
    pub pane: PaneUniform,
    pub vertices: Vec<PaneVertex>,
    pub border: PaneBorderStyle,
}

impl PaneBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            pane: PaneUniform::new(&ctx.config, ctx.is_dark),
            vertices: Vec::new(),
            border: ctx.config.pane.border,
        }
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.resolution = [screen.width as f32, screen.height as f32];
        self.screen.scale_factor = screen.scale_factor;
    }

    pub fn update_appearance(&mut self, theme: &Theme, focused_color: &Tint, is_dark: bool) {
        self.pane.set_color(theme, focused_color, is_dark);
    }

    pub fn set_border_style(&mut self, style: PaneBorderStyle) {
        self.border = style;
        self.pane.set_border_style(style);
    }
}
