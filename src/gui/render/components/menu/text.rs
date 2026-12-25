use cosmic_text::{Attrs, Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use rustc_hash::FxHashMap;
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

use crate::gui::{
    FONT_ICON, FONT_UI,
    text::{Atlas, TextVertex},
    widgets::{
        MENU_FONT_SIZE, MENU_GUTTER_WIDTH, MENU_HEADER_HEIGHT, MENU_ICON_SIZE, MENU_ITEM_HEIGHT,
        MENU_LABEL_CAP_HEIGHT, MENU_PADDING, MENU_SPLITTER_HEIGHT, MENU_SPLITTER_LINE_THICKNESS,
        MENU_TEXT_PADDING_X, Menu, MenuCacheKey, MenuItem, TOAST_ACTION_LABEL,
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
    SearchInput(Box<CachedSearchInput>),
    Shortcut(Box<CachedShortcut>),
    Splitter,
}

struct CachedSearchInput {
    icon: TextBuffer,
    text: TextBuffer,
    caret_x_offset: f32,
    selection_x: Option<(f32, f32)>,
    badge: TextBuffer,
    badge_width: f32,
    case_toggle: Option<(TextBuffer, f32, bool)>,
    is_placeholder: bool,
    no_matches: bool,
}

struct CachedAction {
    icon: TextBuffer,
    label: TextBuffer,
}

struct CachedShortcut {
    label: TextBuffer,
    keycaps: Vec<(TextBuffer, f32)>,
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
                    (MenuItem::SearchInput { .. }, CachedShape::SearchInput(search)) => {
                        let pad_x = MENU_PADDING * scale_factor;
                        let box_x = menu_x + pad_x;
                        let box_y = item_top + 4.0 * scale_factor;
                        let box_w = (menu.width - MENU_PADDING * 2.0) * scale_factor;
                        let box_h = (30.0 * scale_factor).max(1.0);

                        let mut muted = menu.uniform.text_rgba;
                        muted[3] *= 0.52;

                        let icon_x = box_x + 6.0 * scale_factor;
                        let text_x = box_x + 26.0 * scale_factor;
                        let icon_baseline = box_y + (box_h + MENU_ICON_SIZE * scale_factor) * 0.5;
                        let text_baseline =
                            box_y + (box_h + MENU_LABEL_CAP_HEIGHT * scale_factor) * 0.5;

                        vertices.extend(TextVertex::new(
                            &search.icon,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, icon_baseline),
                            muted,
                        ));

                        // Selection highlight quad behind selected input text.
                        if let Some((sel_start, sel_end)) = search.selection_x
                            && sel_end > sel_start
                        {
                            let sel_h = ((MENU_FONT_SIZE + 5.0) * scale_factor).round().max(1.0);
                            let sel_y = box_y + (box_h - sel_h) * 0.5;
                            let mut sel_col = menu.uniform.hover_rgba;
                            sel_col[3] = sel_col[3].max(0.45);
                            Self::push_quad(
                                &mut vertices,
                                text_x + sel_start,
                                sel_y,
                                sel_end - sel_start,
                                sel_h,
                                sel_col,
                            );
                        }

                        let text_color = if search.is_placeholder {
                            muted
                        } else {
                            menu.uniform.text_rgba
                        };
                        vertices.extend(TextVertex::new(
                            &search.text,
                            atlas,
                            queue,
                            font_system,
                            (text_x, text_baseline),
                            text_color,
                        ));

                        // Blinking vertical caret at the exact cursor position.
                        if menu.cursor_visible {
                            let caret_w = (1.5 * scale_factor).round().max(1.0);
                            let caret_h = ((MENU_FONT_SIZE + 4.0) * scale_factor).round().max(1.0);
                            let caret_x = text_x + search.caret_x_offset;
                            let caret_y = box_y + (box_h - caret_h) * 0.5;
                            let mut caret_color = menu.uniform.text_rgba;
                            caret_color[3] = 0.92;
                            Self::push_quad(
                                &mut vertices,
                                caret_x,
                                caret_y,
                                caret_w,
                                caret_h,
                                caret_color,
                            );
                        }

                        let mut right_edge = box_x + box_w - 6.0 * scale_factor;

                        // Optional `Aa` case-sensitivity toggle button.
                        if let Some((ref label_buf, label_w, active)) = search.case_toggle {
                            let [bx, by, bw, bh] = menu.search_case_toggle_rect(
                                item_top / scale_factor,
                                (item_top + item_h) / scale_factor,
                            );
                            let bx = bx * scale_factor;
                            let by = by * scale_factor;
                            let bw = bw * scale_factor;
                            let bh = bh * scale_factor;
                            if active {
                                let border_t = (1.0 * scale_factor).round().max(1.0);
                                let mut pill_bg = menu.uniform.hover_rgba;
                                pill_bg[3] = pill_bg[3].max(0.55);
                                Self::push_quad(&mut vertices, bx, by, bw, bh, pill_bg);
                                let bcol = menu.uniform.border_rgba;
                                Self::push_quad(&mut vertices, bx, by, bw, border_t, bcol);
                                Self::push_quad(
                                    &mut vertices,
                                    bx,
                                    by + bh - border_t,
                                    bw,
                                    border_t,
                                    bcol,
                                );
                                Self::push_quad(&mut vertices, bx, by, border_t, bh, bcol);
                                Self::push_quad(
                                    &mut vertices,
                                    bx + bw - border_t,
                                    by,
                                    border_t,
                                    bh,
                                    bcol,
                                );
                            }
                            let lx = bx + (bw - label_w) * 0.5;
                            let ly = by + (bh + (MENU_LABEL_CAP_HEIGHT - 1.0) * scale_factor) * 0.5;
                            let lcolor = if active {
                                menu.uniform.text_rgba
                            } else {
                                muted
                            };
                            vertices.extend(TextVertex::new(
                                label_buf,
                                atlas,
                                queue,
                                font_system,
                                (lx, ly),
                                lcolor,
                            ));
                            right_edge = bx - 8.0 * scale_factor;
                        }

                        if search.badge_width > 0.0 {
                            let badge_x = right_edge - search.badge_width;
                            let badge_color = if search.no_matches {
                                [0.95, 0.44, 0.44, 0.92]
                            } else {
                                muted
                            };
                            vertices.extend(TextVertex::new(
                                &search.badge,
                                atlas,
                                queue,
                                font_system,
                                (badge_x, text_baseline),
                                badge_color,
                            ));
                        }
                    },
                    (MenuItem::Shortcut { .. }, CachedShape::Shortcut(shortcut)) => {
                        let label_baseline = item_top
                            + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;
                        vertices.extend(TextVertex::new(
                            &shortcut.label,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, label_baseline),
                            menu.uniform.text_rgba,
                        ));

                        // Render each shortcut token inside a crisp keycap badge pill.
                        let cap_pad_x = 6.0 * scale_factor;
                        let cap_gap = 4.0 * scale_factor;
                        let cap_h = (MENU_ITEM_HEIGHT - 8.0) * scale_factor;
                        let cap_y = item_top + 4.0 * scale_factor;
                        let border_t = (1.0 * scale_factor).round().max(1.0);
                        let mut cap_bg = menu.uniform.hover_rgba;
                        cap_bg[3] = (cap_bg[3] * 0.95).clamp(0.22, 0.92);
                        let cap_border = menu.uniform.border_rgba;

                        let mut right_x = menu_x + (menu.width - MENU_PADDING - 4.0) * scale_factor;
                        for (tok_buf, tok_w) in shortcut.keycaps.iter().rev() {
                            let cap_w = (tok_w + cap_pad_x * 2.0).max(20.0 * scale_factor);
                            let cap_x = right_x - cap_w;
                            Self::push_quad(&mut vertices, cap_x, cap_y, cap_w, cap_h, cap_bg);
                            Self::push_quad(
                                &mut vertices,
                                cap_x,
                                cap_y,
                                cap_w,
                                border_t,
                                cap_border,
                            );
                            Self::push_quad(
                                &mut vertices,
                                cap_x,
                                cap_y + cap_h - border_t,
                                cap_w,
                                border_t,
                                cap_border,
                            );
                            Self::push_quad(
                                &mut vertices,
                                cap_x,
                                cap_y,
                                border_t,
                                cap_h,
                                cap_border,
                            );
                            Self::push_quad(
                                &mut vertices,
                                cap_x + cap_w - border_t,
                                cap_y,
                                border_t,
                                cap_h,
                                cap_border,
                            );
                            let text_x = cap_x + (cap_w - tok_w) * 0.5;
                            vertices.extend(TextVertex::new(
                                tok_buf,
                                atlas,
                                queue,
                                font_system,
                                (text_x, label_baseline),
                                menu.uniform.text_rgba,
                            ));
                            right_x = cap_x - cap_gap;
                        }
                    },
                    (MenuItem::Header { .. }, CachedShape::Header(header)) => {
                        let baseline = item_top
                            + (MENU_HEADER_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;
                        let mut header_color = menu.uniform.text_rgba;
                        if menu.cache_key != MenuCacheKey::Toast {
                            header_color[3] *= 0.58;
                        }
                        vertices.extend(TextVertex::new(
                            header,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, baseline),
                            header_color,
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

            // Render the toast's trailing "Open" button label centered inside its
            // accent pill when enabled (`button_rgba[3] > 0.0`).
            if menu.cache_key == MenuCacheKey::Toast && menu.uniform.button_rgba[3] > 0.0 {
                let [bx, by, bw, bh] = menu.uniform.button_bounds;
                let btn_buf = Self::shape(
                    font_system,
                    TOAST_ACTION_LABEL,
                    &FONT_UI,
                    (MENU_FONT_SIZE - 1.0).max(9.0) * scale_factor,
                );
                let text_w = btn_buf
                    .layout_runs()
                    .next()
                    .map(|run| run.line_w)
                    .unwrap_or(0.0);
                let tx = bx * scale_factor + ((bw * scale_factor) - text_w) * 0.5;
                let ty = by * scale_factor
                    + (bh * scale_factor + MENU_LABEL_CAP_HEIGHT * scale_factor) * 0.5;
                // Dark high-contrast text on the bright green accent pill.
                let btn_text_color = [0.04, 0.08, 0.05, 1.0];
                vertices.extend(TextVertex::new(
                    &btn_buf,
                    atlas,
                    queue,
                    font_system,
                    (tx, ty),
                    btn_text_color,
                ));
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
                MenuItem::SearchInput {
                    query,
                    cursor,
                    selection,
                    placeholder,
                    badge,
                    case_sensitive,
                } => {
                    let is_placeholder = query.is_empty();
                    let icon = Self::shape(
                        font_system,
                        "\u{e155}",
                        &FONT_ICON,
                        (MENU_ICON_SIZE - 1.0).max(10.0) * scale_factor,
                    );
                    let badge_buf = Self::shape(
                        font_system,
                        badge,
                        &FONT_UI,
                        (MENU_FONT_SIZE - 1.5).max(8.0) * scale_factor,
                    );
                    let badge_width = badge_buf
                        .layout_runs()
                        .next()
                        .map(|run| run.line_w)
                        .unwrap_or(0.0);

                    let case_toggle = case_sensitive.map(|active| {
                        let buf = Self::shape(
                            font_system,
                            "Aa",
                            &FONT_UI,
                            (MENU_FONT_SIZE - 1.5).max(9.0) * scale_factor,
                        );
                        let w = buf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
                        (buf, w, active)
                    });

                    // Compute available horizontal space for the text field.
                    let font_size = MENU_FONT_SIZE * scale_factor;
                    let box_w = (menu.width - MENU_PADDING * 2.0) * scale_factor;
                    let toggle_reserved = if case_toggle.is_some() {
                        38.0 * scale_factor
                    } else {
                        0.0
                    };
                    let reserved = 40.0 * scale_factor + badge_width + toggle_reserved;
                    let max_text_w = (box_w - reserved).max(32.0 * scale_factor);

                    let measure = |fs: &mut FontSystem, s: &str| -> f32 {
                        if s.is_empty() {
                            return 0.0;
                        }
                        let b = Self::shape(fs, s, &FONT_UI, font_size);
                        b.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0)
                    };

                    let (text, caret_x_offset, selection_x) = if is_placeholder {
                        let buf = Self::shape(font_system, placeholder, &FONT_UI, font_size);
                        (buf, 0.0, None)
                    } else {
                        let chars: Vec<char> = query.chars().collect();
                        let len = chars.len();
                        let cur = (*cursor).min(len);

                        // Choose a visible window `[win_start..win_end]` containing `cur`.
                        let mut win_start = 0usize;
                        let mut win_end = len;
                        let full_w = measure(font_system, query);
                        if full_w > max_text_w {
                            // First anchor right edge at `cur` if `0..cur` exceeds max width.
                            let prefix: String = chars[..cur].iter().collect();
                            if measure(font_system, &prefix) > max_text_w {
                                let mut lo = 1usize;
                                let mut hi = cur;
                                while lo < hi {
                                    let mid = (lo + hi) / 2;
                                    let cand: String = chars[mid..cur].iter().collect();
                                    if measure(font_system, &cand) <= max_text_w {
                                        hi = mid;
                                    } else {
                                        lo = mid + 1;
                                    }
                                }
                                win_start = lo.min(cur);
                            }
                            // Then clip the right edge so `win_start..win_end` fits.
                            let mut lo = cur;
                            let mut hi = len;
                            while lo < hi {
                                let mid = (lo + hi).div_ceil(2);
                                let cand: String = chars[win_start..mid].iter().collect();
                                if measure(font_system, &cand) <= max_text_w {
                                    lo = mid;
                                } else {
                                    hi = mid - 1;
                                }
                            }
                            win_end = lo.max(cur);
                        }

                        let visible: String = chars[win_start..win_end].iter().collect();
                        let before_caret: String = chars[win_start..cur].iter().collect();
                        let caret_x = measure(font_system, &before_caret);

                        let sel_x = selection.and_then(|(s, e)| {
                            let vs = s.clamp(win_start, win_end);
                            let ve = e.clamp(win_start, win_end);
                            if vs >= ve {
                                return None;
                            }
                            let pre_s: String = chars[win_start..vs].iter().collect();
                            let pre_e: String = chars[win_start..ve].iter().collect();
                            Some((measure(font_system, &pre_s), measure(font_system, &pre_e)))
                        });

                        let buf = Self::shape(font_system, &visible, &FONT_UI, font_size);
                        (buf, caret_x, sel_x)
                    };

                    CachedShape::SearchInput(Box::new(CachedSearchInput {
                        icon,
                        text,
                        caret_x_offset,
                        selection_x,
                        badge: badge_buf,
                        badge_width,
                        case_toggle,
                        is_placeholder,
                        no_matches: badge == "0/0",
                    }))
                },
                MenuItem::Shortcut { label, keys } => {
                    let label_buf =
                        Self::shape(font_system, label, &FONT_UI, MENU_FONT_SIZE * scale_factor);
                    let key_font_size = (MENU_FONT_SIZE - 1.0).max(9.0) * scale_factor;
                    let keycaps: Vec<(TextBuffer, f32)> = split_keycap_tokens(keys)
                        .into_iter()
                        .map(|tok| {
                            let buf = Self::shape(font_system, &tok, &FONT_UI, key_font_size);
                            let w = buf
                                .layout_runs()
                                .next()
                                .map(|run| run.line_w)
                                .unwrap_or(0.0);
                            (buf, w)
                        })
                        .collect();
                    CachedShape::Shortcut(Box::new(CachedShortcut {
                        label: label_buf,
                        keycaps,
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

/// Splits a formatted shortcut string (e.g. `"Cmd+Shift+D"` or `"Ctrl+B ,"`)
/// into individual display tokens for modern keycap badge rendering.
fn split_keycap_tokens(keys: &str) -> Vec<String> {
    let mut out = Vec::new();
    for chord in keys.split_whitespace() {
        let mut rest = chord;
        while !rest.is_empty() {
            if let Some(pos) = rest.find('+') {
                let head = &rest[..pos];
                if !head.is_empty() {
                    out.push(head.to_owned());
                } else {
                    out.push("+".to_owned());
                }
                rest = &rest[pos + 1..];
                if rest.is_empty() {
                    out.push("+".to_owned());
                }
            } else {
                out.push(rest.to_owned());
                break;
            }
        }
    }
    if out.is_empty() && !keys.trim().is_empty() {
        out.push(keys.trim().to_owned());
    }
    out
}
