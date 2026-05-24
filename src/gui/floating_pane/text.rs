use crate::color::Color;
use crate::gui::text::{Atlas, TextVertex};
use crate::gui::widgets::{
    FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_TITLE_GAP,
    FLOATING_PANE_TOP_BAR_HEIGHT, FloatingPane,
};
use crate::manifest::Theme;
use cosmic_text::{Attrs, Buffer as TextBuffer, Family, FontSystem, Metrics, Shaping};
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

const PANE_TITLE: &str = env!("CARGO_PKG_NAME");
const FLOATING_TITLE_FONT_SIZE: f32 = 12.0;

pub struct FloatingPaneText {
    pub buffer: Buffer,
    pub count: u32,
}

impl FloatingPaneText {
    pub fn new(device: &Device) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("floating_pane.text.buffer"),
                size: 4096,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
        }
    }

    pub fn render(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        fp: &FloatingPane,
        theme: &Theme,
        scale_factor: f32,
        is_dark: bool,
    ) {
        if !fp.is_visible {
            self.count = 0;
            return;
        }

        let mut all_vertices = Vec::new();

        // Title: Inter font, same style as pane title for frame panes
        let title_font = Attrs::new().family(Family::Name("Inter"));
        let title_size = FLOATING_TITLE_FONT_SIZE * scale_factor;
        let mut title_buf =
            TextBuffer::new(font_system, Metrics::new(title_size, title_size * 1.2));
        title_buf.set_text(PANE_TITLE, &title_font, Shaping::Advanced, None);
        title_buf.shape_until_scroll(font_system, false);

        let close_right = FLOATING_PANE_CLOSE_MARGIN + FLOATING_PANE_CLOSE_RADIUS * 2.0;
        let title_alpha = if is_dark { 0.35 } else { 0.8 };
        let title_color: [f32; 4] = {
            let mut c = Color::from(theme.surface.primary.foreground.clone());
            c.alpha = title_alpha;
            c.into()
        };
        let title_x = (fp.x + close_right + FLOATING_PANE_TITLE_GAP) * scale_factor;
        let title_y = (fp.y + FLOATING_PANE_TOP_BAR_HEIGHT * 0.5) * scale_factor + title_size * 0.3;
        all_vertices.extend(TextVertex::new(
            &title_buf,
            atlas,
            queue,
            font_system,
            (title_x, title_y),
            title_color,
        ));

        self.count = all_vertices.len() as u32;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&all_vertices));
        }
    }
}
