use cosmic_text::{Attrs, Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use rustc_hash::FxHashMap;
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

use crate::gui::{
    FONT_ICON, FONT_UI,
    text::{Atlas, TextVertex},
    widgets::{
        MENU_FONT_SIZE, MENU_GUTTER_WIDTH, MENU_HEADER_HEIGHT, MENU_ICON_SIZE, MENU_ITEM_HEIGHT,
        MENU_LABEL_CAP_HEIGHT, MENU_PADDING, MENU_SPLITTER_HEIGHT, MENU_SPLITTER_LINE_THICKNESS,
        MENU_TEXT_PADDING_X, Menu, MenuCacheKey, MenuItem,
    },
};

/// Manages text rendering for menus, including glyph caching.
pub struct MenuText {
    pub buffer: Buffer,
    pub count: u32,
    cached_scale_factor: f32,
    cache: FxHashMap<(MenuCacheKey, u64), Vec<CachedShape>>,
}

enum CachedShape {
    Action(Box<CachedAction>),
    Header(TextBuffer),
    Shortcut(Box<CachedShortcut>),
    Splitter,
}

struct CachedAction {
    icon: TextBuffer,
    label: TextBuffer,
}

struct CachedShortcut {
    label: TextBuffer,
    keys: TextBuffer,
    keys_width: f32,
}

impl MenuText {
    /// Creates a new menu text renderer.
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
            cache: FxHashMap::with_capacity_and_hasher(8, Default::default()),
        }
    }

    /// Invalidates the text cache if the scale factor has changed.
    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    /// Rasterizes and uploads menu text to the GPU.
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
        let cache_key = (menu.cache_key, menu.generation);
        if self.cache.len() > 8 && !self.cache.contains_key(&cache_key) {
            self.cache.clear();
        }
        let shape = self
            .cache
            .entry(cache_key)
            .or_insert_with(|| Self::build_cache(font_system, menu, scale_factor));

        let menu_x = menu.x * scale_factor;
        let menu_y = menu.y * scale_factor;
        let icon_x = menu_x + MENU_TEXT_PADDING_X * scale_factor;
        let label_x = menu_x + (MENU_GUTTER_WIDTH + MENU_TEXT_PADDING_X) * scale_factor;
        let menu_top = menu_y;
        let menu_bottom = menu_y + menu.visible_height * scale_factor;

        let mut vertices: Vec<TextVertex> = {
            let mut vertices = Vec::new();
            let mut cursor_y = menu_y + MENU_PADDING * scale_factor - menu.scroll * scale_factor;

            for (item, shape) in menu.items.iter().zip(shape.iter()) {
                let item_top = cursor_y;
                let item_h = item.height() * scale_factor;
                cursor_y += item_h;
                // Only draw fully visible rows so text cannot spill outside
                // the menu rectangle while scrolling.
                if item_top < menu_top || item_top + item_h > menu_bottom {
                    continue;
                }

                match (item, shape) {
                    (MenuItem::Action { .. }, CachedShape::Action(action)) => {
                        let icon_baseline =
                            item_top + (MENU_ITEM_HEIGHT + MENU_ICON_SIZE) * 0.5 * scale_factor;
                        let label_baseline = item_top
                            + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;

                        vertices.extend(TextVertex::new(
                            &action.icon,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, icon_baseline),
                            menu.uniform.text_rgba,
                        ));
                        vertices.extend(TextVertex::new(
                            &action.label,
                            atlas,
                            queue,
                            font_system,
                            (label_x, label_baseline),
                            menu.uniform.text_rgba,
                        ));
                    },
                    (MenuItem::Shortcut { .. }, CachedShape::Shortcut(shortcut)) => {
                        let label_baseline = item_top
                            + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;
                        let keys_x = menu_x + (menu.width - MENU_PADDING) * scale_factor
                            - shortcut.keys_width;
                        vertices.extend(TextVertex::new(
                            &shortcut.label,
                            atlas,
                            queue,
                            font_system,
                            (label_x, label_baseline),
                            menu.uniform.text_rgba,
                        ));
                        vertices.extend(TextVertex::new(
                            &shortcut.keys,
                            atlas,
                            queue,
                            font_system,
                            (keys_x, label_baseline),
                            menu.uniform.text_rgba,
                        ));
                    },
                    (MenuItem::Header { .. }, CachedShape::Header(header)) => {
                        let baseline = item_top
                            + (MENU_HEADER_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;
                        vertices.extend(TextVertex::new(
                            header,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, baseline),
                            menu.uniform.text_rgba,
                        ));
                    },
                    (MenuItem::Splitter, CachedShape::Splitter) => {
                        let line_offset =
                            (MENU_SPLITTER_HEIGHT - MENU_SPLITTER_LINE_THICKNESS) * 0.5;
                        let line_x = menu_x + MENU_PADDING * scale_factor;
                        let line_y = item_top + line_offset * scale_factor;
                        let line_w = (menu.width - MENU_PADDING * 2.0) * scale_factor;
                        let line_h = MENU_SPLITTER_LINE_THICKNESS * scale_factor;
                        Self::push_quad(
                            &mut vertices,
                            line_x,
                            line_y,
                            line_w,
                            line_h,
                            menu.uniform.border_rgba,
                        );
                    },
                    _ => {},
                }
            }

            vertices
        };

        let max_verts = self.buffer.size() as usize / std::mem::size_of::<TextVertex>();
        if vertices.len() > max_verts {
            vertices.truncate(max_verts);
        }
        self.count = vertices.len() as _;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&vertices));
        }
    }

    /// Returns true if there is text to render.
    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    fn build_cache(
        font_system: &mut FontSystem,
        menu: &Menu,
        scale_factor: f32,
    ) -> Vec<CachedShape> {
        menu.items
            .iter()
            .map(|item| match item {
                MenuItem::Action { icon, label, .. } => {
                    CachedShape::Action(Box::new(CachedAction {
                        icon: Self::shape(
                            font_system,
                            icon,
                            &FONT_ICON,
                            MENU_ICON_SIZE * scale_factor,
                        ),
                        label: Self::shape(
                            font_system,
                            label,
                            &FONT_UI,
                            MENU_FONT_SIZE * scale_factor,
                        ),
                    }))
                },
                MenuItem::Shortcut { label, keys } => {
                    let label_buf =
                        Self::shape(font_system, label, &FONT_UI, MENU_FONT_SIZE * scale_factor);
                    let keys_buf =
                        Self::shape(font_system, keys, &FONT_UI, MENU_FONT_SIZE * scale_factor);
                    let keys_width = keys_buf
                        .layout_runs()
                        .next()
                        .map(|run| run.line_w)
                        .unwrap_or(0.0);
                    CachedShape::Shortcut(Box::new(CachedShortcut {
                        label: label_buf,
                        keys: keys_buf,
                        keys_width,
                    }))
                },
                MenuItem::Header { text } => CachedShape::Header(Self::shape(
                    font_system,
                    text,
                    &FONT_UI,
                    (MENU_FONT_SIZE - 1.0).max(8.0) * scale_factor,
                )),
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
