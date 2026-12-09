use std::num::NonZeroUsize;

use cosmic_text::{Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use lru::LruCache;
use rustc_hash::FxHashMap;
use wgpu::{Buffer, BufferUsages, Device, Queue, wgt::BufferDescriptor};
use zepix_bsp_tree::NodeId;

use crate::gui::{
    Context, FONT_UI,
    text::{Atlas, TextVertex},
    uniforms::PaneUniform,
    widgets::{
        FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_TITLE_GAP,
        FLOATING_PANE_TOP_BAR_HEIGHT, FloatingPane, PANE_BORDER_THICKNESS, PANE_OUTER_GAP,
        PANE_STACK_OFFSET, PANE_TITLE_FONT_SIZE, PANE_TITLE_GAP_PADDING, PaneState,
    },
};

const PANE_TITLE: &str = env!("CARGO_PKG_NAME");
const FLOATING_TITLE_FONT_SIZE: f32 = 12.0;

/// Manages text rendering for panes, including layout and title caching.
pub struct PaneText {
    pub buffer: Buffer,
    pub count: u32,
    pub fp_buffer: Buffer,
    pub fp_count: u32,
    pub title_width: f32,
    cached_scale_factor: f32,
    pub cache: LruCache<String, CachedTitle>,
}

/// A cached text layout and its measured width.
pub struct CachedTitle {
    pub buffer: TextBuffer,
    pub width: f32,
}

impl PaneText {
    /// Creates a new pane text renderer.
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
            cache: LruCache::new(NonZeroUsize::new(64).unwrap()),
        }
    }

    /// Invalidates the title cache if the scale factor has changed.
    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    /// Measures the width of the default pane title text.
    pub fn measure_width(&mut self, font_system: &mut FontSystem, scale_factor: f32) -> f32 {
        self.invalidate_cache(scale_factor);
        let font_size = PANE_TITLE_FONT_SIZE * scale_factor;

        let cached = self
            .cache
            .get_or_insert_ref(PANE_TITLE, || CachedTitle::new(font_system, font_size, PANE_TITLE));

        self.title_width = cached.width;

        self.title_width
    }

    /// Measures the rendered pixel width of every pane's title in `pane_state`
    /// so `PaneRenderer` cuts each pane's top border gap to the exact width of
    /// its own title.
    pub fn measure_widths(
        &mut self,
        font_system: &mut FontSystem,
        scale_factor: f32,
        pane_state: &PaneState,
    ) -> FxHashMap<(NodeId, usize), f32> {
        self.invalidate_cache(scale_factor);
        let font_size = PANE_TITLE_FONT_SIZE * scale_factor;
        let fallback = pane_state.shell_name();
        let mut widths = FxHashMap::default();
        for (&node_id, stack) in &pane_state.stacks {
            for (i, pane) in stack.panes.iter().enumerate() {
                let title = pane_display_title(pane, fallback);
                let cached = self
                    .cache
                    .get_or_insert_ref(&title, || CachedTitle::new(font_system, font_size, &title));
                widths.insert((node_id, i), cached.width);
            }
        }
        widths
    }

    /// Rasterizes and uploads pane titles to the GPU.
    pub fn render(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        pane_state: &PaneState,
        uniform: &PaneUniform,
    ) {
        use crate::manifest::PaneBorderStyle;
        let border = match uniform.border_style {
            x if x < 0.5 => PaneBorderStyle::Frame,
            x if x < 1.5 => PaneBorderStyle::Outline,
            x if x < 2.5 => PaneBorderStyle::Compact,
            _ => PaneBorderStyle::Borderless,
        };
        let logical_height = ctx.screen.logical_height();

        if matches!(border, PaneBorderStyle::Borderless)
            || pane_state.zoomed.is_some()
            || pane_state.total_panes() < 2
        {
            self.count = 0;
            return;
        }

        let font_size = PANE_TITLE_FONT_SIZE * ctx.screen.scale_factor;
        let decorations = ctx.config.window.decorations_state();

        let top = PaneState::top(decorations.toolbar, decorations.custom_buttons);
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
                },
                PaneBorderStyle::Compact => {
                    let top_inset = if is_top_edge {
                        0.0
                    } else {
                        PANE_BORDER_THICKNESS
                    };
                    (rect.x, rect.y + top_inset, rect.h - top_inset)
                },
                PaneBorderStyle::Borderless => continue,
            };

            let color = if is_focused {
                uniform.focused_rgba
            } else {
                uniform.border_rgba
            };

            for i in 0..num_panes {
                if i == 0 && !matches!(border, PaneBorderStyle::Frame) {
                    continue;
                }
                let pane_title = stack
                    .panes
                    .get(i)
                    .map(|pane| pane_display_title(pane, pane_state.shell_name()))
                    .unwrap_or_else(|| pane_state.shell_name().to_owned());

                let cached = self.cache.get_or_insert_ref(&pane_title, || {
                    CachedTitle::new(font_system, font_size, &pane_title)
                });

                let y_offset = if i <= active_idx {
                    i as f32 * stack_offset
                } else {
                    box_h - (num_panes - i) as f32 * stack_offset
                };

                let current_y = box_y + y_offset;

                let title_x = (PANE_BORDER_THICKNESS + PANE_TITLE_GAP_PADDING + 8.0)
                    * ctx.screen.scale_factor;
                let title_y = current_y * ctx.screen.scale_factor - (font_size * 0.5)
                    + (PANE_BORDER_THICKNESS * ctx.screen.scale_factor * 0.5)
                    + (font_size * 1.2 * 0.5)
                    + 2.0 * ctx.screen.scale_factor;
                let x = box_x * ctx.screen.scale_factor + title_x;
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

        let max_verts = self.buffer.size() as usize / std::mem::size_of::<TextVertex>();
        if vertices.len() > max_verts {
            vertices.truncate(max_verts);
        }
        self.count = vertices.len() as u32;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&vertices));
        }
    }

    /// Returns true if there is pane text to render.
    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    /// Rasterizes and uploads floating pane title text to the GPU.
    pub fn render_floating(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        fp: &FloatingPane,
        title: Option<&str>,
        scale_factor: f32,
    ) {
        if !fp.is_visible {
            self.fp_count = 0;
            return;
        }
        self.invalidate_cache(scale_factor);

        let mut all_vertices = Vec::new();

        let title_size = FLOATING_TITLE_FONT_SIZE * scale_factor;
        let display_title = match title.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => truncate_pane_title(t, 40),
            None => PANE_TITLE.to_owned(),
        };
        let cache_key = format!("__fp__:{display_title}");
        let title_buf = self
            .cache
            .get_or_insert_ref(&cache_key, || {
                CachedTitle::new(font_system, title_size, &display_title)
            });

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

        let max_verts = self.fp_buffer.size() as usize / std::mem::size_of::<TextVertex>();
        if all_vertices.len() > max_verts {
            all_vertices.truncate(max_verts);
        }
        self.fp_count = all_vertices.len() as u32;
        if self.fp_count > 0 {
            queue.write_buffer(&self.fp_buffer, 0, bytemuck::cast_slice(&all_vertices));
        }
    }

    /// Returns true if there is floating pane text to render.
    pub fn should_render_floating(&self) -> bool {
        self.fp_count > 0
    }
}

