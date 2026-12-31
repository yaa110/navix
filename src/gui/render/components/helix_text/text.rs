use cosmic_text::{Buffer as TextBuffer, FontSystem};
use rustc_hash::FxHashMap;
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

use crate::{
    color::Color,
    gui::{
        Context, FONT_UI, FONT_UI_MEDIUM,
        handlers::HELIX_BADGE_HEIGHT,
        render::components::menu::MenuText,
        text::{Atlas, TextVertex},
        uniforms::{
            ToolbarUniform, darkest_theme_rgba, foreground_rgba_with_opacity, keycap_colors,
            primary_foreground_rgba,
        },
        widgets::PaneState,
    },
    manifest::Theme,
    term::{
        helix::{HelixMode, HelixWordLabel},
        pty::PtyHandle,
    },
};

const HELIX_BADGE_TILED_BUFFER_SIZE: u64 = 4 * 1024 * 1024;
const HELIX_BADGE_FP_BUFFER_SIZE: u64 = 512 * 1024;

struct CachedText {
    buffer: TextBuffer,
    width: f32,
}

struct PaneOverlay {
    mode: HelixMode,
    labels: Vec<HelixWordLabel>,
    pane_bounds: (f32, f32, f32, f32),
    grid_clip: [f32; 4],
    subpixel_y: f32,
    glyph_wh: (f32, f32),
    viewport_start: usize,
    visible_rows: usize,
}

#[derive(Clone, Copy)]
struct BadgeMetrics {
    mode_size: f32,
    label_size: f32,
    key_size: f32,
    cap_h: f32,
    cap_pad_x: f32,
    cap_min_w: f32,
    key_cap_h: f32,
    gap: f32,
    divider_gap: f32,
    divider_w: f32,
    divider_h: f32,
    pad_x: f32,
    badge_h: f32,
}

impl BadgeMetrics {
    fn new(scale_factor: f32) -> Self {
        let key_size = 10.5 * scale_factor;
        let badge_h = HELIX_BADGE_HEIGHT * scale_factor;
        Self {
            mode_size: 11.5 * scale_factor,
            label_size: 11.5 * scale_factor,
            key_size,
            cap_h: 19.0 * scale_factor,
            cap_pad_x: 7.0 * scale_factor,
            cap_min_w: 24.0 * scale_factor,
            key_cap_h: key_size * 0.73,
            gap: 5.0 * scale_factor,
            divider_gap: 7.0 * scale_factor,
            divider_w: (1.0 * scale_factor).round().max(1.0),
            divider_h: 13.0 * scale_factor,
            pad_x: 10.0 * scale_factor,
            badge_h,
        }
    }

    fn item_gap(&self, prev: BadgeItem, next: BadgeItem) -> f32 {
        if matches!(prev, BadgeItem::Divider) || matches!(next, BadgeItem::Divider) {
            self.divider_gap
        } else {
            self.gap
        }
    }
}

fn mix_rgb(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        1.0,
    ]
}

fn with_alpha(mut color: [f32; 4], alpha: f32) -> [f32; 4] {
    color[3] = alpha;
    color
}

fn is_blue_color(color: &Color) -> bool {
    let max = color.red.max(color.green).max(color.blue);
    let min = color.red.min(color.green).min(color.blue);
    let delta = max - min;
    if delta < 0.15 {
        return false;
    }
    let hue = if max == color.red {
        60.0 * (((color.green - color.blue) / delta).rem_euclid(6.0))
    } else if max == color.green {
        60.0 * ((color.blue - color.red) / delta + 2.0)
    } else {
        60.0 * ((color.red - color.green) / delta + 4.0)
    };
    (180.0..=265.0).contains(&hue)
}

#[derive(Clone, Copy)]
struct BadgeStyle {
    fill: [f32; 4],
    border: [f32; 4],
    accent: [f32; 4],
    hint: [f32; 4],
    divider: [f32; 4],
    keycap_lip: [f32; 4],
    keycap_border: [f32; 4],
    keycap_face: [f32; 4],
    keycap_sheen: [f32; 4],
    keycap_text: [f32; 4],
}

