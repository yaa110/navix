use crate::{
    gui::{
        Context, Screen,
        tab::TabVertex,
        uniforms::{ScreenUniform, TabUniform},
    },
    manifest::Theme,
};

pub struct TabBindings {
    pub screen: ScreenUniform,
    pub tab: TabUniform,
    pub vertices: Vec<TabVertex>,
}

impl TabBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            tab: TabUniform::new(ctx.is_dark, &ctx.config.theme(ctx.is_dark)),
            vertices: Vec::new(),
        }
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.resolution = [screen.width as f32, screen.height as f32];
        self.screen.scale_factor = screen.scale_factor;
    }

    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.tab.set_color(is_dark, theme);
    }
}