impl CachedTitle {
    fn new(font_system: &mut FontSystem, font_size: f32, title: &str) -> Self {
        let mut buf = TextBuffer::new(font_system, Metrics::new(font_size, font_size * 1.2));
        buf.set_text(title, &FONT_UI, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        let width = buf
            .layout_runs()
            .flat_map(|run| run.glyphs)
            .map(|glyph| glyph.x + glyph.w)
            .fold(0.0f32, f32::max);
        CachedTitle { buffer: buf, width }
    }
}

fn pane_display_title(pane: &crate::gui::widgets::Pane, fallback: &str) -> String {
    pane.pty
        .as_ref()
        .and_then(|pty| {
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            let t = sb.title.lock().unwrap_or_else(|e| e.into_inner());
            if t.is_empty() {
                None
            } else {
                Some(truncate_pane_title(&t, 40))
            }
        })
        .unwrap_or_else(|| fallback.to_owned())
}

fn truncate_pane_title(title: &str, max_chars: usize) -> String {
    let mut chars = title.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

#[cfg(test)]
mod pane_title_tests {
    use super::pane_display_title;
    use crate::gui::widgets::Pane;

    #[test]
    fn test_untitled_pane_falls_back_to_shell_name() {
        let pane = Pane { pty: None };
        assert_eq!(pane_display_title(&pane, "fish"), "fish");
        assert_eq!(pane_display_title(&pane, ""), "");
    }
}