impl BadgeStyle {
    fn for_mode(ctx: &Context, mode: HelixMode) -> Self {
        let is_dark = ctx.is_dark;
        let theme = ctx.config.theme(is_dark);
        Self::for_theme(is_dark, theme, mode)
    }

    fn for_theme(is_dark: bool, theme: &Theme, mode: HelixMode) -> Self {
        let accent: [f32; 4] = match mode {
            HelixMode::Normal => (&theme.palettes.normal.green).into(),
            HelixMode::Select => {
                let candidates = [
                    &theme.palettes.normal.blue,
                    &theme.palettes.bright.blue,
                    &theme.palettes.normal.cyan,
                    &theme.palettes.bright.cyan,
                ];
                if let Some(color) = candidates.into_iter().find(|color| is_blue_color(color)) {
                    color.into()
                } else if is_dark {
                    Color::new(0x6c, 0xc8, 0xff, 1.0).into()
                } else {
                    Color::new(0x25, 0x63, 0xeb, 1.0).into()
                }
            },
        };
        let black = [0.0, 0.0, 0.0, 1.0];
        let white = [1.0, 1.0, 1.0, 1.0];
        let readable_accent = if is_dark {
            mix_rgb(accent, white, 0.14)
        } else {
            mix_rgb(accent, black, 0.32)
        };

        // Use the same surface, text, and keycap logic as menus.
        let fill = ToolbarUniform::color(is_dark, theme);
        let border = foreground_rgba_with_opacity(theme, 0.14);
        let text = primary_foreground_rgba(theme);
        let divider = foreground_rgba_with_opacity(theme, if is_dark { 0.26 } else { 0.20 });
        let keycap = keycap_colors(is_dark, theme);

        Self {
            fill,
            border,
            accent: with_alpha(readable_accent, 0.98),
            hint: text,
            divider,
            keycap_lip: keycap.lip,
            keycap_border: keycap.border,
            keycap_face: keycap.face,
            keycap_sheen: keycap.sheen,
            keycap_text: keycap.text,
        }
    }
}

