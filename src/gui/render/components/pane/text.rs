use std::{
    f32::consts::{FRAC_PI_2, PI},
    mem,
    num::NonZeroUsize,
};

use cosmic_text::{Attrs, Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use lru::LruCache;
use navix_bsp_tree::NodeId;
use rustc_hash::FxHashMap;
use wgpu::{Buffer, BufferUsages, Device, Queue, wgt::BufferDescriptor};

use crate::{
    gui::{
        Context, FONT_UI, FONT_UI_MEDIUM,
        text::{Atlas, TextVertex},
        uniforms::PaneUniform,
        widgets::{
            FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_TITLE_GAP,
            FLOATING_PANE_TOP_BAR_HEIGHT, FloatingPane, PANE_BORDER_THICKNESS, PANE_OUTER_GAP,
            PANE_STACK_OFFSET, PANE_TITLE_FONT_SIZE, PANE_TITLE_GAP_PADDING, Pane, PaneState,
        },
    },
    manifest::PaneBorderStyle,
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
        let key = format!("r:{PANE_TITLE}");

        let cached = self.cache.get_or_insert_ref(&key, || {
            CachedTitle::new(font_system, font_size, PANE_TITLE, &FONT_UI)
        });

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
        border: PaneBorderStyle,
    ) -> FxHashMap<(NodeId, usize), f32> {
        self.invalidate_cache(scale_factor);
        let font_size = PANE_TITLE_FONT_SIZE * scale_factor;
        let fallback = pane_state.shell_name();
        let mut widths = FxHashMap::default();
        for (&node_id, stack) in &pane_state.stacks {
            let is_focused = pane_state.focused == node_id;
            let stacked = stack.panes.len() > 1;
            for (i, pane) in stack.panes.iter().enumerate() {
                let title = pane_display_title(pane, fallback);
                let medium = pane_title_uses_medium(border, stacked, i == stack.active, is_focused);
                let key = if medium {
                    format!("m:{title}")
                } else {
                    format!("r:{title}")
                };
                let cached = self.cache.get_or_insert_ref(&key, || {
                    CachedTitle::new(font_system, font_size, &title, pane_title_attrs(medium))
                });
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
        let border = match uniform.border_style {
            x if x < 0.5 => PaneBorderStyle::Frame,
            x if x < 1.5 => PaneBorderStyle::Outline,
            x if x < 2.5 => PaneBorderStyle::Compact,
            _ => PaneBorderStyle::Borderless,
        };
        let logical_width = ctx.screen.logical_width();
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

        let top = PaneState::top(
            decorations.toolbar,
            decorations.custom_buttons,
            ctx.config.tab.position,
        );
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
            let is_right_edge = (rect.x + rect.w - logical_width).abs() < 1.0;

            let (box_x, box_y, box_w, box_h) = match border {
                PaneBorderStyle::Frame | PaneBorderStyle::Outline => {
                    let left = if is_left_edge { gap } else { gap * 0.5 };
                    let right = if is_right_edge { gap } else { gap * 0.5 };
                    let top_inset = if is_top_edge { gap } else { gap * 0.5 };
                    let bottom = if (rect.y + rect.h - logical_height).abs() < 1.0 {
                        gap
                    } else {
                        gap * 0.5
                    };
                    (
                        rect.x + left,
                        rect.y + top_inset,
                        (rect.w - left - right).max(0.0),
                        rect.h - top_inset - bottom,
                    )
                },
                PaneBorderStyle::Compact => {
                    let top_inset = if is_top_edge {
                        0.0
                    } else {
                        PANE_BORDER_THICKNESS
                    };
                    (rect.x, rect.y + top_inset, rect.w, rect.h - top_inset)
                },
                PaneBorderStyle::Borderless => continue,
            };

            let color = if is_focused {
                uniform.focused_rgba
            } else {
                uniform.border_rgba
            };

            if num_panes > 1 {
                // Stacked panes: subtle tinted strips for collapsed headers,
                // active left accent pill, right-aligned muted position badge
                // on the active header only, and a hover `×` close button.
                let sf = ctx.screen.scale_factor;
                let cap_h = font_size * 0.73;
                let badge_font_size = 11.0 * sf;
                let badge_cap_h = badge_font_size * 0.73;
                let close_font_size = 14.0 * sf;
                let close_cap_h = close_font_size * 0.62;
                let is_dark = ctx.is_dark;
                let fg_rgba: [f32; 4] =
                    (&ctx.config.theme(is_dark).surface.primary.foreground).into();
                let strip_h_px = stack_offset * sf;
                let bx_px = box_x * sf;
                let bw_px = box_w * sf;

                for i in 0..num_panes {
                    let pane_title = stack
                        .panes
                        .get(i)
                        .map(|pane| pane_display_title(pane, pane_state.shell_name()))
                        .unwrap_or_else(|| pane_state.shell_name().to_owned());
                    let is_active = i == active_idx;
                    let hovered = pane_state
                        .hovered_stack_header
                        .filter(|&(nid, idx, _)| nid == *node_id && idx == i);
                    let is_hovered = hovered.is_some();
                    let over_close = hovered.is_some_and(|(_, _, oc)| oc);

                    let strip_y = if i <= active_idx {
                        box_y + i as f32 * stack_offset
                    } else {
                        box_y + box_h - (num_panes - i) as f32 * stack_offset
                    };
                    let sy_px = strip_y * sf;

                    // 1. Active header left accent pill (`2.5px × 12px`).
                    if is_active && is_focused {
                        let pill_w = (2.5 * sf).round().max(2.0);
                        let pill_h = (12.0 * sf).round();
                        let pill_x = bx_px + 8.0 * sf;
                        let pill_y = sy_px + (strip_h_px - pill_h) * 0.5;
                        Self::push_rounded_rect(
                            &mut vertices,
                            pill_x,
                            pill_y,
                            pill_w,
                            pill_h,
                            pill_w * 0.5,
                            uniform.focused_rgba,
                        );
                    }

                    // 2. Clean title text. The selected pane in a stack uses
                    // the medium UI face.
                    let medium = pane_title_uses_medium(border, true, is_active, is_focused);
                    let title_key = if medium {
                        format!("m:{pane_title}")
                    } else {
                        format!("r:{pane_title}")
                    };
                    let cached = self.cache.get_or_insert_ref(&title_key, || {
                        CachedTitle::new(
                            font_system,
                            font_size,
                            &pane_title,
                            pane_title_attrs(medium),
                        )
                    });
                    let title_width = cached.width;
                    let title_x = bx_px + 18.0 * sf;
                    let title_y = sy_px + (strip_h_px + cap_h) * 0.5;
                    let mut row_color = fg_rgba;
                    let opacity = stacked_title_opacity(is_dark, is_active, is_focused, is_hovered);
                    row_color[3] = (row_color[3] * opacity).clamp(0.0, 1.0);
                    vertices.extend(TextVertex::new(
                        &cached.buffer,
                        atlas,
                        queue,
                        font_system,
                        (title_x, title_y),
                        row_color,
                    ));

                    // 3. Inline position indicator `(i/N)` next to the title.
                    let badge_str = format!("({}/{num_panes})", i + 1);
                    let badge_key = format!("__stack_badge__:{badge_str}");
                    let badge_cached = self.cache.get_or_insert_ref(&badge_key, || {
                        CachedTitle::new(font_system, badge_font_size, &badge_str, &FONT_UI)
                    });
                    let badge_x = title_x + title_width + 7.0 * sf;
                    let badge_y = sy_px + (strip_h_px + badge_cap_h) * 0.5;
                    let max_badge_right = bx_px + bw_px - 30.0 * sf;
                    if badge_x + badge_cached.width <= max_badge_right {
                        let mut badge_col = fg_rgba;
                        badge_col[3] *= if is_active { 0.46 } else { 0.34 };
                        vertices.extend(TextVertex::new(
                            &badge_cached.buffer,
                            atlas,
                            queue,
                            font_system,
                            (badge_x, badge_y),
                            badge_col,
                        ));
                    }

                    // 4. Hover `×` close button with rounded-rect background on the right edge.
                    if is_hovered {
                        let btn_sz = 18.0 * sf;
                        let btn_x = bx_px + bw_px - 24.0 * sf;
                        let btn_y = sy_px + (strip_h_px - btn_sz) * 0.5;
                        if over_close {
                            let btn_bg = if is_dark {
                                [1.0, 1.0, 1.0, 0.14]
                            } else {
                                [0.0, 0.0, 0.0, 0.10]
                            };
                            Self::push_rounded_rect(
                                &mut vertices,
                                btn_x,
                                btn_y,
                                btn_sz,
                                btn_sz,
                                5.0 * sf,
                                btn_bg,
                            );
                        }
                        let close_key = "__stack_close__";
                        let close_cached = self.cache.get_or_insert_ref(close_key, || {
                            CachedTitle::new(font_system, close_font_size, "×", &FONT_UI)
                        });
                        let cx = btn_x + (btn_sz - close_cached.width) * 0.5;
                        let cy = sy_px + (strip_h_px + close_cap_h) * 0.5;
                        let mut close_col = fg_rgba;
                        close_col[3] *= if over_close { 0.95 } else { 0.58 };
                        vertices.extend(TextVertex::new(
                            &close_cached.buffer,
                            atlas,
                            queue,
                            font_system,
                            (cx, cy),
                            close_col,
                        ));
                    }
                }
            } else {
                for i in 0..num_panes {
                    if i == 0 && !matches!(border, PaneBorderStyle::Frame) {
                        continue;
                    }
                    let pane_title = stack
                        .panes
                        .get(i)
                        .map(|pane| pane_display_title(pane, pane_state.shell_name()))
                        .unwrap_or_else(|| pane_state.shell_name().to_owned());

                    let medium = pane_title_uses_medium(border, false, true, is_focused);
                    let title_key = if medium {
                        format!("m:{pane_title}")
                    } else {
                        format!("r:{pane_title}")
                    };
                    let cached = self.cache.get_or_insert_ref(&title_key, || {
                        CachedTitle::new(
                            font_system,
                            font_size,
                            &pane_title,
                            pane_title_attrs(medium),
                        )
                    });

                    let title_x = (PANE_BORDER_THICKNESS + PANE_TITLE_GAP_PADDING + 8.0)
                        * ctx.screen.scale_factor;
                    let title_y = box_y * ctx.screen.scale_factor - (font_size * 0.5)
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
        }

        let max_verts = self.buffer.size() as usize / mem::size_of::<TextVertex>();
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

    fn push_rounded_rect(
        out: &mut Vec<TextVertex>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        if r < 0.5 {
            Self::push_quad(out, x, y, w, h, color);
            return;
        }

        const SEGS: usize = 4;
        let solid = [-1.0, -1.0];
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let center = TextVertex {
            position: [cx, cy],
            uv: solid,
            color,
        };
        let corners = [
            (x + w - r, y + r, -FRAC_PI_2, 0.0),
            (x + w - r, y + h - r, 0.0, FRAC_PI_2),
            (x + r, y + h - r, FRAC_PI_2, PI),
            (x + r, y + r, PI, 1.5 * PI),
        ];

        let mut ring = Vec::with_capacity(4 * (SEGS + 1));
        for &(kx, ky, a0, a1) in &corners {
            for i in 0..=SEGS {
                let t = i as f32 / SEGS as f32;
                let angle = a0 + (a1 - a0) * t;
                ring.push([kx + r * angle.cos(), ky + r * angle.sin()]);
            }
        }
        let n = ring.len();
        for i in 0..n {
            out.push(center);
            out.push(TextVertex {
                position: ring[i],
                uv: solid,
                color,
            });
            out.push(TextVertex {
                position: ring[(i + 1) % n],
                uv: solid,
                color,
            });
        }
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
        let title_buf = self.cache.get_or_insert_ref(&cache_key, || {
            CachedTitle::new(font_system, title_size, &display_title, &FONT_UI)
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

        let max_verts = self.fp_buffer.size() as usize / mem::size_of::<TextVertex>();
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
    fn new(font_system: &mut FontSystem, font_size: f32, title: &str, font: &Attrs<'_>) -> Self {
        let mut buf = TextBuffer::new(font_system, Metrics::new(font_size, font_size * 1.2));
        buf.set_text(title, font, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        let width = buf
            .layout_runs()
            .flat_map(|run| run.glyphs)
            .map(|glyph| glyph.x + glyph.w)
            .fold(0.0f32, f32::max);
        CachedTitle { buffer: buf, width }
    }
}

fn pane_title_uses_medium(
    border: PaneBorderStyle,
    stacked: bool,
    is_active: bool,
    is_focused: bool,
) -> bool {
    if stacked {
        is_active
    } else {
        matches!(border, PaneBorderStyle::Frame) && is_focused
    }
}

fn pane_title_attrs(medium: bool) -> &'static Attrs<'static> {
    if medium { &FONT_UI_MEDIUM } else { &FONT_UI }
}

fn stacked_title_opacity(
    is_dark: bool,
    is_active: bool,
    is_focused: bool,
    is_hovered: bool,
) -> f32 {
    if is_active {
        if is_focused { 1.0 } else { 0.72 }
    } else if is_dark {
        if is_hovered { 0.80 } else { 0.48 }
    } else if is_hovered {
        0.88
    } else {
        0.72
    }
}

fn pane_display_title(pane: &Pane, fallback: &str) -> String {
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
    use cosmic_text::{FontSystem, fontdb};

    use super::{
        CachedTitle, pane_display_title, pane_title_attrs, pane_title_uses_medium,
        stacked_title_opacity,
    };
    use crate::{gui::widgets::Pane, manifest::PaneBorderStyle};

    fn ui_font_system() -> FontSystem {
        let mut db = fontdb::Database::new();
        db.load_font_data(
            include_bytes!("../../../../../fonts/inter/Inter_18pt-Regular.ttf").to_vec(),
        );
        db.load_font_data(
            include_bytes!("../../../../../fonts/inter/Inter_18pt-Medium.ttf").to_vec(),
        );
        FontSystem::new_with_locale_and_db("en-US".to_string(), db)
    }

    fn cached_face_name(font_system: &mut FontSystem, medium: bool) -> Option<String> {
        let title = CachedTitle::new(font_system, 24.0, "shell", pane_title_attrs(medium));
        let glyph = title.buffer.layout_runs().next()?.glyphs.first()?.clone();
        font_system
            .db()
            .face(glyph.font_id)
            .map(|face| face.post_script_name.clone())
    }

    #[test]
    fn test_untitled_pane_falls_back_to_shell_name() {
        let pane = Pane { pty: None };
        assert_eq!(pane_display_title(&pane, "fish"), "fish");
        assert_eq!(pane_display_title(&pane, ""), "");
    }

    #[test]
    fn medium_title_applies_to_framed_active_pane_and_selected_stack_pane() {
        assert!(pane_title_uses_medium(
            PaneBorderStyle::Frame,
            false,
            true,
            true
        ));
        assert!(!pane_title_uses_medium(
            PaneBorderStyle::Frame,
            false,
            true,
            false
        ));
        assert!(!pane_title_uses_medium(
            PaneBorderStyle::Outline,
            false,
            true,
            true
        ));
        assert!(pane_title_uses_medium(
            PaneBorderStyle::Compact,
            true,
            true,
            false
        ));
        assert!(!pane_title_uses_medium(
            PaneBorderStyle::Frame,
            true,
            false,
            true
        ));
    }
    #[test]
    fn stacked_title_opacity_darkens_unselected_light_titles_only() {
        assert!((stacked_title_opacity(false, false, false, false) - 0.72).abs() < f32::EPSILON);
        assert!((stacked_title_opacity(false, false, false, true) - 0.88).abs() < f32::EPSILON);
        assert!((stacked_title_opacity(true, false, false, false) - 0.48).abs() < f32::EPSILON);
        assert!((stacked_title_opacity(true, false, false, true) - 0.80).abs() < f32::EPSILON);
        assert!((stacked_title_opacity(false, true, true, false) - 1.0).abs() < f32::EPSILON);
        assert!((stacked_title_opacity(false, true, false, false) - 0.72).abs() < f32::EPSILON);
        assert!((stacked_title_opacity(true, true, false, false) - 0.72).abs() < f32::EPSILON);
    }

    #[test]
    fn medium_title_renders_with_inter_medium_face() {
        let mut fs = ui_font_system();
        assert_eq!(
            cached_face_name(&mut fs, false).as_deref(),
            Some("Inter18pt-Regular")
        );
        assert_eq!(
            cached_face_name(&mut fs, true).as_deref(),
            Some("Inter18pt-Medium")
        );
        for (border, stacked, active, focused) in [
            (PaneBorderStyle::Frame, false, true, true),
            (PaneBorderStyle::Frame, true, true, false),
        ] {
            let medium = pane_title_uses_medium(border, stacked, active, focused);
            assert!(medium);
            assert_eq!(
                cached_face_name(&mut fs, medium).as_deref(),
                Some("Inter18pt-Medium")
            );
        }
    }
}
