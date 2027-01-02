use std::{char, mem, num::NonZeroUsize};

use cosmic_text::{Attrs, Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use lru::LruCache;
use wgpu::{Buffer, BufferUsages, Device, Queue, wgt::BufferDescriptor};

use crate::{
    gui::{
        FONT_ICON, FONT_UI, FONT_UI_MEDIUM,
        text::{Atlas, TextVertex},
        uniforms::TabUniform,
        widgets::{
            SIDEBAR_TAB_HEIGHT, SIDEBAR_TAB_PADDING_LEFT, TAB_CLOSE_BG_SIZE,
            TAB_CLOSE_PADDING_RIGHT, TAB_FONT_SIZE, TAB_HEIGHT, TAB_LINUX_ICON_GLYPH,
            TAB_PADDING_LEFT, TAB_PINNED_ICON_FONT_SIZE, TAB_PINNED_NUMBER_FONT_SIZE,
            TAB_PINNED_OVERFLOW_GLYPH, TAB_TITLE_CAP_HEIGHT, TabBar,
        },
    },
    manifest::Theme,
};

/// Manages text rendering for tabs, including title and index caching.
pub struct TabText {
    pub buffer: Buffer,
    pub count: u32,
    pub drag_vertex_start: u32,
    pub unpinned_vertex_start: u32,
    cached_scale_factor: f32,
    cache: LruCache<String, TextBuffer>,
}

impl TabText {
    /// Creates a new tab text renderer.
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("tabs.text.buffer"),
                size: 2 * 1024 * 1024,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
            drag_vertex_start: 0,
            unpinned_vertex_start: 0,
            cached_scale_factor: scale_factor,
            cache: LruCache::new(NonZeroUsize::new(1024).unwrap()),
        }
    }

    /// Invalidates the text cache if the scale factor has changed.
    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    /// Rasterizes and uploads tab titles and indices to the GPU.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        tab_bar: &TabBar,
        uniform: &TabUniform,
        scale_factor: f32,
        theme: &Theme,
    ) {
        if tab_bar.is_empty() {
            self.count = 0;
            self.drag_vertex_start = 0;
            self.unpinned_vertex_start = 0;
            return;
        }

        let estimated_chars = tab_bar.tabs.len() * 15;
        let mut vertices = Vec::with_capacity(estimated_chars);

        let is_vertical = tab_bar.is_vertical();
        let bar_x = tab_bar.bounds.x * scale_factor;
        let bar_y = tab_bar.bounds.y * scale_factor;
        let tab_h_logical = if is_vertical {
            SIDEBAR_TAB_HEIGHT
        } else {
            TAB_HEIGHT
        };
        let baseline_offset = ((tab_h_logical + TAB_TITLE_CAP_HEIGHT) * 0.5) * scale_factor;
        let mut bell_rgba: [f32; 4] = (&theme.palettes.normal.yellow).into();
        bell_rgba[3] = 1.0;
        let mut selection_rgba: [f32; 4] = (&theme.surface.selection.background).into();
        selection_rgba[3] = 0.75;
        let pc = tab_bar.state.pinned_count;

        let drag_id = tab_bar.dragging_id();
        let mut unpinned_start_seen = false;
        self.unpinned_vertex_start = 0;

        // Category header "PINNED" (vertical mode, only when pinned tabs exist).
        if tab_bar.has_categories() {
            let pinned_scroll = tab_bar.scroll_offset_for(0) * scale_factor;
            let header_y = bar_y - pinned_scroll + 15.0 * scale_factor;
            let mut label_color = uniform.index_rgba;
            label_color[3] *= 0.80;
            let cat_key = "cat:PINNED".to_owned();
            let buf = self.cache.get_or_insert_ref(&cat_key, || {
                Self::build_cache(font_system, "PINNED", 10.0 * scale_factor, &FONT_UI)
            });
            vertices.extend(TextVertex::new(
                buf,
                atlas,
                queue,
                font_system,
                (bar_x + SIDEBAR_TAB_PADDING_LEFT * scale_factor, header_y),
                label_color,
            ));
        }

        for (index, tab) in tab_bar.tabs.iter().enumerate() {
            if Some(tab.id) == drag_id {
                continue;
            }

            let is_pinned = index < pc;
            if !is_pinned && !unpinned_start_seen {
                self.unpinned_vertex_start = vertices.len() as u32;
                unpinned_start_seen = true;

                // Subtle divider + "OTHER TABS" category header in vertical mode.
                if let Some(other_y) = tab_bar.other_header_local_y() {
                    let other_y_px = bar_y + (other_y - tab_bar.state.scroll_offset) * scale_factor;
                    let pad = SIDEBAR_TAB_PADDING_LEFT * scale_factor;
                    let div_w = (tab_bar.bounds.width * scale_factor - pad * 2.0).max(0.0);
                    if div_w > 0.0 {
                        let mut div_color = uniform.index_rgba;
                        div_color[3] *= 0.22;
                        Self::push_quad(
                            &mut vertices,
                            bar_x + pad,
                            other_y_px + 5.0 * scale_factor,
                            div_w,
                            (1.0 * scale_factor).max(1.0),
                            div_color,
                        );
                    }
                    let mut label_color = uniform.index_rgba;
                    label_color[3] *= 0.80;
                    let cat_key = "cat:OTHER TABS".to_owned();
                    let buf = self.cache.get_or_insert_ref(&cat_key, || {
                        Self::build_cache(font_system, "OTHER TABS", 10.0 * scale_factor, &FONT_UI)
                    });
                    vertices.extend(TextVertex::new(
                        buf,
                        atlas,
                        queue,
                        font_system,
                        (bar_x + pad, other_y_px + 22.0 * scale_factor),
                        label_color,
                    ));
                }
            }

            let tab_w = tab_bar.tab_width_at(index) * scale_factor;
            let scroll = tab_bar.scroll_offset_for(index) * scale_factor;
            let (tab_x, y) = if is_vertical {
                (
                    bar_x,
                    bar_y + (tab_bar.tab_start_local(index) + tab.visual_offset_x) * scale_factor
                        - scroll,
                )
            } else {
                (
                    bar_x + (tab_bar.tab_left_local(index) + tab.visual_offset_x) * scale_factor
                        - scroll,
                    bar_y,
                )
            };

            let is_selected = tab_bar.is_selected(tab.id);
            let is_hovered = tab_bar.is_hovered(tab.id);

            if is_pinned && !is_vertical {
                let pinned_color = if tab.is_linux && tab.has_bell {
                    bell_rgba
                } else if is_selected {
                    uniform.pinned_index_rgba
                } else {
                    uniform.index_rgba
                };
                self.render_pinned_glyph(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    index,
                    tab.is_linux,
                    tab.has_bell,
                    (
                        [tab_x, y, tab_w, TAB_HEIGHT * scale_factor],
                        scale_factor,
                        pinned_color,
                    ),
                );
                if tab.has_bell && !tab.is_linux {
                    self.render_lucide_icon(
                        &mut vertices,
                        atlas,
                        queue,
                        font_system,
                        "\u{e059}",
                        "bell",
                        tab_x + tab_w - 14.0 * scale_factor,
                        y + 9.0 * scale_factor,
                        10.0 * scale_factor,
                        bell_rgba,
                    );
                }
                continue;
            }

            let color = if is_selected {
                uniform.title_selected_rgba
            } else if is_hovered {
                uniform.title_hover_rgba
            } else {
                uniform.title_normal_rgba
            };

            let base_pad = if is_vertical {
                SIDEBAR_TAB_PADDING_LEFT
            } else {
                TAB_PADDING_LEFT
            };
            let icon_advance = if let Some((glyph, key, icon_color)) =
                leading_tab_icon(tab.has_bell, tab.is_linux, bell_rgba, color)
            {
                self.render_lucide_icon(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    glyph,
                    key,
                    tab_x + (base_pad - 4.0).max(8.0) * scale_factor,
                    y + (tab_h_logical * 0.5) * scale_factor,
                    12.0 * scale_factor,
                    icon_color,
                );
                14.0 * scale_factor
            } else {
                0.0
            };

            let left_pad = base_pad * scale_factor + icon_advance;
            let right_reserved = (TAB_CLOSE_PADDING_RIGHT + TAB_CLOSE_BG_SIZE + 6.0) * scale_factor;
            let max_title_w = (tab_w - left_pad - right_reserved).max(0.0);
            let max_title_px = max_title_w.floor() as u32;
            let title_font = tab_title_font(is_selected);
            let rename_state = tab_bar.rename.filter(|r| r.tab_id == tab.id);
            let title_font_size = TAB_FONT_SIZE * scale_factor;
            let rename_metrics = max_title_w
                .gt(&0.0)
                .then(|| {
                    rename_state.map(|rename| {
                        let cursor_x = Self::prefix_width(
                            &mut self.cache,
                            font_system,
                            &tab.title,
                            rename.cursor,
                            title_font_size,
                            is_selected,
                            title_font,
                        );
                        let selection = rename.selection.map(|(start, end)| {
                            let start_x = Self::prefix_width(
                                &mut self.cache,
                                font_system,
                                &tab.title,
                                start,
                                title_font_size,
                                is_selected,
                                title_font,
                            );
                            let end_x = Self::prefix_width(
                                &mut self.cache,
                                font_system,
                                &tab.title,
                                end,
                                title_font_size,
                                is_selected,
                                title_font,
                            );
                            (start_x.min(end_x), start_x.max(end_x))
                        });
                        (cursor_x, selection, rename.cursor_visible)
                    })
                })
                .flatten();
            let cache_key = format!(
                "t:{}:{max_title_px}:{}",
                if is_selected { "m" } else { "r" },
                tab.title
            );
            let buf = self.cache.get_or_insert_ref(&cache_key, || {
                Self::build_fitted_title(
                    font_system,
                    &tab.title,
                    title_font_size,
                    max_title_w,
                    title_font,
                )
            });

            if max_title_w > 0.0 {
                let title_x = tab_x + left_pad;
                let max_x = title_x + max_title_w;
                if let Some((cursor_x, selection, cursor_visible)) = rename_metrics {
                    let pad_x = 2.0 * scale_factor;
                    let sel_h = (TAB_FONT_SIZE + 5.0) * scale_factor;
                    let sel_y = y + (tab_h_logical * scale_factor - sel_h) * 0.5;
                    if let Some((start_x, end_x)) = selection {
                        let sel_x = (title_x + start_x - pad_x).max(tab_x);
                        let sel_right = (title_x + end_x + pad_x).min(max_x);
                        let sel_w = (sel_right - sel_x).max(0.0);
                        if sel_w > 0.0 {
                            // Theme selection highlight behind selected rename text.
                            Self::push_quad(
                                &mut vertices,
                                sel_x,
                                sel_y,
                                sel_w,
                                sel_h,
                                selection_rgba,
                            );
                        }
                    }
                    if cursor_visible {
                        let caret_w = (1.5 * scale_factor).round().max(1.0);
                        let caret_x = (title_x + cursor_x)
                            .min((max_x - caret_w).max(title_x))
                            .round();
                        let caret_h = (TAB_FONT_SIZE + 4.0) * scale_factor;
                        let caret_y = y + (tab_h_logical * scale_factor - caret_h) * 0.5;
                        Self::push_quad(
                            &mut vertices,
                            caret_x,
                            caret_y.round(),
                            caret_w,
                            caret_h,
                            color,
                        );
                    }
                }
                Self::emit_clipped_text(
                    &mut vertices,
                    buf,
                    atlas,
                    queue,
                    font_system,
                    (title_x, y + baseline_offset),
                    max_x,
                    color,
                );
            }

            if !is_selected && !is_hovered && index < 9 {
                let index_text = char::from_u32(0x2780 + index as u32).unwrap().to_string();

                let index_buf = self.cache.get_or_insert_ref(&index_text, || {
                    Self::build_cache(
                        font_system,
                        &index_text,
                        TAB_FONT_SIZE * 0.8 * scale_factor,
                        &FONT_UI,
                    )
                });

                let mut text_width = 0.0;
                if let Some(run) = index_buf.layout_runs().next() {
                    text_width = run.line_w;
                }

                let close_center_x =
                    tab_w - (TAB_CLOSE_PADDING_RIGHT + TAB_CLOSE_BG_SIZE * 0.5) * scale_factor;
                let text_x = tab_x + close_center_x - text_width * 0.5;

                vertices.extend(TextVertex::new(
                    index_buf,
                    atlas,
                    queue,
                    font_system,
                    (text_x, y + baseline_offset),
                    uniform.index_rgba,
                ));
            }
        }

        if !unpinned_start_seen {
            self.unpinned_vertex_start = vertices.len() as u32;
        }
        self.drag_vertex_start = vertices.len() as u32;

        if let (Some(id), Some(start_local), Some(drag_index)) = (
            drag_id,
            tab_bar.dragging_left_local(),
            drag_id.and_then(|id| tab_bar.position(id)),
        ) && let Some(tab) = tab_bar.tabs.iter().find(|t| t.id == id)
        {
            let is_pinned = drag_index < pc;
            let tab_w = tab_bar.tab_width_at(drag_index) * scale_factor;
            let scroll = tab_bar.scroll_offset_for(drag_index);
            let (drag_x, drag_y) = if is_vertical {
                (
                    bar_x,
                    (tab_bar.bounds.y + start_local - scroll) * scale_factor,
                )
            } else {
                (
                    (tab_bar.bounds.x + start_local - scroll) * scale_factor,
                    bar_y,
                )
            };

            if is_pinned && !is_vertical {
                let pinned_color = if tab.is_linux && tab.has_bell {
                    bell_rgba
                } else if tab_bar.is_selected(id) {
                    uniform.pinned_index_rgba
                } else {
                    uniform.index_rgba
                };
                self.render_pinned_glyph(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    drag_index,
                    tab.is_linux,
                    tab.has_bell,
                    (
                        [drag_x, drag_y, tab_w, TAB_HEIGHT * scale_factor],
                        scale_factor,
                        pinned_color,
                    ),
                );
                if tab.has_bell && !tab.is_linux {
                    self.render_lucide_icon(
                        &mut vertices,
                        atlas,
                        queue,
                        font_system,
                        "\u{e059}",
                        "bell",
                        drag_x + tab_w - 14.0 * scale_factor,
                        drag_y + 9.0 * scale_factor,
                        10.0 * scale_factor,
                        bell_rgba,
                    );
                }
            } else {
                let base_pad = if is_vertical {
                    SIDEBAR_TAB_PADDING_LEFT
                } else {
                    TAB_PADDING_LEFT
                };
                let is_selected = tab_bar.is_selected(tab.id);
                let color = if is_selected {
                    uniform.title_selected_rgba
                } else if tab_bar.is_hovered(tab.id) {
                    uniform.title_hover_rgba
                } else {
                    uniform.title_normal_rgba
                };
                let icon_advance = if let Some((glyph, key, icon_color)) =
                    leading_tab_icon(tab.has_bell, tab.is_linux, bell_rgba, color)
                {
                    self.render_lucide_icon(
                        &mut vertices,
                        atlas,
                        queue,
                        font_system,
                        glyph,
                        key,
                        drag_x + (base_pad - 4.0).max(8.0) * scale_factor,
                        drag_y + (tab_h_logical * 0.5) * scale_factor,
                        12.0 * scale_factor,
                        icon_color,
                    );
                    14.0 * scale_factor
                } else {
                    0.0
                };
                let left_pad = base_pad * scale_factor + icon_advance;
                let right_reserved =
                    (TAB_CLOSE_PADDING_RIGHT + TAB_CLOSE_BG_SIZE + 6.0) * scale_factor;
                let max_title_w = (tab_w - left_pad - right_reserved).max(0.0);
                let max_title_px = max_title_w.floor() as u32;
                let title_font = tab_title_font(is_selected);
                let cache_key = format!(
                    "t:{}:{max_title_px}:{}",
                    if is_selected { "m" } else { "r" },
                    tab.title
                );
                let buf = self.cache.get_or_insert_ref(&cache_key, || {
                    Self::build_fitted_title(
                        font_system,
                        &tab.title,
                        TAB_FONT_SIZE * scale_factor,
                        max_title_w,
                        title_font,
                    )
                });

                if max_title_w > 0.0 {
                    let title_x = drag_x + left_pad;
                    let max_x = title_x + max_title_w;
                    Self::emit_clipped_text(
                        &mut vertices,
                        buf,
                        atlas,
                        queue,
                        font_system,
                        (title_x.round(), (drag_y + baseline_offset).round()),
                        max_x,
                        color,
                    );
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

    /// Renders a Lucide icon vertically centered at `center_y` starting at `left_x`.
    #[allow(clippy::too_many_arguments)]
    fn render_lucide_icon(
        &mut self,
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        glyph: &str,
        cache_tag: &str,
        left_x: f32,
        center_y: f32,
        font_size: f32,
        color: [f32; 4],
    ) {
        let size_px = font_size.round() as u32;
        let cache_key = format!("{cache_tag}:{size_px}");
        let buf = self.cache.get_or_insert_ref(&cache_key, || {
            Self::build_cache(font_system, glyph, font_size, &FONT_ICON)
        });

        let mut min_top = f32::INFINITY;
        let mut max_bottom = f32::NEG_INFINITY;
        for run in buf.layout_runs() {
            for layout_glyph in run.glyphs.iter() {
                if layout_glyph.x.is_nan()
                    || layout_glyph.y.is_nan()
                    || layout_glyph.x.is_infinite()
                    || layout_glyph.y.is_infinite()
                {
                    continue;
                }
                let physical_glyph = layout_glyph.physical((0.0, 0.0), 1.0);
                let Some(glyph) = atlas.get(queue, font_system, physical_glyph.cache_key) else {
                    continue;
                };
                let top = -(glyph.offset[1] as f32);
                let bottom = top + glyph.size[1] as f32;
                min_top = min_top.min(top);
                max_bottom = max_bottom.max(bottom);
            }
        }

        let baseline_y = if min_top.is_finite() && max_bottom.is_finite() {
            center_y - (min_top + max_bottom) * 0.5
        } else {
            center_y
        };

        vertices.extend(TextVertex::new(
            buf,
            atlas,
            queue,
            font_system,
            (left_x, baseline_y),
            color,
        ));
    }

    /// Returns true if there is tab text to render.
    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pinned_glyph(
        &mut self,
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        index: usize,
        is_linux: bool,
        has_bell: bool,
        layout: ([f32; 4], f32, [f32; 4]),
    ) {
        let tab_bounds = layout.0;
        let scale_factor = layout.1;
        let color = layout.2;

        let (text, font, size) = if is_linux {
            let glyph = if has_bell {
                "\u{e059}"
            } else {
                TAB_LINUX_ICON_GLYPH
            };
            (
                glyph.to_string(),
                &FONT_ICON,
                TAB_PINNED_ICON_FONT_SIZE * scale_factor,
            )
        } else if index < 9 {
            (
                char::from_u32(0x2780 + index as u32).unwrap().to_string(),
                &FONT_UI,
                TAB_PINNED_NUMBER_FONT_SIZE * scale_factor,
            )
        } else {
            (
                TAB_PINNED_OVERFLOW_GLYPH.to_string(),
                &FONT_ICON,
                TAB_PINNED_ICON_FONT_SIZE * scale_factor,
            )
        };

        let cache_key = format!("pinned:{text}");
        let buf = self.cache.get_or_insert_ref(&cache_key, || {
            Self::build_cache(font_system, &text, size, font)
        });

        let tab_center_y = tab_bounds[1] + tab_bounds[3] * 0.5;

        let mut text_width = 0.0f32;
        let mut min_top = f32::INFINITY;
        let mut max_bottom = f32::NEG_INFINITY;
        for run in buf.layout_runs() {
            text_width = text_width.max(run.line_w);
            for layout_glyph in run.glyphs.iter() {
                if layout_glyph.x.is_nan()
                    || layout_glyph.y.is_nan()
                    || layout_glyph.x.is_infinite()
                    || layout_glyph.y.is_infinite()
                {
                    continue;
                }
                let physical_glyph = layout_glyph.physical((0.0, 0.0), 1.0);
                let Some(glyph) = atlas.get(queue, font_system, physical_glyph.cache_key) else {
                    continue;
                };
                let top = -(glyph.offset[1] as f32);
                let bottom = top + glyph.size[1] as f32;
                if top < min_top {
                    min_top = top;
                }
                if bottom > max_bottom {
                    max_bottom = bottom;
                }
            }
        }

        let baseline_y = if min_top.is_finite() && max_bottom.is_finite() {
            tab_center_y - (min_top + max_bottom) * 0.5
        } else {
            tab_center_y
        };

        vertices.extend(TextVertex::new(
            buf,
            atlas,
            queue,
            font_system,
            (
                tab_bounds[0] + (tab_bounds[2] - text_width) * 0.5,
                baseline_y,
            ),
            color,
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn prefix_width(
        cache: &mut LruCache<String, TextBuffer>,
        font_system: &mut FontSystem,
        text: &str,
        char_index: usize,
        font_size: f32,
        is_selected: bool,
        font: &Attrs<'_>,
    ) -> f32 {
        let byte_index = text
            .char_indices()
            .nth(char_index)
            .map(|(i, _)| i)
            .unwrap_or(text.len());
        let prefix = &text[..byte_index];
        if prefix.is_empty() {
            return 0.0;
        }
        let key = format!(
            "w:{}:{font_size}:{prefix}",
            if is_selected { "m" } else { "r" }
        );
        let buf = cache.get_or_insert_ref(&key, || {
            Self::build_cache(font_system, prefix, font_size, font)
        });
        buf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0)
    }

    fn build_cache(
        font_system: &mut FontSystem,
        text: &str,
        font_size: f32,
        font: &Attrs<'_>,
    ) -> TextBuffer {
        let mut buf = TextBuffer::new(font_system, Metrics::new(font_size, font_size * 1.2));
        buf.set_text(text, font, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        buf
    }

    /// Shapes `title` so its rendered width never exceeds `max_width`,
    /// truncating with an ellipsis (`…`) when necessary so it cannot overlap
    /// the close `(x)` button or adjacent tabs.
    fn build_fitted_title(
        font_system: &mut FontSystem,
        title: &str,
        font_size: f32,
        max_width: f32,
        font: &Attrs<'_>,
    ) -> TextBuffer {
        if max_width <= 0.0 || title.is_empty() {
            return Self::build_cache(font_system, "", font_size, font);
        }
        let full = Self::build_cache(font_system, title, font_size, font);
        let full_w = full.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
        if full_w <= max_width {
            return full;
        }

        // Binary-search the longest char prefix whose `"{prefix}…"` fits.
        let char_indices: Vec<usize> = title.char_indices().map(|(i, _)| i).collect();
        let mut lo = 0usize;
        let mut hi = char_indices.len();
        let mut best: Option<TextBuffer> = None;
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let end_byte = if mid < char_indices.len() {
                char_indices[mid]
            } else {
                title.len()
            };
            let candidate = format!("{}…", &title[..end_byte]);
            let buf = Self::build_cache(font_system, &candidate, font_size, font);
            let w = buf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
            if w <= max_width {
                best = Some(buf);
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        best.unwrap_or_else(|| {
            let ell = Self::build_cache(font_system, "…", font_size, font);
            let w = ell.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
            if w <= max_width {
                ell
            } else {
                Self::build_cache(font_system, "", font_size, font)
            }
        })
    }

    /// Emits `TextVertex` quads while discarding any glyph quad whose right
    /// edge extends past `max_x` (hard guard against font overhang into the
    /// close button).
    #[allow(clippy::too_many_arguments)]
    fn emit_clipped_text(
        out: &mut Vec<TextVertex>,
        buf: &TextBuffer,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        origin: (f32, f32),
        max_x: f32,
        color: [f32; 4],
    ) {
        let verts = TextVertex::new(buf, atlas, queue, font_system, origin, color);
        for quad in verts.as_chunks::<6>().0 {
            let right = quad
                .iter()
                .map(|v| v.position[0])
                .fold(f32::NEG_INFINITY, f32::max);
            if right <= max_x + 1.0 {
                out.extend_from_slice(quad);
            }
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
}

fn tab_title_font(is_selected: bool) -> &'static Attrs<'static> {
    if is_selected {
        &FONT_UI_MEDIUM
    } else {
        &FONT_UI
    }
}

/// Resolves the single leading icon slot for a tab: transient status icons
/// (e.g. bell) override the fixed Linux Machine `package` icon until cleared.
fn leading_tab_icon(
    has_bell: bool,
    is_linux: bool,
    bell_rgba: [f32; 4],
    title_rgba: [f32; 4],
) -> Option<(&'static str, &'static str, [f32; 4])> {
    if has_bell {
        Some(("\u{e059}", "bell", bell_rgba))
    } else if is_linux {
        Some((TAB_LINUX_ICON_GLYPH, "linux", title_rgba))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use cosmic_text::fontdb;

    use super::*;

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

    #[test]
    fn long_tab_title_truncates_with_ellipsis_within_max_width() {
        let mut fs = ui_font_system();

        let long = "/Users/developer/Projects/very/deep/nested/directory/name/for/testing/overflow";
        let max_w = 120.0;
        let fitted = TabText::build_fitted_title(&mut fs, long, 26.0, max_w, &FONT_UI);
        let width = fitted.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
        assert!(
            width <= max_w,
            "fitted title width {width} must not exceed max_w {max_w}"
        );
        let rendered: String = fitted.lines.iter().map(|l| l.text()).collect();
        assert!(
            rendered.ends_with('…'),
            "expected ellipsis, got: {rendered}"
        );

        // Zero width produces empty buffer cleanly.
        let empty = TabText::build_fitted_title(&mut fs, long, 26.0, 0.0, &FONT_UI);
        let empty_text: String = empty.lines.iter().map(|l| l.text()).collect();
        assert!(empty_text.is_empty());
    }

    #[test]
    fn selected_tab_uses_medium_face_and_others_use_regular() {
        let mut fs = ui_font_system();
        let regular =
            TabText::build_fitted_title(&mut fs, "shell", 24.0, 200.0, tab_title_font(false));
        let medium =
            TabText::build_fitted_title(&mut fs, "shell", 24.0, 200.0, tab_title_font(true));
        let face_name = |font_system: &FontSystem, buf: &TextBuffer| {
            buf.layout_runs()
                .next()
                .and_then(|run| run.glyphs.first())
                .and_then(|glyph| font_system.db().face(glyph.font_id))
                .map(|face| face.post_script_name.clone())
        };
        assert_eq!(
            face_name(&fs, &regular).as_deref(),
            Some("Inter18pt-Regular")
        );
        assert_eq!(face_name(&fs, &medium).as_deref(), Some("Inter18pt-Medium"));
    }

    #[test]
    fn leading_tab_icon_bell_overrides_linux_package_icon() {
        let bell = [1.0, 0.5, 0.0, 1.0];
        let title = [0.9, 0.9, 0.9, 1.0];

        assert_eq!(leading_tab_icon(false, false, bell, title), None);
        assert_eq!(
            leading_tab_icon(false, true, bell, title),
            Some((TAB_LINUX_ICON_GLYPH, "linux", title))
        );
        assert_eq!(
            leading_tab_icon(true, true, bell, title),
            Some(("\u{e059}", "bell", bell))
        );
        assert_eq!(
            leading_tab_icon(true, false, bell, title),
            Some(("\u{e059}", "bell", bell))
        );
    }
}
