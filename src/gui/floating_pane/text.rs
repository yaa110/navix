use crate::color::Color;
use crate::gui::text::{Atlas, TextVertex};
use crate::gui::widgets::{
    FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_RESIZE_ICON,
    FLOATING_PANE_RESIZE_ICON_SIZE, FLOATING_PANE_TITLE_GAP, FLOATING_PANE_TOP_BAR_HEIGHT,
    FloatingPane,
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
        screen_w: f32,
        screen_h: f32,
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

        // Resize icon: Lucide font, bottom-right corner
        // Hide when pane is near the window's bottom-right corner
        let pane_right = fp.x + fp.width;
        let pane_bottom = fp.y + fp.height;
        let corner_threshold = 30.0;
        let near_bottom_right =
            pane_right > screen_w - corner_threshold && pane_bottom > screen_h - corner_threshold;

        if !near_bottom_right {
            let icon_str = FLOATING_PANE_RESIZE_ICON.to_string();
            let icon_font = Attrs::new().family(Family::Name("lucide"));
            let icon_size = FLOATING_PANE_RESIZE_ICON_SIZE * scale_factor;
            let mut icon_buf =
                TextBuffer::new(font_system, Metrics::new(icon_size, icon_size * 1.2));
            icon_buf.set_text(&icon_str, &icon_font, Shaping::Advanced, None);
            icon_buf.shape_until_scroll(font_system, false);

            let icon_alpha = if is_dark { 0.14 } else { 0.7 };
            let icon_color: [f32; 4] = {
                let mut c = Color::from(theme.surface.primary.foreground.clone());
                c.alpha = icon_alpha;
                c.into()
            };
            let icon_x = (fp.x + fp.width) * scale_factor - icon_size - 2.0 * scale_factor;
            let icon_y = (fp.y + fp.height) * scale_factor - icon_size + 11.0 * scale_factor;
            all_vertices.extend(TextVertex::new(
                &icon_buf,
                atlas,
                queue,
                font_system,
                (icon_x, icon_y),
                icon_color,
            ));
        }

        self.count = all_vertices.len() as u32;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&all_vertices));
        }
    }
}
