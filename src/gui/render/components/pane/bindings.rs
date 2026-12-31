use crate::{
    gui::{
        Context, Screen,
        render::components::pane::PaneVertex,
        uniforms::{PaneUniform, ScreenUniform},
    },
    manifest::{PaneBorderStyle, Theme, Tint},
};

/// High-level CPU-side state for the pane renderer.
pub struct PaneBindings {
    pub screen: ScreenUniform,
    pub pane: PaneUniform,
    pub vertices: Vec<PaneVertex>,
    pub border: PaneBorderStyle,
}

impl PaneBindings {
    /// Creates new pane bindings based on the application context.
    pub fn new(ctx: &Context) -> Self {
        Self {
            screen: ScreenUniform::new(ctx.screen.scale_factor),
            pane: PaneUniform::new(&ctx.config, ctx.active_theme()),
            vertices: Vec::new(),
            border: ctx.config.pane.border,
        }
    }

    /// Updates screen dimensions.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.screen.update(screen);
    }

    /// Updates theme-derived properties (colors).
    pub fn update_theme(&mut self, theme: &Theme, focused_color: &Tint) {
        self.pane.set_color(theme, focused_color);
    }

    /// Updates the pane border style.
    pub fn set_border_style(&mut self, style: PaneBorderStyle) {
        self.border = style;
        self.pane.set_border_style(style);
    }
}
