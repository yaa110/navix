use crate::{
    gui::widgets::PANE_INNER_PADDING,
    manifest::{Config, Theme, Tint},
};
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct PaneUniform {
    border_rgba: [f32; 4],
    focused_rgba: [f32; 4],
    _padding: [f32; 3],
    inner_padding: f32,
    // TODO add required fields
}

impl PaneUniform {
    pub fn new(conf: &Config, is_dark: bool) -> Self {
        let theme = conf.theme(is_dark);
        Self {
            border_rgba: Self::border_color(theme),
            focused_rgba: conf.pane.focused_color.to_color(theme).into(),
            _padding: [0.0; 3],
            inner_padding: PANE_INNER_PADDING,
            // TODO add required fields
        }
    }

    pub fn set_color(&mut self, theme: &Theme, focused_color: &Tint) {
        self.border_rgba = Self::border_color(theme);
        self.focused_rgba = focused_color.to_color(theme).into();
    }

    fn border_color(theme: &Theme) -> [f32; 4] {
        (&theme.surface.primary.foreground).into()
    }
}
