use crate::gui::{Context, render::Engine};

/// High-level operations for managing UI menus.
pub trait MenuOperator {
    fn menu_update(&mut self);
    fn menu_render(&mut self, ctx: &Context);
}

impl MenuOperator for Engine {
    fn menu_update(&mut self) {
        self.renderer.menu.update_menu(&self.queue);
    }

    fn menu_render(&mut self, ctx: &Context) {
        self.renderer.render_menu(ctx, &self.queue);
    }
}
