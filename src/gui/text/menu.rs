use crate::gui::{
    text::{Atlas, TextVertex},
    widgets::{
        MENU_FONT_SIZE, MENU_GUTTER_WIDTH, MENU_ICON_SIZE, MENU_ITEM_HEIGHT, MENU_LABEL_CAP_HEIGHT,
        MENU_PADDING, MENU_SPLITTER_HEIGHT, MENU_SPLITTER_LINE_THICKNESS, MENU_TEXT_PADDING_X,
        MENU_WIDTH, Menu, MenuCacheKey, MenuItem,
    },
};
use cosmic_text::{Attrs, Buffer as TextBuffer, Family, FontSystem, Metrics, Shaping};
use std::collections::HashMap;
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

pub struct MenuVertex {
    pub buffer: Buffer,
    pub count: u32,
    cached_scale_factor: f32,
    cache: HashMap<MenuCacheKey, Vec<CachedShape>>,
}

enum CachedShape {
    Action(Box<CachedAction>),
    Splitter,
}

struct CachedAction {
    icon: TextBuffer,
    label: TextBuffer,
}

impl MenuVertex {
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("text.vertex.buffer"),
                size: 256 * 1024,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
            cached_scale_factor: scale_factor,
            cache: HashMap::new(),
        }
    }

    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    pub fn render(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        menu: &Menu,
        scale_factor: f32,
    ) {
        if !menu.is_visible {
            self.count = 0;
            return;
        }

        self.cache
            .entry(menu.cache_key)
            .or_insert_with(|| Self::build_cache(font_system, menu, scale_factor));

        let menu_x = menu.x * scale_factor;
        let menu_y = menu.y * scale_factor;
        let icon_x = menu_x + MENU_TEXT_PADDING_X * scale_factor;
        let label_x = menu_x + (MENU_GUTTER_WIDTH + MENU_TEXT_PADDING_X) * scale_factor;

        let vertices: Vec<TextVertex> = {
            let mut verts = Vec::new();
            let mut cursor_y = menu_y + MENU_PADDING * scale_factor;

            for (item, shape) in menu.items.iter().zip(
                self.cache
                    .entry(menu.cache_key)
                    .or_insert_with(|| Self::build_cache(font_system, menu, scale_factor))
                    .iter(),
            ) {
                let item_top = cursor_y;
                cursor_y += item.height() * scale_factor;

                match (item, shape) {
                    (MenuItem::Action { .. }, CachedShape::Action(action)) => {
                        let icon_baseline =
                            item_top + (MENU_ITEM_HEIGHT + MENU_ICON_SIZE) * 0.5 * scale_factor;
                        let label_baseline = item_top
                            + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;

                        verts.extend(TextVertex::new(
                            &action.icon,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, icon_baseline),
                            menu.uniform.text_rgba,
                        ));
                        verts.extend(TextVertex::new(
                            &action.label,
                            atlas,
                            queue,
                            font_system,
                            (label_x, label_baseline),
                            menu.uniform.text_rgba,
                        ));
                    }
                    (MenuItem::Splitter, CachedShape::Splitter) => {
                        let line_offset =
                            (MENU_SPLITTER_HEIGHT - MENU_SPLITTER_LINE_THICKNESS) * 0.5;
                        let line_x = menu_x + MENU_PADDING * scale_factor;
                        let line_y = item_top + line_offset * scale_factor;
                        let line_w = (MENU_WIDTH - MENU_PADDING * 2.0) * scale_factor;
                        let line_h = MENU_SPLITTER_LINE_THICKNESS * scale_factor;
                        Self::push_quad(
                            &mut verts,
                            line_x,
                            line_y,
                            line_w,
                            line_h,
                            menu.uniform.border_rgba,
                        );
                    }
                    _ => {}
                }
            }

            verts
        };

        self.count = vertices.len() as _;
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&vertices));
    }

    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    fn build_cache(
        font_system: &mut FontSystem,
        menu: &Menu,
        scale_factor: f32,
    ) -> Vec<CachedShape> {
        let icon_font = Attrs::new().family(Family::Name("lucide"));
        let label_font = Attrs::new().family(Family::Name("Inter"));

        menu.items
            .iter()
            .map(|item| match item {
                MenuItem::Action { icon, label, .. } => {
                    CachedShape::Action(Box::new(CachedAction {
                        icon: Self::shape(
                            font_system,
                            icon,
                            &icon_font,
                            MENU_ICON_SIZE * scale_factor,
                        ),
                        label: Self::shape(
                            font_system,
                            label,
                            &label_font,
                            MENU_FONT_SIZE * scale_factor,
                        ),
                    }))
                }
                MenuItem::Splitter => CachedShape::Splitter,
            })
            .collect()
    }

    fn shape(
        font_system: &mut FontSystem,
        text: &str,
        attrs: &Attrs<'_>,
        font_size: f32,
    ) -> TextBuffer {
        let mut buf = TextBuffer::new(font_system, Metrics::new(font_size, font_size * 1.2));
        buf.set_text(text, attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        buf
    }

    fn push_quad(out: &mut Vec<TextVertex>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        // uv = (-1, -1) signals "solid color, skip texture sample" to the fragment shader.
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
}
