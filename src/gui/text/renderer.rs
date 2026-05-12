use crate::gui::{
    Screen,
    text::{Atlas, TextPipeline, TextVertex},
    widgets::{
        MENU_FONT_SIZE, MENU_GUTTER_WIDTH, MENU_ICON_SIZE, MENU_ITEM_HEIGHT, MENU_LABEL_CAP_HEIGHT,
        MENU_PADDING, MENU_SPLITTER_HEIGHT, MENU_SPLITTER_LINE_THICKNESS, MENU_TEXT_PADDING_X,
        MENU_WIDTH, Menu, MenuItem,
    },
};
use cosmic_text::{Attrs, Family, FontSystem, Metrics, Shaping};
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue, TextureFormat};

pub struct TextRenderer {
    pub pipeline: TextPipeline,
    pub atlas: Atlas,
    pub font_system: FontSystem,
    pub menu_vertex: MenuVertex,
}

pub struct MenuVertex {
    pub buffer: Buffer,
    pub count: u32,
}

impl TextRenderer {
    pub fn new(device: &Device, format: TextureFormat) -> anyhow::Result<Self> {
        let mut font_system = FontSystem::new();
        font_system
            .db_mut()
            .load_font_data(include_bytes!("../../../fonts/lucide/lucide.ttf").into());
        font_system
            .db_mut()
            .load_font_data(include_bytes!("../../../fonts/inter/Inter-Regular.ttf").into());

        let atlas = Atlas::new(device, 2048);

        Ok(Self {
            pipeline: TextPipeline::new(device, format, &atlas),
            atlas,
            font_system,
            menu_vertex: MenuVertex {
                buffer: device.create_buffer(&BufferDescriptor {
                    label: Some("text.vertext.buffer"),
                    size: 128 * 1024 * 1024, // 128 MB, too much?
                    usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                count: 0,
            },
        })
    }

    pub fn render_menu(&mut self, queue: &Queue, menu: &Menu, scale_factor: f32) {
        if !menu.is_visible {
            self.menu_vertex.count = 0;
            return;
        }

        // Pre-scale once. All downstream math is in physical pixels.
        let s = scale_factor;
        let menu_x = menu.x * s;
        let menu_y = menu.y * s;
        let icon_x = menu_x + MENU_TEXT_PADDING_X * s;
        let label_x = menu_x + (MENU_GUTTER_WIDTH + MENU_TEXT_PADDING_X) * s;

        let icon_font = Attrs::new().family(Family::Name("lucide"));
        let label_font = Attrs::new().family(Family::Name("Inter"));

        let mut vertices = Vec::new();
        let mut cursor_y = menu_y + MENU_PADDING * s;

        for item in &menu.items {
            let item_top = cursor_y;
            let item_h = item.height() * s;
            cursor_y += item_h;

            match item {
                MenuItem::Action { icon, label, .. } => {
                    // Center each by its visual height — glyphs centered on
                    // the row when (visual_top, visual_bottom) sits centered.
                    // baseline = top + (row_height + visual_height) / 2.
                    let icon_baseline = item_top + (MENU_ITEM_HEIGHT + MENU_ICON_SIZE) * 0.5 * s;
                    let label_baseline =
                        item_top + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * s;

                    vertices.extend(self.shape_run(
                        queue,
                        icon,
                        &icon_font,
                        MENU_ICON_SIZE * s,
                        (icon_x, icon_baseline),
                        menu.uniform.text_rgba,
                    ));
                    vertices.extend(self.shape_run(
                        queue,
                        label,
                        &label_font,
                        MENU_FONT_SIZE * s,
                        (label_x, label_baseline),
                        menu.uniform.text_rgba,
                    ));
                }
                MenuItem::Splitter => {
                    // Center the line vertically inside the splitter row.
                    let line_offset = (MENU_SPLITTER_HEIGHT - MENU_SPLITTER_LINE_THICKNESS) * 0.5;
                    let line_x = menu_x + MENU_PADDING * s;
                    let line_y = item_top + line_offset * s;
                    let line_w = (MENU_WIDTH - MENU_PADDING * 2.0) * s;
                    let line_h = MENU_SPLITTER_LINE_THICKNESS * s;
                    push_quad(
                        &mut vertices,
                        line_x,
                        line_y,
                        line_w,
                        line_h,
                        menu.uniform.border_rgba,
                    );
                }
            }
        }

        self.menu_vertex.count = vertices.len() as _;
        queue.write_buffer(&self.menu_vertex.buffer, 0, bytemuck::cast_slice(&vertices));
    }

    fn shape_run(
        &mut self,
        queue: &Queue,
        text: &str,
        attrs: &Attrs<'_>,
        font_size: f32,
        offset: (f32, f32),
        color: [f32; 4],
    ) -> Vec<TextVertex> {
        let mut buffer = cosmic_text::Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size, font_size * 1.2),
        );
        buffer.set_text(text, attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);
        TextVertex::new(
            &buffer,
            &mut self.atlas,
            queue,
            &mut self.font_system,
            offset,
            color,
        )
    }

    pub fn configure(&mut self, queue: &Queue, screen: &Screen) {
        queue.write_buffer(
            &self.pipeline.screen_buffer,
            0,
            bytemuck::cast_slice(&[screen.width as f32, screen.height as f32, 0.0, 0.0]), // zeros for _padding.
        );
    }
}

// uv = (-1, -1) signals "solid color, skip texture sample" to the fragment shader.
fn push_quad(out: &mut Vec<TextVertex>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
    let solid = [-1.0, -1.0];
    let tl = TextVertex {
        position: [x, y],
        uv: solid,
        color,
    };
    let bl = TextVertex {
        position: [x, y + h],
        uv: solid,
        color,
    };
    let br = TextVertex {
        position: [x + w, y + h],
        uv: solid,
        color,
    };
    let tr = TextVertex {
        position: [x + w, y],
        uv: solid,
        color,
    };
    out.extend_from_slice(&[tl, bl, br, tl, br, tr]);
}
