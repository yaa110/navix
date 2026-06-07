use crate::gui::{Context, Screen, uniforms::ScreenUniform};

/// High-level CPU-side state for the term renderer.
pub struct TermBindings {
    pub screen: ScreenUniform,
    pub bg_count: u32,
    pub glyph_count: u32,
}

impl TermBindings {
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            bg_count: 0,
            glyph_count: 0,
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }
}
