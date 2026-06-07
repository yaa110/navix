use crate::gui::{Context, Screen, uniforms::ScreenUniform};

/// High-level CPU-side state for the term renderer.
pub struct TermBindings {
    pub screen: ScreenUniform,
}

impl TermBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }
}
