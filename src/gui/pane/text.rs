use crate::gui::{
    FONT_ICON, FONT_UI, Screen,
    text::{Atlas, TextVertex},
    uniforms::PaneUniform,
    widgets::{
        BROADCAST_ICON, BROADCAST_ICON_PADDING, BROADCAST_ICON_SIZE, FLOATING_PANE_CLOSE_MARGIN,
        FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_TITLE_GAP, FLOATING_PANE_TOP_BAR_HEIGHT,
        FloatingPane, PANE_BORDER_RADIUS, PANE_BORDER_THICKNESS, PANE_OUTER_GAP, PANE_STACK_OFFSET,
        PANE_TITLE_FONT_SIZE, PANE_TITLE_GAP_PADDING, PaneState,
    },
};
use cosmic_text::{Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use lru::LruCache;
use std::num::NonZeroUsize;
use wgpu::{Buffer, BufferUsages, Device, Queue, wgt::BufferDescriptor};

const PANE_TITLE: &str = env!("CARGO_PKG_NAME");
const FLOATING_TITLE_FONT_SIZE: f32 = 12.0;

pub struct PaneText {
    pub buffer: Buffer,
    pub count: u32,
    pub fp_buffer: Buffer,
    pub fp_count: u32,
    pub title_width: f32,
    cached_scale_factor: f32,
    pub cache: LruCache<String, CachedTitle>,
}

pub struct CachedTitle {
    pub buffer: TextBuffer,
    pub width: f32,
}

impl PaneText {
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("pane.text.buffer"),
                size: 64 * 1024,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            fp_buffer: device.create_buffer(&BufferDescriptor {
                label: Some("floating_pane.text.buffer"),
                size: 4096,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
            fp_count: 0,
            title_width: 0.0,
            cached_scale_factor: scale_factor,
            cache: LruCache::new(NonZeroUsize::new(16).unwrap()),
        }
    }

    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    pub fn measure_width(&mut self, font_system: &mut FontSystem, scale_factor: f32) -> f32 {
        self.invalidate_cache(scale_factor);
        let font_size = PANE_TITLE_FONT_SIZE * scale_factor;

        let cached = self
            .cache
            .get_or_insert_ref(PANE_TITLE, || CachedTitle::new(font_system, font_size));

        self.title_width = cached.width;

        self.title_width
    }

    pub fn render(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        pane_state: &PaneState,
        uniform: &PaneUniform,
        screen: &Screen,
        show_toolbar: bool,
        custom_buttons: bool,
    ) {
        use crate::manifest::PaneBorderStyle;
        let border = match uniform.border_style {
            x if x < 0.5 => PaneBorderStyle::Frame,
            x if x < 1.5 => PaneBorderStyle::Outline,
            x if x < 2.5 => PaneBorderStyle::Compact,
            _ => PaneBorderStyle::Borderless,
        };
        let logical_height = screen.logical_height();

        if matches!(border, PaneBorderStyle::Borderless) {
            if !pane_state.broadcast {
                self.count = 0;
                return;
            }
        } else if pane_state.zoomed.is_some() || pane_state.total_panes() < 2 {
            self.count = 0;
            return;
        }

        let font_size = PANE_TITLE_FONT_SIZE * screen.scale_factor;

        let top = PaneState::top(show_toolbar, custom_buttons);
        let gap = PANE_OUTER_GAP;

        let estimated_vertices = pane_state
            .stacks
            .values()
            .map(|s| s.panes.len())
            .sum::<usize>()
            * 6;
        let mut vertices = Vec::with_capacity(estimated_vertices);
        let stack_offset = PANE_STACK_OFFSET;

        for (node_id, stack) in &pane_state.stacks {
            let rect = stack.bounds;
            let is_focused = pane_state.focused == *node_id;
            let num_panes = stack.panes.len();
            let active_idx = stack.active;

            let is_left_edge = (rect.x).abs() < f32::EPSILON;
            let is_top_edge = (rect.y - top).abs() < f32::EPSILON;

            let icon_base_y = match border {
                PaneBorderStyle::Frame | PaneBorderStyle::Outline => {
                    let top_inset = if is_top_edge { gap } else { gap * 0.5 };
                    rect.y + top_inset
                }
                PaneBorderStyle::Compact | PaneBorderStyle::Borderless => {
                    let top_inset = if is_top_edge {
                        0.0
                    } else {
                        PANE_BORDER_THICKNESS
                    };
                    rect.y + top_inset
                }
            };

            let is_frame_or_outline =
                matches!(border, PaneBorderStyle::Frame | PaneBorderStyle::Outline);

            // Render broadcast icon — once per stack.
            if pane_state.broadcast {
                let icon_str = BROADCAST_ICON.to_string();
                let icon_size = BROADCAST_ICON_SIZE * screen.scale_factor;
                let icon_buf = self.cache.get_or_insert_ref(&icon_str, || {
                    let mut buf =
                        TextBuffer::new(font_system, Metrics::new(icon_size, icon_size * 1.2));
                    buf.set_text(&icon_str, &FONT_ICON, Shaping::Advanced, None);
                    buf.shape_until_scroll(font_system, false);
                    CachedTitle {
                        buffer: buf,
                        width: 0.0,
                    }
                });

                let icon_w_physical = BROADCAST_ICON_SIZE * screen.scale_factor;
                let icon_pad = BROADCAST_ICON_PADDING * screen.scale_factor;
                let x_radius_offset = if is_frame_or_outline {
                    2.0 * PANE_BORDER_RADIUS * screen.scale_factor
                } else {
                    0.0
                };
                let icon_x = (rect.x + rect.w) * screen.scale_factor
                    - icon_w_physical
                    - icon_pad
                    - x_radius_offset;
                let icon_y = if is_frame_or_outline {
                    icon_base_y * screen.scale_factor
                        + PANE_BORDER_THICKNESS * screen.scale_factor * 0.5
                        + (icon_size * 1.2 * 0.5)
                } else {
                    icon_base_y * screen.scale_factor
                        + PANE_BORDER_THICKNESS * screen.scale_factor
                        + BROADCAST_ICON_PADDING * screen.scale_factor
                        + 2.0 * screen.scale_factor
                        + (icon_size * 1.2 * 0.5)
                };

                vertices.extend(TextVertex::new(
                    &icon_buf.buffer,
                    atlas,
                    queue,
                    font_system,
                    (icon_x, icon_y),
                    uniform.broadcast_rgba,
                ));
            }

            let (box_x, box_y, box_h) = match border {
                PaneBorderStyle::Frame | PaneBorderStyle::Outline => {
                    let left = if is_left_edge { gap } else { gap * 0.5 };
                    let top_inset = if is_top_edge { gap } else { gap * 0.5 };
                    let bottom = if (rect.y + rect.h - logical_height).abs() < 1.0 {
                        gap
                    } else {
                        gap * 0.5
                    };
                    (
                        rect.x + left,
                        rect.y + top_inset,
                        rect.h - top_inset - bottom,
                    )
                }
                PaneBorderStyle::Compact => {
                    let top_inset = if is_top_edge {
                        0.0
                    } else {
                        PANE_BORDER_THICKNESS
                    };
                    (rect.x, rect.y + top_inset, rect.h - top_inset)
                }
                PaneBorderStyle::Borderless => continue,
            };

            let color = if is_focused {
                uniform.focused_rgba
            } else {
                uniform.border_rgba
            };

            {
                let cached = self
                    .cache
                    .get_or_insert_ref(PANE_TITLE, || CachedTitle::new(font_system, font_size));

                for i in 0..num_panes {
                    if i == 0 && !matches!(border, PaneBorderStyle::Frame) {
                        continue;
                    }
                    let y_offset = if i <= active_idx {
                        i as f32 * stack_offset
                    } else {
                        box_h - (num_panes - i) as f32 * stack_offset
                    };

                    let current_y = box_y + y_offset;

                    let title_x = (PANE_BORDER_THICKNESS + PANE_TITLE_GAP_PADDING + 8.0)
                        * screen.scale_factor;
                    let title_y = current_y * screen.scale_factor - (font_size * 0.5)
                        + (PANE_BORDER_THICKNESS * screen.scale_factor * 0.5)
                        + (font_size * 1.2 * 0.5)
                        + 2.0 * screen.scale_factor;
                    let x = box_x * screen.scale_factor + title_x;
                    let y = title_y;

                    vertices.extend(TextVertex::new(
                        &cached.buffer,
                        atlas,
                        queue,
                        font_system,
                        (x, y),
                        color,
                    ));
                }
            }
        }

        self.count = vertices.len() as u32;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&vertices));
        }
    }

    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    pub fn render_floating(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        fp: &FloatingPane,
        scale_factor: f32,
    ) {
        if !fp.is_visible {
            self.fp_count = 0;
            return;
        }

        let mut all_vertices = Vec::new();

        let title_size = FLOATING_TITLE_FONT_SIZE * scale_factor;
        let title_buf = self
            .cache
            .get_or_insert_ref(PANE_TITLE, || CachedTitle::new(font_system, title_size));

        let close_right = FLOATING_PANE_CLOSE_MARGIN + FLOATING_PANE_CLOSE_RADIUS * 2.0;
        let title_x = (fp.x + close_right + FLOATING_PANE_TITLE_GAP) * scale_factor;
        let title_y = (fp.y + FLOATING_PANE_TOP_BAR_HEIGHT * 0.5) * scale_factor + title_size * 0.3;
        all_vertices.extend(TextVertex::new(
            &title_buf.buffer,
            atlas,
            queue,
            font_system,
            (title_x, title_y),
            fp.title_color,
        ));

        self.fp_count = all_vertices.len() as u32;
        if self.fp_count > 0 {
            queue.write_buffer(&self.fp_buffer, 0, bytemuck::cast_slice(&all_vertices));
        }
    }

    pub fn should_render_floating(&self) -> bool {
        self.fp_count > 0
    }
}

impl CachedTitle {
    fn new(font_system: &mut FontSystem, font_size: f32) -> Self {
        let mut buf = TextBuffer::new(font_system, Metrics::new(font_size, font_size * 1.2));
        buf.set_text(PANE_TITLE, &FONT_UI, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        let width = buf
            .layout_runs()
            .flat_map(|run| run.glyphs)
            .map(|glyph| glyph.x + glyph.w)
            .fold(0.0f32, f32::max);
        CachedTitle { buffer: buf, width }
    }
}
