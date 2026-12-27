use std::f32::consts::FRAC_PI_2;

use cosmic_text::{Attrs, Buffer as TextBuffer, FontSystem, Metrics, Shaping, Weight};
use rustc_hash::FxHashMap;
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

use crate::{
    color::Color,
    gui::{
        FONT_ICON, FONT_UI,
        text::{Atlas, TextVertex},
        widgets::{
            DialogButton, MENU_FONT_SIZE, MENU_GUTTER_WIDTH, MENU_HEADER_HEIGHT, MENU_ICON_SIZE,
            MENU_ITEM_HEIGHT, MENU_LABEL_CAP_HEIGHT, MENU_PADDING, MENU_SHORTCUTS_BODY_PADDING,
            MENU_SPLITTER_HEIGHT, MENU_SPLITTER_LINE_THICKNESS, MENU_TEXT_PADDING_X, Menu,
            MenuCacheKey, MenuItem,
        },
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
    DialogTitle(Box<CachedDialogTitle>),
    DialogMessage(TextBuffer),
    DialogButton(TextBuffer),
    Checkbox(Box<CachedCheckbox>),
    Stepper(Box<CachedStepper>),
    Header(TextBuffer),
    SectionHeader(TextBuffer),
    SearchInput(Box<CachedSearchInput>),
    Shortcut(Box<CachedShortcut>),
    ShortcutsFooter(Box<CachedShortcutsFooter>),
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

struct CachedDialogTitle {
    icon: TextBuffer,
    text: TextBuffer,
}

struct CachedCheckbox {
    check: TextBuffer,
    label: TextBuffer,
}

struct CachedStepper {
    label: TextBuffer,
    value: TextBuffer,
    value_width: f32,
    minus: TextBuffer,
    minus_width: f32,
    plus: TextBuffer,
    plus_width: f32,
}

struct CachedShortcut {
    label: TextBuffer,
    /// Chords of keycaps (e.g. `[["⌘", "D"]]` in Direct mode, or
    /// `[["⌃", "B"], ["%"]]` in Prefix mode).
    chords: Vec<Vec<(TextBuffer, f32)>>,
    chord_sep: TextBuffer,
    chord_sep_width: f32,
}

struct CachedShortcutsFooter {
    mode: TextBuffer,
    mode_width: f32,
    up_key: (TextBuffer, f32),
    down_key: (TextBuffer, f32),
    scroll_label: (TextBuffer, f32),
    esc_key: (TextBuffer, f32),
    close_label: (TextBuffer, f32),
}

impl MenuText {
    /// Creates a new menu text renderer.
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("text.vertex.buffer"),
                size: 1024 * 1024,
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
        let shapes = self
            .cache
            .entry(cache_key)
            .or_insert_with(|| Self::build_cache(font_system, menu, scale_factor));

        let menu_x = menu.x * scale_factor;
        let menu_y = menu.y * scale_factor;
        let menu_w = menu.width * scale_factor;
        let menu_vis_h = menu.visible_height * scale_factor;
        let is_dark = menu.uniform.text_rgba[0] > 0.5;
        let is_shortcuts = menu.cache_key == MenuCacheKey::Shortcuts;
        let has_scrollbar = is_shortcuts && menu.max_scroll() > 0.5;

        let icon_x = menu_x + MENU_TEXT_PADDING_X * scale_factor;
        let label_x = menu_x + (MENU_GUTTER_WIDTH + MENU_TEXT_PADDING_X) * scale_factor;
        let menu_top = menu_y;
        let menu_bottom = menu_y + menu_vis_h;

        let pinned_top_h = menu.pinned_top_height() * scale_factor;
        let pinned_bottom_h = menu.pinned_bottom_height() * scale_factor;
        let scroll_top = menu_top + pinned_top_h;
        let scroll_bottom = menu_bottom - pinned_bottom_h;

        let mut vertices = Vec::new();

        if menu.cache_key == MenuCacheKey::CloseConfirm {
            Self::render_close_confirm(
                &mut vertices,
                atlas,
                queue,
                font_system,
                menu,
                shapes,
                scale_factor,
                is_dark,
            );
        } else if is_shortcuts {
            let start_idx = usize::from(pinned_top_h > 0.0);
            let end_idx = menu
                .items
                .len()
                .saturating_sub(usize::from(pinned_bottom_h > 0.0));

            // 1. Pinned top search bar.
            if pinned_top_h > 0.0
                && let (Some(MenuItem::SearchInput { .. }), Some(CachedShape::SearchInput(search))) =
                    (menu.items.first(), shapes.first())
            {
                Self::render_shortcuts_search_bar(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    menu,
                    search,
                    menu_x,
                    menu_y,
                    menu_w,
                    pinned_top_h,
                    scale_factor,
                    is_dark,
                );
            }

            // 2. Scrollable shortcuts body (strictly clipped between header and footer).
            let mut cursor_y = scroll_top + MENU_SHORTCUTS_BODY_PADDING * scale_factor
                - menu.scroll * scale_factor;
            for (item, shape) in menu.items[start_idx..end_idx]
                .iter()
                .zip(shapes[start_idx..end_idx].iter())
            {
                let item_top = cursor_y;
                let item_h = item.height_for(menu.cache_key) * scale_factor;
                cursor_y += item_h;
                if item_top < scroll_top || item_top + item_h > scroll_bottom {
                    continue;
                }
                match (item, shape) {
                    (MenuItem::SectionHeader { .. }, CachedShape::SectionHeader(header)) => {
                        let pad_x = 18.0 * scale_factor;
                        let baseline = item_top + item_h - 7.0 * scale_factor;
                        let mut color = menu.uniform.text_rgba;
                        color[3] *= 0.46;
                        vertices.extend(TextVertex::new(
                            header,
                            atlas,
                            queue,
                            font_system,
                            (menu_x + pad_x, baseline),
                            color,
                        ));
                    },
                    (MenuItem::Shortcut { selected, .. }, CachedShape::Shortcut(shortcut)) => {
                        Self::render_shortcut_row(
                            &mut vertices,
                            atlas,
                            queue,
                            font_system,
                            menu,
                            shortcut,
                            menu_x,
                            item_top,
                            menu_w,
                            item_h,
                            scale_factor,
                            is_dark,
                            has_scrollbar,
                            *selected,
                        );
                    },
                    _ => {},
                }
            }

            // 3. Thin overlay scrollbar thumb when scrollable.
            if has_scrollbar {
                let track_pad = 6.0 * scale_factor;
                let track_top = scroll_top + track_pad;
                let track_h = (scroll_bottom - scroll_top - track_pad * 2.0).max(16.0);
                let viewport_h =
                    (menu.visible_height - menu.pinned_top_height() - menu.pinned_bottom_height())
                        .max(1.0);
                let content_h =
                    (menu.height() - menu.pinned_top_height() - menu.pinned_bottom_height())
                        .max(viewport_h);
                let thumb_h = (track_h * (viewport_h / content_h))
                    .max(24.0 * scale_factor)
                    .min(track_h);
                let progress = (menu.scroll / menu.max_scroll().max(1.0)).clamp(0.0, 1.0);
                let thumb_y = track_top + (track_h - thumb_h) * progress;
                let thumb_w = 4.0 * scale_factor;
                let thumb_x = menu_x + menu_w - 8.0 * scale_factor;
                let thumb_color = if is_dark {
                    [1.0, 1.0, 1.0, 0.22]
                } else {
                    [0.0, 0.0, 0.0, 0.20]
                };
                Self::push_rounded_rect(
                    &mut vertices,
                    thumb_x,
                    thumb_y,
                    thumb_w,
                    thumb_h,
                    thumb_w * 0.5,
                    thumb_color,
                );
            }

            // 4. Pinned bottom footer bar.
            if pinned_bottom_h > 0.0
                && let (
                    Some(MenuItem::ShortcutsFooter { .. }),
                    Some(CachedShape::ShortcutsFooter(footer)),
                ) = (menu.items.last(), shapes.last())
            {
                Self::render_shortcuts_footer(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    menu,
                    footer,
                    menu_x,
                    scroll_bottom,
                    menu_w,
                    pinned_bottom_h,
                    scale_factor,
                    is_dark,
                );
            }
        } else {
            let mut cursor_y = menu_y + MENU_PADDING * scale_factor - menu.scroll * scale_factor;

            for (item, shape) in menu.items.iter().zip(shapes.iter()) {
                let item_top = cursor_y;
                let item_h = item.height_for(menu.cache_key) * scale_factor;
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
                    (MenuItem::Checkbox { .. }, CachedShape::Checkbox(checkbox)) => {
                        let icon_baseline =
                            item_top + (MENU_ITEM_HEIGHT + MENU_ICON_SIZE) * 0.5 * scale_factor;
                        let label_baseline = item_top
                            + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * scale_factor;

                        vertices.extend(TextVertex::new(
                            &checkbox.check,
                            atlas,
                            queue,
                            font_system,
                            (icon_x, icon_baseline),
                            menu.uniform.text_rgba,
                        ));
                        vertices.extend(TextVertex::new(
                            &checkbox.label,
                            atlas,
                            queue,
                            font_system,
                            (label_x, label_baseline),
                            menu.uniform.text_rgba,
                        ));
                    },
                    (
                        MenuItem::Stepper {
                            can_dec, can_inc, ..
                        },
                        CachedShape::Stepper(stepper),
                    ) => {
                        Self::render_stepper_row(
                            &mut vertices,
                            atlas,
                            queue,
                            font_system,
                            menu,
                            stepper,
                            item_top,
                            scale_factor,
                            is_dark,
                            *can_dec,
                            *can_inc,
                        );
                    },
                    (MenuItem::SearchInput { .. }, CachedShape::SearchInput(search)) => {
                        Self::render_inline_search_input(
                            &mut vertices,
                            atlas,
                            queue,
                            font_system,
                            menu,
                            search,
                            menu_x,
                            item_top,
                            item_h,
                            scale_factor,
                        );
                    },
                    (MenuItem::Shortcut { selected, .. }, CachedShape::Shortcut(shortcut)) => {
                        Self::render_shortcut_row(
                            &mut vertices,
                            atlas,
                            queue,
                            font_system,
                            menu,
                            shortcut,
                            menu_x,
                            item_top,
                            menu_w,
                            item_h,
                            scale_factor,
                            is_dark,
                            false,
                            *selected,
                        );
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

            // Render the toast's trailing action button label centered inside its
            // accent pill when enabled (`button_rgba[3] > 0.0`).
            if menu.cache_key == MenuCacheKey::Toast && menu.uniform.button_rgba[3] > 0.0 {
                let [bx, by, bw, bh] = menu.uniform.button_bounds;
                let btn_buf = Self::shape(
                    font_system,
                    menu.toast_action_label,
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
        }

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

    #[allow(clippy::too_many_arguments)]
    fn render_close_confirm(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        menu: &Menu,
        shapes: &[CachedShape],
        sf: f32,
        is_dark: bool,
    ) {
        let Some(layout) = menu.close_confirm_layout() else {
            return;
        };
        let mut title = None;
        let mut body = None;
        let mut checkbox = None;
        let mut checked = false;
        let mut cancel_label = None;
        let mut confirm_label = None;
        for (item, shape) in menu.items.iter().zip(shapes.iter()) {
            match (item, shape) {
                (MenuItem::DialogTitle { .. }, CachedShape::DialogTitle(value)) => {
                    title = Some(value);
                },
                (MenuItem::DialogMessage { .. }, CachedShape::DialogMessage(value)) => {
                    body = Some(value);
                },
                (MenuItem::Checkbox { checked: value, .. }, CachedShape::Checkbox(value_shape)) => {
                    checked = *value;
                    checkbox = Some(value_shape);
                },
                (
                    MenuItem::DialogButton {
                        button: DialogButton::Cancel,
                        ..
                    },
                    CachedShape::DialogButton(value),
                ) => {
                    cancel_label = Some(value);
                },
                (
                    MenuItem::DialogButton {
                        button: DialogButton::Confirm,
                        ..
                    },
                    CachedShape::DialogButton(value),
                ) => {
                    confirm_label = Some(value);
                },
                _ => {},
            }
        }
        let hover = menu.hover_bounds();
        let hovered = |rect: [f32; 4]| {
            hover.is_some_and(|h| {
                (h[0] - rect[0]).abs() < 0.01
                    && (h[1] - rect[1]).abs() < 0.01
                    && (h[2] - rect[2]).abs() < 0.01
                    && (h[3] - rect[3]).abs() < 0.01
            })
        };

        // Warning badge: tinted circle with an amber alert glyph.
        let [bx, by, bw, bh] = layout.icon_box;
        let (badge_bg, badge_fg) = if is_dark {
            (
                dialog_color(245, 158, 11, 0.16),
                dialog_color(251, 191, 36, 1.0),
            )
        } else {
            (
                dialog_color(245, 158, 11, 0.14),
                dialog_color(217, 119, 6, 1.0),
            )
        };
        Self::push_rounded_rect(
            vertices,
            bx * sf,
            by * sf,
            bw * sf,
            bh * sf,
            bw * 0.5 * sf,
            badge_bg,
        );
        if let Some(title) = title {
            let icon_w = Self::measure_width(&title.icon);
            let icon_x = (bx + bw * 0.5) * sf - icon_w * 0.5;
            vertices.extend(TextVertex::new(
                &title.icon,
                atlas,
                queue,
                font_system,
                (icon_x, layout.icon_origin[1] * sf),
                badge_fg,
            ));
            vertices.extend(TextVertex::new(
                &title.text,
                atlas,
                queue,
                font_system,
                (layout.title_origin[0] * sf, layout.title_origin[1] * sf),
                menu.uniform.text_rgba,
            ));
        }
        if let Some(body) = body {
            let mut body_color = menu.uniform.text_rgba;
            body_color[3] *= 0.68;
            vertices.extend(TextVertex::new(
                body,
                atlas,
                queue,
                font_system,
                (layout.body_origin[0] * sf, layout.body_origin[1] * sf),
                body_color,
            ));
        }

        let [dx, dy, dw, dh] = layout.divider;
        Self::push_quad(
            vertices,
            dx * sf,
            dy * sf,
            dw * sf,
            (dh * sf).max(1.0),
            menu.uniform.border_rgba,
        );

        // Remember preference row: checkbox + label, with a subtle row hover.
        if hovered(layout.checkbox_row) {
            let [rx, ry, rw, rh] = layout.checkbox_row;
            Self::push_rounded_rect(
                vertices,
                rx * sf,
                ry * sf,
                rw * sf,
                rh * sf,
                7.0 * sf,
                menu.uniform.hover_rgba,
            );
        }
        let [cb_x, cb_y, cb_w, cb_h] = layout.checkbox_box;
        let (box_border, box_fill) = if checked {
            let accent = if hovered(layout.checkbox_row) {
                dialog_color(96, 165, 250, 1.0)
            } else {
                dialog_color(59, 130, 246, 1.0)
            };
            (accent, accent)
        } else if is_dark {
            (
                dialog_color(
                    255,
                    255,
                    255,
                    if hovered(layout.checkbox_row) {
                        0.42
                    } else {
                        0.28
                    },
                ),
                dialog_color(255, 255, 255, 0.04),
            )
        } else {
            (
                dialog_color(
                    0,
                    0,
                    0,
                    if hovered(layout.checkbox_row) {
                        0.34
                    } else {
                        0.20
                    },
                ),
                dialog_color(0, 0, 0, 0.03),
            )
        };
        let border_w = 1.5 * sf;
        Self::push_rounded_rect(
            vertices,
            cb_x * sf,
            cb_y * sf,
            cb_w * sf,
            cb_h * sf,
            5.0 * sf,
            box_border,
        );
        Self::push_rounded_rect(
            vertices,
            cb_x * sf + border_w,
            cb_y * sf + border_w,
            (cb_w * sf - border_w * 2.0).max(1.0),
            (cb_h * sf - border_w * 2.0).max(1.0),
            (5.0 * sf - border_w).max(1.0),
            box_fill,
        );
        if let Some(checkbox) = checkbox {
            if checked {
                let check_w = Self::measure_width(&checkbox.check);
                let check_x = (cb_x + cb_w * 0.5) * sf - check_w * 0.5;
                vertices.extend(TextVertex::new(
                    &checkbox.check,
                    atlas,
                    queue,
                    font_system,
                    (check_x, layout.checkbox_check_origin[1] * sf),
                    dialog_color(255, 255, 255, 1.0),
                ));
            }
            vertices.extend(TextVertex::new(
                &checkbox.label,
                atlas,
                queue,
                font_system,
                (
                    layout.checkbox_label_origin[0] * sf,
                    layout.checkbox_label_origin[1] * sf,
                ),
                menu.uniform.text_rgba,
            ));
        }

        // Footer: secondary Cancel + destructive Close, right-aligned.
        let cancel_disabled = layout.cancel_disabled;
        let cancel_hover = !cancel_disabled && hovered(layout.cancel);
        let (cancel_border, cancel_fill, cancel_text) = if cancel_disabled {
            let mut text_color = menu.uniform.text_rgba;
            text_color[3] *= 0.34;
            let border = if is_dark {
                dialog_color(255, 255, 255, 0.07)
            } else {
                dialog_color(0, 0, 0, 0.07)
            };
            let fill = if is_dark {
                dialog_color(255, 255, 255, 0.025)
            } else {
                dialog_color(0, 0, 0, 0.02)
            };
            (border, fill, text_color)
        } else if is_dark {
            (
                dialog_color(255, 255, 255, if cancel_hover { 0.24 } else { 0.14 }),
                dialog_color(255, 255, 255, if cancel_hover { 0.14 } else { 0.07 }),
                menu.uniform.text_rgba,
            )
        } else {
            (
                dialog_color(0, 0, 0, if cancel_hover { 0.20 } else { 0.12 }),
                dialog_color(0, 0, 0, if cancel_hover { 0.09 } else { 0.04 }),
                menu.uniform.text_rgba,
            )
        };
        Self::render_dialog_button(
            vertices,
            atlas,
            queue,
            font_system,
            layout.cancel,
            cancel_border,
            cancel_fill,
            cancel_label,
            cancel_text,
            sf,
        );

        let confirm_hover = hovered(layout.confirm);
        Self::render_dialog_button(
            vertices,
            atlas,
            queue,
            font_system,
            layout.confirm,
            dialog_color(248, 113, 113, if confirm_hover { 0.65 } else { 0.35 }),
            if confirm_hover {
                dialog_color(239, 68, 68, 1.0)
            } else {
                dialog_color(220, 38, 38, 1.0)
            },
            confirm_label,
            dialog_color(255, 255, 255, 1.0),
            sf,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dialog_button(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        rect: [f32; 4],
        border_color: [f32; 4],
        fill_color: [f32; 4],
        label: Option<&TextBuffer>,
        text_color: [f32; 4],
        sf: f32,
    ) {
        let [x, y, w, h] = rect;
        let border = 1.0 * sf;
        Self::push_rounded_rect(
            vertices,
            x * sf,
            y * sf,
            w * sf,
            h * sf,
            7.0 * sf,
            border_color,
        );
        Self::push_rounded_rect(
            vertices,
            x * sf + border,
            y * sf + border,
            (w * sf - border * 2.0).max(1.0),
            (h * sf - border * 2.0).max(1.0),
            (7.0 * sf - border).max(1.0),
            fill_color,
        );
        if let Some(label) = label {
            let label_w = Self::measure_width(label);
            let tx = (x + w * 0.5) * sf - label_w * 0.5;
            let ty = (y + (h + MENU_LABEL_CAP_HEIGHT) * 0.5) * sf;
            vertices.extend(TextVertex::new(
                label,
                atlas,
                queue,
                font_system,
                (tx, ty),
                text_color,
            ));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shortcuts_search_bar(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        menu: &Menu,
        search: &CachedSearchInput,
        menu_x: f32,
        top_y: f32,
        menu_w: f32,
        bar_h: f32,
        sf: f32,
        is_dark: bool,
    ) {
        let mut muted = menu.uniform.text_rgba;
        muted[3] *= 0.48;

        let icon_x = menu_x + 18.0 * sf;
        let text_x = menu_x + 42.0 * sf;
        let icon_baseline = top_y + (bar_h + (MENU_ICON_SIZE + 1.0) * sf) * 0.5;
        let text_cap_h = (MENU_FONT_SIZE + 1.0) * 0.73 * sf;
        let text_baseline = top_y + (bar_h + text_cap_h) * 0.5;

        vertices.extend(TextVertex::new(
            &search.icon,
            atlas,
            queue,
            font_system,
            (icon_x, icon_baseline),
            muted,
        ));

        if let Some((sel_start, sel_end)) = search.selection_x
            && sel_end > sel_start
        {
            let sel_h = ((MENU_FONT_SIZE + 6.0) * sf).round().max(1.0);
            let sel_y = top_y + (bar_h - sel_h) * 0.5;
            let sel_col = if is_dark {
                [0.35, 0.55, 0.95, 0.34]
            } else {
                [0.18, 0.45, 0.92, 0.22]
            };
            Self::push_rounded_rect(
                vertices,
                text_x + sel_start,
                sel_y,
                sel_end - sel_start,
                sel_h,
                3.0 * sf,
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

        if menu.cursor_visible {
            let caret_w = (1.5 * sf).round().max(1.0);
            let caret_h = ((MENU_FONT_SIZE + 5.0) * sf).round().max(1.0);
            let caret_x = text_x + search.caret_x_offset;
            let caret_y = top_y + (bar_h - caret_h) * 0.5;
            let mut caret_color = menu.uniform.text_rgba;
            caret_color[3] = 0.92;
            Self::push_quad(vertices, caret_x, caret_y, caret_w, caret_h, caret_color);
        }

        // Right-aligned rounded pill badge (shortcut count / filter status).
        if search.badge_width > 0.0 {
            let pill_pad_x = 9.0 * sf;
            let pill_h = 22.0 * sf;
            let pill_w = search.badge_width + pill_pad_x * 2.0;
            let pill_x = menu_x + menu_w - 16.0 * sf - pill_w;
            let pill_y = top_y + (bar_h - pill_h) * 0.5;

            let (pill_bg, pill_border, pill_text) = if search.no_matches {
                (
                    [0.92, 0.32, 0.32, if is_dark { 0.18 } else { 0.14 }],
                    [0.95, 0.42, 0.42, 0.35],
                    [0.96, 0.46, 0.46, 0.95],
                )
            } else if is_dark {
                (
                    [1.0, 1.0, 1.0, 0.07],
                    [1.0, 1.0, 1.0, 0.10],
                    [1.0, 1.0, 1.0, 0.62],
                )
            } else {
                (
                    [0.0, 0.0, 0.0, 0.05],
                    [0.0, 0.0, 0.0, 0.09],
                    [0.0, 0.0, 0.0, 0.58],
                )
            };

            let r = pill_h * 0.5;
            let bt = (1.0 * sf).round().max(1.0);
            Self::push_rounded_rect(vertices, pill_x, pill_y, pill_w, pill_h, r, pill_border);
            Self::push_rounded_rect(
                vertices,
                pill_x + bt,
                pill_y + bt,
                (pill_w - bt * 2.0).max(1.0),
                (pill_h - bt * 2.0).max(1.0),
                (r - bt).max(1.0),
                pill_bg,
            );

            let badge_cap_h = (MENU_FONT_SIZE - 2.0) * 0.73 * sf;
            let badge_y = pill_y + (pill_h + badge_cap_h) * 0.5;
            vertices.extend(TextVertex::new(
                &search.badge,
                atlas,
                queue,
                font_system,
                (pill_x + pill_pad_x, badge_y),
                pill_text,
            ));
        }

        // Full-width subtle bottom divider.
        let div_h = (1.0 * sf).round().max(1.0);
        Self::push_quad(
            vertices,
            menu_x + 1.0 * sf,
            top_y + bar_h - div_h,
            (menu_w - 2.0 * sf).max(1.0),
            div_h,
            menu.uniform.border_rgba,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shortcut_row(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        menu: &Menu,
        shortcut: &CachedShortcut,
        menu_x: f32,
        item_top: f32,
        menu_w: f32,
        item_h: f32,
        sf: f32,
        is_dark: bool,
        has_scrollbar: bool,
        selected: bool,
    ) {
        if selected {
            let pad = 8.0 * sf;
            let sel_col = if is_dark {
                [1.0, 1.0, 1.0, 0.09]
            } else {
                [0.0, 0.0, 0.0, 0.07]
            };
            Self::push_rounded_rect(
                vertices,
                menu_x + pad,
                item_top + 1.0 * sf,
                (menu_w - pad * 2.0 - if has_scrollbar { 6.0 * sf } else { 0.0 }).max(1.0),
                (item_h - 2.0 * sf).max(1.0),
                6.0 * sf,
                sel_col,
            );
        }
        let pad_left = 18.0 * sf;
        let pad_right = if has_scrollbar { 22.0 * sf } else { 18.0 * sf };
        let label_baseline = item_top + (item_h + MENU_LABEL_CAP_HEIGHT * sf) * 0.5;

        vertices.extend(TextVertex::new(
            &shortcut.label,
            atlas,
            queue,
            font_system,
            (menu_x + pad_left, label_baseline),
            menu.uniform.text_rgba,
        ));

        // Tactile 3D rounded keycap buttons aligned cleanly on the right.
        let cap_h = 22.0 * sf;
        let cap_y = item_top + (item_h - cap_h) * 0.5 - 0.5 * sf;
        let cap_pad_x = 7.0 * sf;
        let cap_min_w = 24.0 * sf;
        let cap_gap = 4.0 * sf;
        let sep_gap = 6.0 * sf;
        let key_cap_h = (MENU_FONT_SIZE - 1.5).max(9.0) * 0.73 * sf;

        let mut sep_color = menu.uniform.text_rgba;
        sep_color[3] *= 0.42;

        let mut right_x = menu_x + menu_w - pad_right;
        for (chord_idx, chord) in shortcut.chords.iter().enumerate().rev() {
            for (tok_buf, tok_w) in chord.iter().rev() {
                let cap_w = (*tok_w + cap_pad_x * 2.0).max(cap_min_w);
                let cap_x = right_x - cap_w;
                Self::push_keycap(
                    vertices,
                    atlas,
                    queue,
                    font_system,
                    cap_x,
                    cap_y,
                    cap_w,
                    cap_h,
                    sf,
                    is_dark,
                    tok_buf,
                    *tok_w,
                    key_cap_h,
                    menu.uniform.text_rgba,
                );
                right_x = cap_x - cap_gap;
            }
            if chord_idx > 0 {
                right_x -= sep_gap - cap_gap;
                let sep_x = right_x - shortcut.chord_sep_width;
                let sep_y = cap_y + (cap_h + key_cap_h) * 0.5;
                vertices.extend(TextVertex::new(
                    &shortcut.chord_sep,
                    atlas,
                    queue,
                    font_system,
                    (sep_x, sep_y),
                    sep_color,
                ));
                right_x = sep_x - sep_gap;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shortcuts_footer(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        menu: &Menu,
        footer: &CachedShortcutsFooter,
        menu_x: f32,
        footer_y: f32,
        menu_w: f32,
        footer_h: f32,
        sf: f32,
        is_dark: bool,
    ) {
        // Subtle top divider.
        let div_h = (1.0 * sf).round().max(1.0);
        Self::push_quad(
            vertices,
            menu_x + 1.0 * sf,
            footer_y,
            (menu_w - 2.0 * sf).max(1.0),
            div_h,
            menu.uniform.border_rgba,
        );

        let hint_cap_h = 11.0 * 0.73 * sf;
        let label_baseline = footer_y + (footer_h + hint_cap_h) * 0.5;
        let mut muted = menu.uniform.text_rgba;
        muted[3] *= 0.54;

        // Left: active keymap mode pill.
        let pill_pad_x = 8.0 * sf;
        let pill_h = 20.0 * sf;
        let pill_w = footer.mode_width + pill_pad_x * 2.0;
        let pill_x = menu_x + 16.0 * sf;
        let pill_y = footer_y + (footer_h - pill_h) * 0.5;
        let pill_bg = if is_dark {
            [1.0, 1.0, 1.0, 0.06]
        } else {
            [0.0, 0.0, 0.0, 0.05]
        };
        Self::push_rounded_rect(vertices, pill_x, pill_y, pill_w, pill_h, 5.0 * sf, pill_bg);
        vertices.extend(TextVertex::new(
            &footer.mode,
            atlas,
            queue,
            font_system,
            (pill_x + pill_pad_x, label_baseline),
            muted,
        ));

        // Right: mini keycap hints `[↑] [↓] Scroll   [Esc] Close`.
        let cap_h = 18.0 * sf;
        let cap_y = footer_y + (footer_h - cap_h) * 0.5 - 0.5 * sf;
        let cap_pad_x = 5.0 * sf;
        let cap_min_w = 19.0 * sf;
        let key_cap_h = 10.5 * 0.73 * sf;
        let mut rx = menu_x + menu_w - 16.0 * sf;

        // "Close" label
        rx -= footer.close_label.1;
        vertices.extend(TextVertex::new(
            &footer.close_label.0,
            atlas,
            queue,
            font_system,
            (rx, label_baseline),
            muted,
        ));
        rx -= 6.0 * sf;

        // [Esc] keycap
        let esc_w = (footer.esc_key.1 + cap_pad_x * 2.0).max(cap_min_w);
        rx -= esc_w;
        Self::push_keycap(
            vertices,
            atlas,
            queue,
            font_system,
            rx,
            cap_y,
            esc_w,
            cap_h,
            sf,
            is_dark,
            &footer.esc_key.0,
            footer.esc_key.1,
            key_cap_h,
            muted,
        );
        rx -= 14.0 * sf;

        // "Scroll" label
        rx -= footer.scroll_label.1;
        vertices.extend(TextVertex::new(
            &footer.scroll_label.0,
            atlas,
            queue,
            font_system,
            (rx, label_baseline),
            muted,
        ));
        rx -= 6.0 * sf;

        // [↓] keycap
        let down_w = (footer.down_key.1 + cap_pad_x * 2.0).max(cap_min_w);
        rx -= down_w;
        Self::push_keycap(
            vertices,
            atlas,
            queue,
            font_system,
            rx,
            cap_y,
            down_w,
            cap_h,
            sf,
            is_dark,
            &footer.down_key.0,
            footer.down_key.1,
            key_cap_h,
            muted,
        );
        rx -= 3.0 * sf;

        // [↑] keycap
        let up_w = (footer.up_key.1 + cap_pad_x * 2.0).max(cap_min_w);
        rx -= up_w;
        Self::push_keycap(
            vertices,
            atlas,
            queue,
            font_system,
            rx,
            cap_y,
            up_w,
            cap_h,
            sf,
            is_dark,
            &footer.up_key.0,
            footer.up_key.1,
            key_cap_h,
            muted,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stepper_row(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        menu: &Menu,
        stepper: &CachedStepper,
        item_top: f32,
        sf: f32,
        is_dark: bool,
        can_dec: bool,
        can_inc: bool,
    ) {
        let (dec, value, inc) = menu.stepper_button_rects(item_top / sf);
        let scale_rect = |r: [f32; 4]| [r[0] * sf, r[1] * sf, r[2] * sf, r[3] * sf];
        let dec = scale_rect(dec);
        let value = scale_rect(value);
        let inc = scale_rect(inc);
        let baseline = item_top + (MENU_ITEM_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5 * sf;
        let label_x = menu.x * sf + MENU_TEXT_PADDING_X * sf;

        vertices.extend(TextVertex::new(
            &stepper.label,
            atlas,
            queue,
            font_system,
            (label_x, baseline),
            menu.uniform.text_rgba,
        ));

        let value_x = value[0] + (value[2] - stepper.value_width) * 0.5;
        vertices.extend(TextVertex::new(
            &stepper.value,
            atlas,
            queue,
            font_system,
            (value_x, baseline),
            menu.uniform.text_rgba,
        ));

        let fill = if is_dark {
            [1.0, 1.0, 1.0, 0.08]
        } else {
            [0.0, 0.0, 0.0, 0.06]
        };
        let disabled_fill = if is_dark {
            [1.0, 1.0, 1.0, 0.03]
        } else {
            [0.0, 0.0, 0.0, 0.025]
        };
        let mut disabled_color = menu.uniform.text_rgba;
        disabled_color[3] *= 0.32;

        let mut draw_button = |rect: [f32; 4], glyph: &TextBuffer, glyph_w: f32, enabled: bool| {
            Self::push_rounded_rect(
                vertices,
                rect[0],
                rect[1],
                rect[2],
                rect[3],
                4.0 * sf,
                if enabled { fill } else { disabled_fill },
            );
            let gx = rect[0] + (rect[2] - glyph_w) * 0.5;
            let gy = rect[1] + (rect[3] + MENU_LABEL_CAP_HEIGHT * sf) * 0.5;
            vertices.extend(TextVertex::new(
                glyph,
                atlas,
                queue,
                font_system,
                (gx, gy),
                if enabled {
                    menu.uniform.text_rgba
                } else {
                    disabled_color
                },
            ));
        };
        draw_button(dec, &stepper.minus, stepper.minus_width, can_dec);
        draw_button(inc, &stepper.plus, stepper.plus_width, can_inc);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inline_search_input(
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        menu: &Menu,
        search: &CachedSearchInput,
        menu_x: f32,
        item_top: f32,
        item_h: f32,
        scale_factor: f32,
    ) {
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
        let text_baseline = box_y + (box_h + MENU_LABEL_CAP_HEIGHT * scale_factor) * 0.5;

        vertices.extend(TextVertex::new(
            &search.icon,
            atlas,
            queue,
            font_system,
            (icon_x, icon_baseline),
            muted,
        ));

        if let Some((sel_start, sel_end)) = search.selection_x
            && sel_end > sel_start
        {
            let sel_h = ((MENU_FONT_SIZE + 5.0) * scale_factor).round().max(1.0);
            let sel_y = box_y + (box_h - sel_h) * 0.5;
            let mut sel_col = menu.uniform.hover_rgba;
            sel_col[3] = sel_col[3].max(0.45);
            Self::push_quad(
                vertices,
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

        if menu.cursor_visible {
            let caret_w = (1.5 * scale_factor).round().max(1.0);
            let caret_h = ((MENU_FONT_SIZE + 4.0) * scale_factor).round().max(1.0);
            let caret_x = text_x + search.caret_x_offset;
            let caret_y = box_y + (box_h - caret_h) * 0.5;
            let mut caret_color = menu.uniform.text_rgba;
            caret_color[3] = 0.92;
            Self::push_quad(vertices, caret_x, caret_y, caret_w, caret_h, caret_color);
        }

        let mut right_edge = box_x + box_w - 6.0 * scale_factor;

        if let Some((ref label_buf, label_w, active)) = search.case_toggle {
            let [bx, _, bw, _] = menu.search_case_toggle_rect(
                item_top / scale_factor,
                (item_top + item_h) / scale_factor,
            );
            let bx = bx * scale_factor;
            let bw = bw * scale_factor;
            let lx = bx + (bw - label_w) * 0.5;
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
                (lx, text_baseline),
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
    }

    /// Renders a tactile 3D rounded keycap button with bottom lip bevel,
    /// crisp border, elevated face, top specular highlight, and centered glyph.
    #[allow(clippy::too_many_arguments)]
    fn push_keycap(
        out: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        sf: f32,
        is_dark: bool,
        tok_buf: &TextBuffer,
        tok_w: f32,
        key_cap_h: f32,
        text_color: [f32; 4],
    ) {
        let radius = 5.5 * sf;
        let bt = (1.0 * sf).round().max(1.0);
        let lip = (1.5 * sf).round().max(1.0);

        let (lip_col, border_col, face_col, sheen_col) = if is_dark {
            (
                [0.03, 0.03, 0.05, 0.72],
                [1.0, 1.0, 1.0, 0.16],
                [0.21, 0.22, 0.25, 0.98],
                [1.0, 1.0, 1.0, 0.10],
            )
        } else {
            (
                [0.0, 0.0, 0.0, 0.14],
                [0.0, 0.0, 0.0, 0.16],
                [1.0, 1.0, 1.0, 0.98],
                [1.0, 1.0, 1.0, 0.85],
            )
        };

        // 1. Subtle physical bottom lip / drop shadow.
        Self::push_rounded_rect(out, x, y + lip, w, h, radius, lip_col);
        // 2. Crisp rounded outer border.
        Self::push_rounded_rect(out, x, y, w, h, radius, border_col);
        // 3. Elevated inner keycap face (inset slightly more on bottom for 3D key depth).
        let inner_x = x + bt;
        let inner_y = y + bt;
        let inner_w = (w - bt * 2.0).max(1.0);
        let inner_h = (h - bt * 2.0 - (0.5 * sf).round()).max(1.0);
        let inner_r = (radius - bt).max(1.0);
        Self::push_rounded_rect(out, inner_x, inner_y, inner_w, inner_h, inner_r, face_col);
        // 4. Hairline top specular sheen inside the flat top edge.
        let sheen_inset = inner_r.min(inner_w * 0.4);
        let sheen_w = (inner_w - sheen_inset * 2.0).max(0.0);
        if sheen_w > 1.0 {
            Self::push_quad(out, inner_x + sheen_inset, inner_y, sheen_w, bt, sheen_col);
        }

        // 5. Optically centered keycap label.
        let text_x = x + (w - tok_w) * 0.5;
        let text_y = y + (h + key_cap_h) * 0.5 - 0.5 * sf;
        out.extend(TextVertex::new(
            tok_buf,
            atlas,
            queue,
            font_system,
            (text_x, text_y),
            text_color,
        ));
    }

    fn build_cache(
        font_system: &mut FontSystem,
        menu: &Menu,
        scale_factor: f32,
    ) -> Vec<CachedShape> {
        let is_shortcuts = menu.cache_key == MenuCacheKey::Shortcuts;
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
                MenuItem::DialogTitle { icon, text } => {
                    let title_attrs = FONT_UI.clone().weight(Weight::SEMIBOLD);
                    CachedShape::DialogTitle(Box::new(CachedDialogTitle {
                        icon: Self::shape(font_system, icon, &FONT_ICON, 20.0 * scale_factor),
                        text: Self::shape(font_system, text, &title_attrs, 15.0 * scale_factor),
                    }))
                },
                MenuItem::DialogMessage { text } => CachedShape::DialogMessage(Self::shape(
                    font_system,
                    text,
                    &FONT_UI,
                    12.5 * scale_factor,
                )),
                MenuItem::DialogButton { label, .. } => {
                    let button_attrs = FONT_UI.clone().weight(Weight::MEDIUM);
                    CachedShape::DialogButton(Self::shape(
                        font_system,
                        label,
                        &button_attrs,
                        MENU_FONT_SIZE * scale_factor,
                    ))
                },
                MenuItem::Checkbox { label, .. } => {
                    CachedShape::Checkbox(Box::new(CachedCheckbox {
                        check: Self::shape(
                            font_system,
                            "\u{e06c}",
                            &FONT_ICON,
                            13.0 * scale_factor,
                        ),
                        label: Self::shape(
                            font_system,
                            label,
                            &FONT_UI,
                            MENU_FONT_SIZE * scale_factor,
                        ),
                    }))
                },
                MenuItem::Stepper { label, value, .. } => {
                    let font_size = MENU_FONT_SIZE * scale_factor;
                    let label = Self::shape(font_system, label, &FONT_UI, font_size);
                    let value = Self::shape(font_system, value, &FONT_UI, font_size);
                    let value_width = Self::measure_width(&value);
                    let minus = Self::shape(font_system, "-", &FONT_UI, font_size);
                    let minus_width = Self::measure_width(&minus);
                    let plus = Self::shape(font_system, "+", &FONT_UI, font_size);
                    let plus_width = Self::measure_width(&plus);
                    CachedShape::Stepper(Box::new(CachedStepper {
                        label,
                        value,
                        value_width,
                        minus,
                        minus_width,
                        plus,
                        plus_width,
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
                    let icon_size = if is_shortcuts {
                        (MENU_ICON_SIZE + 1.0) * scale_factor
                    } else {
                        (MENU_ICON_SIZE - 1.0).max(10.0) * scale_factor
                    };
                    let icon = Self::shape(font_system, "\u{e155}", &FONT_ICON, icon_size);
                    let badge_font_size = if is_shortcuts {
                        (MENU_FONT_SIZE - 2.0).max(9.0) * scale_factor
                    } else {
                        (MENU_FONT_SIZE - 1.5).max(8.0) * scale_factor
                    };
                    let badge_buf = Self::shape(font_system, badge, &FONT_UI, badge_font_size);
                    let badge_width = Self::measure_width(&badge_buf);

                    let case_toggle = case_sensitive.map(|active| {
                        let buf = Self::shape(
                            font_system,
                            "Aa",
                            &FONT_UI,
                            (MENU_FONT_SIZE - 1.5).max(9.0) * scale_factor,
                        );
                        let w = Self::measure_width(&buf);
                        (buf, w, active)
                    });

                    let font_size = if is_shortcuts {
                        (MENU_FONT_SIZE + 1.0) * scale_factor
                    } else {
                        MENU_FONT_SIZE * scale_factor
                    };
                    let box_w = if is_shortcuts {
                        menu.width * scale_factor
                    } else {
                        (menu.width - MENU_PADDING * 2.0) * scale_factor
                    };
                    let toggle_reserved = if case_toggle.is_some() {
                        38.0 * scale_factor
                    } else {
                        0.0
                    };
                    let extra_reserved = if is_shortcuts {
                        84.0 * scale_factor
                    } else {
                        40.0 * scale_factor
                    };
                    let reserved = extra_reserved + badge_width + toggle_reserved;
                    let max_text_w = (box_w - reserved).max(32.0 * scale_factor);

                    let measure = |fs: &mut FontSystem, s: &str| -> f32 {
                        if s.is_empty() {
                            return 0.0;
                        }
                        let b = Self::shape(fs, s, &FONT_UI, font_size);
                        Self::measure_width(&b)
                    };

                    let (text, caret_x_offset, selection_x) = if is_placeholder {
                        let buf = Self::shape(font_system, placeholder, &FONT_UI, font_size);
                        (buf, 0.0, None)
                    } else {
                        let chars: Vec<char> = query.chars().collect();
                        let len = chars.len();
                        let cur = (*cursor).min(len);

                        let mut win_start = 0usize;
                        let mut win_end = len;
                        let full_w = measure(font_system, query);
                        if full_w > max_text_w {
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
                        no_matches: badge == "0/0" || badge == "0 matches",
                    }))
                },
                MenuItem::Shortcut { label, keys, .. } => {
                    let label_buf =
                        Self::shape(font_system, label, &FONT_UI, MENU_FONT_SIZE * scale_factor);
                    let key_font_size = (MENU_FONT_SIZE - 1.5).max(9.0) * scale_factor;
                    let chords: Vec<Vec<(TextBuffer, f32)>> = split_keycap_chords(keys)
                        .into_iter()
                        .map(|chord| {
                            chord
                                .into_iter()
                                .map(|tok| {
                                    let display = format_keycap_token(&tok);
                                    let buf =
                                        Self::shape(font_system, &display, &FONT_UI, key_font_size);
                                    let w = Self::measure_width(&buf);
                                    (buf, w)
                                })
                                .collect()
                        })
                        .collect();
                    let chord_sep = Self::shape(font_system, "›", &FONT_UI, key_font_size);
                    let chord_sep_width = Self::measure_width(&chord_sep);
                    CachedShape::Shortcut(Box::new(CachedShortcut {
                        label: label_buf,
                        chords,
                        chord_sep,
                        chord_sep_width,
                    }))
                },
                MenuItem::SectionHeader { text } => CachedShape::SectionHeader(Self::shape(
                    font_system,
                    text,
                    &FONT_UI,
                    11.0 * scale_factor,
                )),
                MenuItem::ShortcutsFooter { mode } => {
                    let hint_size = 11.0 * scale_factor;
                    let key_size = 10.5 * scale_factor;
                    let shape_pair = |fs: &mut FontSystem, s: &str, sz: f32| {
                        let buf = Self::shape(fs, s, &FONT_UI, sz);
                        let w = Self::measure_width(&buf);
                        (buf, w)
                    };
                    let (mode_buf, mode_width) = shape_pair(font_system, mode, hint_size);
                    let up_key = shape_pair(font_system, "↑", key_size);
                    let down_key = shape_pair(font_system, "↓", key_size);
                    let scroll_label = shape_pair(font_system, "Select · ↵ Run", hint_size);
                    let esc_key = shape_pair(font_system, "Esc", key_size);
                    let close_label = shape_pair(font_system, "Close", hint_size);
                    CachedShape::ShortcutsFooter(Box::new(CachedShortcutsFooter {
                        mode: mode_buf,
                        mode_width,
                        up_key,
                        down_key,
                        scroll_label,
                        esc_key,
                        close_label,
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

    fn measure_width(buf: &TextBuffer) -> f32 {
        buf.layout_runs()
            .next()
            .map(|run| run.line_w)
            .unwrap_or(0.0)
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

    /// Emits a smooth rounded rectangle as a triangle fan (`uv = [-1, -1]`).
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

        // Corner centers in clockwise order: top-right, bottom-right, bottom-left, top-left.
        let corners = [
            (x + w - r, y + r, -FRAC_PI_2, 0.0),
            (x + w - r, y + h - r, 0.0, FRAC_PI_2),
            (x + r, y + h - r, FRAC_PI_2, std::f32::consts::PI),
            (
                x + r,
                y + r,
                std::f32::consts::PI,
                1.5 * std::f32::consts::PI,
            ),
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
            let p0 = ring[i];
            let p1 = ring[(i + 1) % n];
            out.push(center);
            out.push(TextVertex {
                position: p0,
                uv: solid,
                color,
            });
            out.push(TextVertex {
                position: p1,
                uv: solid,
                color,
            });
        }
    }
}

fn dialog_color(red: u8, green: u8, blue: u8, alpha: f32) -> [f32; 4] {
    Color::new(red, green, blue, alpha).into()
}

/// Splits a formatted shortcut string (e.g. `"Cmd+Shift+D"` or `"Ctrl+B ,"`)
/// into chords of individual keycap tokens.
fn split_keycap_chords(keys: &str) -> Vec<Vec<String>> {
    let mut chords = Vec::new();
    for chord in keys.split_whitespace() {
        let mut tokens = Vec::new();
        let mut rest = chord;
        while !rest.is_empty() {
            if let Some(pos) = rest.find('+') {
                let head = &rest[..pos];
                if !head.is_empty() {
                    tokens.push(head.to_owned());
                } else {
                    tokens.push("+".to_owned());
                }
                rest = &rest[pos + 1..];
                if rest.is_empty() {
                    tokens.push("+".to_owned());
                }
            } else {
                tokens.push(rest.to_owned());
                break;
            }
        }
        if !tokens.is_empty() {
            chords.push(tokens);
        }
    }
    if chords.is_empty() && !keys.trim().is_empty() {
        chords.push(vec![keys.trim().to_owned()]);
    }
    chords
}

/// Formats a raw key token into a crisp, platform-idiomatic keycap label.
fn format_keycap_token(tok: &str) -> String {
    if cfg!(target_os = "macos") {
        match tok {
            "Cmd" | "Meta" | "Super" => return "⌘".to_owned(),
            "Shift" => return "⇧".to_owned(),
            "Ctrl" | "Control" => return "⌃".to_owned(),
            "Alt" | "Option" => return "⌥".to_owned(),
            "Enter" | "Return" => return "↩".to_owned(),
            "Backspace" => return "⌫".to_owned(),
            "Delete" => return "⌦".to_owned(),
            "Tab" => return "⇥".to_owned(),
            _ => {},
        }
    }
    match tok {
        "Meta" => "Super".to_owned(),
        "Control" => "Ctrl".to_owned(),
        "Escape" => "Esc".to_owned(),
        "Return" => "Enter".to_owned(),
        other => other.to_owned(),
    }
}
