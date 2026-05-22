use crate::{
    gui::{Context, uniforms::PaneUniform},
    manifest::{Theme, Tint},
};

pub struct PaneBindings {
    pub uniform: PaneUniform,
}

impl PaneBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            uniform: PaneUniform::new(&ctx.config, ctx.is_dark),
        }
    }

    pub fn update_appearance(&mut self, theme: &Theme, focused_color: &Tint) {
        self.uniform.set_color(theme, focused_color);
    }
}