#[derive(Clone, Copy)]
enum BadgeItem {
    ModeValue(&'static str),
    Hint(&'static str),
    Keycap(&'static str),
    Divider,
}

/// Manages text and keycap overlays for read-only Helix pane badges and jump labels.
pub struct HelixText {
    pub buffer: Buffer,
    pub count: u32,
    pub fp_buffer: Buffer,
    pub fp_count: u32,
    cached_scale_factor: f32,
    cache: FxHashMap<(String, bool, u32), CachedText>,
}

impl HelixText {
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("helix.tiled.text.buffer"),
                size: HELIX_BADGE_TILED_BUFFER_SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            fp_buffer: device.create_buffer(&BufferDescriptor {
                label: Some("helix.floating.text.buffer"),
                size: HELIX_BADGE_FP_BUFFER_SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
            fp_count: 0,
            cached_scale_factor: scale_factor,
            cache: FxHashMap::with_capacity_and_hasher(16, Default::default()),
        }
    }

    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    pub fn should_render_floating(&self) -> bool {
        self.fp_count > 0
    }

    /// Rebuilds and uploads the Helix badge/label text buffers for the frame.
    pub fn render(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        pane_state: &PaneState,
        floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
    ) {
        self.invalidate_cache(ctx.screen.scale_factor);
        let sf = ctx.screen.scale_factor;
        let glyph_wh = (
            (ctx.glyph_size.0 * sf).round().max(1.0),
            (ctx.glyph_size.1 * sf).round().max(1.0),
        );
        let padding = pane_state.padding() * sf;
        let fp_padding = ctx.config.pane.padding * sf;

        let mut tiled = Vec::new();
        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };
            let Some(content) = pane_state.stack_content_rect(*node_id) else {
                continue;
            };
            if let Some(overlay) = Self::collect_overlay(
                pty,
                (content.x, content.y, content.w, content.h),
                padding,
                glyph_wh,
                sf,
                true,
            ) {
                tiled.push(overlay);
            }
        }

        let fp = floating_pty.and_then(|(pty, x, y, w, h)| {
            Self::collect_overlay(pty, (x, y, w, h), fp_padding, glyph_wh, sf, false)
        });

        let mut vertices = Vec::new();
        for overlay in &tiled {
            self.draw_overlay(ctx, &mut vertices, atlas, queue, font_system, overlay, sf);
        }
        self.count = Self::upload_vertices(&self.buffer, queue, vertices);

        let mut fp_vertices = Vec::new();
        if let Some(overlay) = fp.as_ref() {
            self.draw_overlay(
                ctx,
                &mut fp_vertices,
                atlas,
                queue,
                font_system,
                overlay,
                sf,
            );
        }
        self.fp_count = Self::upload_vertices(&self.fp_buffer, queue, fp_vertices);
    }

    fn upload_vertices(buffer: &Buffer, queue: &Queue, mut vertices: Vec<TextVertex>) -> u32 {
        let max_vertices = (buffer.size() as usize) / std::mem::size_of::<TextVertex>();
        if vertices.len() > max_vertices {
            vertices.truncate(max_vertices);
        }
        let count = vertices.len() as u32;
        if count > 0 {
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&vertices));
        }
        count
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_overlay(
        pty: &PtyHandle,
        pane_bounds: (f32, f32, f32, f32),
        padding: f32,
        glyph_wh: (f32, f32),
        sf: f32,
        use_subpixel: bool,
    ) -> Option<PaneOverlay> {
        let (mode, labels, viewport_start, visible_rows, cols, subpixel_y) = {
            let guard = pty.helix.borrow();
            let state = guard.as_ref()?;
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            if sb.is_alt.load(std::sync::atomic::Ordering::Acquire) {
                return None;
            }
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            if visible_rows == 0 {
                return None;
            }
            let cols = sb.cols();
            if cols == 0 {
                return None;
            }
            let total = sb.len();
            let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let subpixel_y = if use_subpixel {
                (pty.scroll_accum.get().clamp(0.0, 0.9999) * glyph_wh.1).round()
            } else {
                0.0
            };
            (
                state.mode,
                state.labels.clone(),
                viewport_start,
                visible_rows,
                cols,
                subpixel_y,
            )
        };
        let (cx, cy, cw, ch) = pane_bounds;
        Some(PaneOverlay {
            mode,
            labels,
            pane_bounds,
            grid_clip: grid_clip_bounds(cx, cy, cw, ch, sf, padding, cols, visible_rows, glyph_wh),
            subpixel_y,
            glyph_wh,
            viewport_start,
            visible_rows,
        })
    }

    fn ensure_text<'a>(
        &'a mut self,
        font_system: &mut FontSystem,
        text: &str,
        medium: bool,
        font_size: f32,
    ) -> &'a CachedText {
        let key = (text.to_owned(), medium, font_size.to_bits());
        if self.cache.len() > 1024 && !self.cache.contains_key(&key) {
            self.cache.clear();
        }
        self.cache.entry(key).or_insert_with(|| {
            let attrs = if medium { &FONT_UI_MEDIUM } else { &FONT_UI };
            let buffer = MenuText::shape(font_system, text, attrs, font_size);
            let width = buffer
                .layout_runs()
                .flat_map(|run| run.glyphs)
                .map(|glyph| glyph.x + glyph.w)
                .fold(0.0f32, f32::max);
            CachedText { buffer, width }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn push_text(
        &mut self,
        out: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        text: &str,
        medium: bool,
        font_size: f32,
        origin: (f32, f32),
        color: [f32; 4],
    ) {
        let cached = self.ensure_text(font_system, text, medium, font_size);
        out.extend(TextVertex::new(
            &cached.buffer,
            atlas,
            queue,
            font_system,
            origin,
            color,
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_overlay(
        &mut self,
        ctx: &Context,
        out: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        overlay: &PaneOverlay,
        sf: f32,
    ) {
        self.draw_jump_labels(ctx, out, atlas, queue, font_system, overlay, sf);
        self.draw_badge(ctx, out, atlas, queue, font_system, overlay, sf);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_jump_labels(
        &mut self,
        ctx: &Context,
        out: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        overlay: &PaneOverlay,
        sf: f32,
    ) {
        if overlay.labels.is_empty() {
            return;
        }
        let clip = overlay.grid_clip;
        let inner_x = clip[0];
        let inner_y = clip[1];
        let theme = ctx.config.theme(ctx.is_dark);
        let label_font_size = 10.5 * sf;
        let cap_h = label_font_size * 0.73;
        let pill_h = 15.0 * sf;
        let pad_x = 4.0 * sf;
        let mut label_bg: [f32; 4] = (&theme.palettes.normal.yellow).into();
        label_bg[3] = 0.98;
        let mut label_fg = darkest_theme_rgba(theme);
        label_fg[3] = 0.98;
        for label in &overlay.labels {
            let Some(screen_row) = label.row.checked_sub(overlay.viewport_start) else {
                continue;
            };
            if screen_row >= overlay.visible_rows {
                continue;
            }
            let row_y = inner_y + screen_row as f32 * overlay.glyph_wh.1 + overlay.subpixel_y;
            if row_y + overlay.glyph_wh.1 <= clip[1] || row_y >= clip[3] {
                continue;
            }
            let text_w = self
                .ensure_text(font_system, &label.label, true, label_font_size)
                .width;
            let pill_w = text_w + pad_x * 2.0;
            if pill_w >= clip[2] - clip[0] {
                continue;
            }
            let mut x = (inner_x + label.visual_col as f32 * overlay.glyph_wh.0).round();
            x = x.clamp(clip[0], (clip[2] - pill_w).max(clip[0]));
            let y = (row_y + (overlay.glyph_wh.1 - pill_h) * 0.5).round();
            if y < clip[1] || y + pill_h > clip[3] {
                continue;
            }
            let radius = 4.0 * sf;
            MenuText::push_rounded_rect(out, x, y, pill_w, pill_h, radius, label_bg);
            let baseline = y + (pill_h + cap_h) * 0.5;
            self.push_text(
                out,
                atlas,
                queue,
                font_system,
                &label.label,
                true,
                label_font_size,
                (x + pad_x, baseline),
                label_fg,
            );
        }
    }

    fn badge_items(mode: HelixMode) -> &'static [BadgeItem] {
        match mode {
            HelixMode::Normal => &[
                BadgeItem::ModeValue("NOR"),
                BadgeItem::Divider,
                BadgeItem::Keycap("ESC"),
                BadgeItem::Hint("exit"),
                BadgeItem::Divider,
                BadgeItem::Keycap("v"),
                BadgeItem::Hint("select"),
            ],
            HelixMode::Select => &[
                BadgeItem::ModeValue("SEL"),
                BadgeItem::Divider,
                BadgeItem::Keycap("ESC"),
                BadgeItem::Hint("back"),
            ],
        }
    }

    fn badge_item_width(
        &mut self,
        font_system: &mut FontSystem,
        item: BadgeItem,
        metrics: &BadgeMetrics,
    ) -> f32 {
        match item {
            BadgeItem::ModeValue(text) => {
                self.ensure_text(font_system, text, true, metrics.mode_size)
                    .width
            },
            BadgeItem::Hint(text) => {
                self.ensure_text(font_system, text, false, metrics.label_size)
                    .width
            },
            BadgeItem::Keycap(token) => {
                let token_w = self
                    .ensure_text(font_system, token, true, metrics.key_size)
                    .width;
                (token_w + metrics.cap_pad_x * 2.0).max(metrics.cap_min_w)
            },
            BadgeItem::Divider => metrics.divider_w,
        }
    }

    fn measure_badge(
        &mut self,
        font_system: &mut FontSystem,
        items: &[BadgeItem],
        metrics: &BadgeMetrics,
    ) -> (Vec<f32>, f32) {
        let widths: Vec<f32> = items
            .iter()
            .map(|&item| self.badge_item_width(font_system, item, metrics))
            .collect();
        let mut content_w = 0.0;
        for (i, width) in widths.iter().enumerate() {
            if i > 0 {
                content_w += metrics.item_gap(items[i - 1], items[i]);
            }
            content_w += *width;
        }
        let badge_w = content_w + metrics.pad_x * 2.0;
        (widths, badge_w)
    }

    fn badge_position(
        pane_bounds: (f32, f32, f32, f32),
        badge_size: (f32, f32),
        sf: f32,
    ) -> Option<(f32, f32)> {
        let (px, py, pw, ph) = pane_bounds;
        let left = (px * sf).round();
        let top = (py * sf).round();
        let right = ((px + pw) * sf).round().max(left);
        let bottom = ((py + ph) * sf).round().max(top);
        let (badge_w, badge_h) = badge_size;
        let badge_w = badge_w.round();
        let badge_h = badge_h.round();
        if right <= left || bottom <= top || badge_w > right - left || badge_h > bottom - top {
            return None;
        }
        // Flush against the bottom-right pane edges.
        Some((right - badge_w, bottom - badge_h))
    }

    fn draw_badge_capsule(
        out: &mut Vec<TextVertex>,
        badge_x: f32,
        badge_y: f32,
        badge_w: f32,
        badge_h: f32,
        sf: f32,
        style: &BadgeStyle,
    ) {
        // Toast style: 10px top-left radius, 1px border, square right/bottom.
        let radius = 10.0 * sf;
        let border = (1.0 * sf).round().max(1.0);
        MenuText::push_top_left_rounded_rect(
            out,
            badge_x,
            badge_y,
            badge_w,
            badge_h,
            radius,
            style.border,
        );
        MenuText::push_top_left_rounded_rect(
            out,
            badge_x + border,
            badge_y + border,
            (badge_w - border * 2.0).max(1.0),
            (badge_h - border * 2.0).max(1.0),
            (radius - border).max(1.0),
            style.fill,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_badge_keycap(
        &mut self,
        out: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        token: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        sf: f32,
        metrics: &BadgeMetrics,
        style: &BadgeStyle,
    ) {
        let radius = (5.0 * sf).min(w * 0.5).min(h * 0.5);
        let lip = (1.0 * sf).round().max(1.0);
        let bt = (1.0 * sf).round().max(1.0);
        MenuText::push_rounded_rect(out, x, y + lip, w, h, radius, style.keycap_lip);
        MenuText::push_rounded_rect(out, x, y, w, h, radius, style.keycap_border);
        let inner_x = x + bt;
        let inner_y = y + bt;
        let inner_w = (w - bt * 2.0).max(1.0);
        let inner_h = (h - bt * 2.0 - (0.5 * sf).round()).max(1.0);
        let inner_r = (radius - bt).max(1.0);
        MenuText::push_rounded_rect(
            out,
            inner_x,
            inner_y,
            inner_w,
            inner_h,
            inner_r,
            style.keycap_face,
        );
        let sheen_w = (inner_w - inner_r.min(inner_w * 0.4) * 2.0).max(0.0);
        let sheen_h = (1.0 * sf).round().max(1.0);
        if sheen_w > 1.0 {
            MenuText::push_rounded_rect(
                out,
                inner_x + inner_r.min(inner_w * 0.4),
                inner_y + 0.5 * sf,
                sheen_w,
                sheen_h,
                sheen_h * 0.5,
                style.keycap_sheen,
            );
        }
        let cached = self.ensure_text(font_system, token, true, metrics.key_size);
        let text_x = x + (w - cached.width) * 0.5;
        let text_y = y + (h + metrics.key_cap_h) * 0.5 - 0.5 * sf;
        out.extend(TextVertex::new(
            &cached.buffer,
            atlas,
            queue,
            font_system,
            (text_x, text_y),
            style.keycap_text,
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_badge(
        &mut self,
        ctx: &Context,
        out: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        overlay: &PaneOverlay,
        sf: f32,
    ) {
        let metrics = BadgeMetrics::new(sf);
        let items = Self::badge_items(overlay.mode);
        let (widths, badge_w) = self.measure_badge(font_system, items, &metrics);
        let Some((badge_x, badge_y)) =
            Self::badge_position(overlay.pane_bounds, (badge_w, metrics.badge_h), sf)
        else {
            return;
        };
        let style = BadgeStyle::for_mode(ctx, overlay.mode);
        Self::draw_badge_capsule(out, badge_x, badge_y, badge_w, metrics.badge_h, sf, &style);

        let cap_y = badge_y + (metrics.badge_h - metrics.cap_h) * 0.5 - 0.5 * sf;
        let mut x = badge_x + metrics.pad_x;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                x += metrics.item_gap(items[i - 1], *item);
            }
            match *item {
                BadgeItem::ModeValue(text) => {
                    let size = metrics.mode_size;
                    let baseline = badge_y + (metrics.badge_h + size * 0.73) * 0.5;
                    self.push_text(
                        out,
                        atlas,
                        queue,
                        font_system,
                        text,
                        true,
                        size,
                        (x.round(), baseline),
                        style.accent,
                    );
                },
                BadgeItem::Hint(text) => {
                    let size = metrics.label_size;
                    let baseline = badge_y + (metrics.badge_h + size * 0.73) * 0.5;
                    self.push_text(
                        out,
                        atlas,
                        queue,
                        font_system,
                        text,
                        false,
                        size,
                        (x.round(), baseline),
                        style.hint,
                    );
                },
                BadgeItem::Keycap(token) => {
                    self.draw_badge_keycap(
                        out,
                        atlas,
                        queue,
                        font_system,
                        token,
                        x.round(),
                        cap_y.round(),
                        widths[i],
                        metrics.cap_h,
                        sf,
                        &metrics,
                        &style,
                    );
                },
                BadgeItem::Divider => {
                    let divider_x = x + (widths[i] - metrics.divider_w) * 0.5;
                    let divider_y = badge_y + (metrics.badge_h - metrics.divider_h) * 0.5;
                    MenuText::push_rounded_rect(
                        out,
                        divider_x.round(),
                        divider_y.round(),
                        metrics.divider_w,
                        metrics.divider_h,
                        metrics.divider_w * 0.5,
                        style.divider,
                    );
                },
            }
            x += widths[i];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn grid_clip_bounds(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale_factor: f32,
    padding: f32,
    cols: usize,
    visible_rows: usize,
    glyph_wh: (f32, f32),
) -> [f32; 4] {
    let left = (x * scale_factor + padding).round();
    let top = (y * scale_factor + padding).round();
    let right = ((x + w) * scale_factor - padding).round().max(left);
    let bottom = ((y + h) * scale_factor - padding).round().max(top);
    let grid_right = (left + cols as f32 * glyph_wh.0).round().min(right);
    let grid_height = (visible_rows as f32 * glyph_wh.1).round();
    let grid_bottom = (top + grid_height).min(bottom);
    [left, top, grid_right.max(left), grid_bottom.max(top)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gui::uniforms::KEYCAP_FACE_OPACITY, manifest::Theme};

    #[test]
    fn helix_badge_uses_tab_bar_surface_primary_text_and_shared_keycaps() {
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let style = BadgeStyle::for_theme(is_dark, &theme, HelixMode::Normal);
            assert_eq!(style.fill, ToolbarUniform::color(is_dark, &theme));
            assert_eq!(style.border, foreground_rgba_with_opacity(&theme, 0.14));
            assert_eq!(style.hint, primary_foreground_rgba(&theme));
            let keycaps = keycap_colors(is_dark, &theme);
            assert_eq!(style.keycap_lip, keycaps.lip);
            assert_eq!(style.keycap_border, keycaps.border);
            assert_eq!(style.keycap_face, keycaps.face);
            assert_eq!(style.keycap_sheen, keycaps.sheen);
            assert_eq!(style.keycap_text, keycaps.text);
            assert_eq!(style.keycap_face[3], KEYCAP_FACE_OPACITY);
        }
    }

    #[test]
    fn helix_badge_keeps_normal_green_and_select_blue_accents() {
        let theme = Theme::default_dark();
        let normal = BadgeStyle::for_theme(true, &theme, HelixMode::Normal);
        let select = BadgeStyle::for_theme(true, &theme, HelixMode::Select);
        assert!(normal.accent[1] > normal.accent[0] && normal.accent[1] > normal.accent[2]);
        assert!(select.accent[2] > select.accent[0] && select.accent[2] > select.accent[1]);
        assert_eq!(normal.fill, select.fill);
        assert_eq!(normal.hint, select.hint);
    }
}
