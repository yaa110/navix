use std::{
    hash::{Hash, Hasher},
    num::NonZeroUsize,
};

use cosmic_text::{Buffer, CacheKey, Family, Metrics, Shaping, Style, Weight};
use lru::LruCache;
use rustc_hash::{FxHashMap, FxHasher};
use wgpu::Queue;

use crate::{
    color::Color,
    gui::{
        Context,
        render::components::term::{BgVertex, GlyphVertex},
        text::Atlas,
    },
    manifest::Theme,
    term::{
        bidi,
        pty::Selection,
        scrollback::{
            self, Cell, CellExtra, FLAG_BOLD, FLAG_CURLY_UNDERLINE, FLAG_DASHED_UNDERLINE,
            FLAG_DIM, FLAG_DOTTED_UNDERLINE, FLAG_DOUBLE_UNDERLINE, FLAG_FRAMED, FLAG_HIDDEN,
            FLAG_INVERSE, FLAG_ITALIC, FLAG_OVERLINED, FLAG_STRIKETHROUGH, FLAG_UNDERLINE,
            WIDE_CONT,
        },
    },
};

pub struct TermShaper {
    cache: LruCache<u64, CachedGlyphs>,
}

impl Default for TermShaper {
    fn default() -> Self {
        Self {
            cache: LruCache::new(NonZeroUsize::new(8192).unwrap()),
        }
    }
}

#[derive(Clone)]
struct CachedGlyphs {
    /// (logical_col, cache_key, is_color)
    glyphs: Vec<(usize, CacheKey, bool)>,
    baseline_y: f32,
}

impl TermShaper {
    #[allow(clippy::too_many_arguments)]
    pub fn shape_row(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        atlas: &mut Atlas,
        cells: &[Cell],
        extra_table: &[CellExtra],
        pos: (f32, f32),
        glyph_wh: (f32, f32),
        selection: Option<&Selection>,
        // Logical (buffer-absolute) row index. Must correspond to the same row
        // as `cells` so that `is_cell_selected` correctly matches against
        // `Selection::anchor_row` / `extent_row` which are also logical.
        logical_row: usize,
    ) -> (Vec<BgVertex>, Vec<GlyphVertex>) {
        let (pane_x, row_y) = pos;
        let mut bg_vertices = Vec::new();
        let mut glyph_vertices = Vec::new();

        let base_attrs = ctx.config.terminal.font_family.attrs();
        let theme = ctx.config.theme(ctx.is_dark);
        let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();

        let scaled_font_size = ctx.font_size * ctx.screen.scale_factor;
        if scaled_font_size <= 0.0
            || scaled_font_size.is_nan()
            || glyph_wh.0 <= 0.0
            || glyph_wh.0.is_nan()
            || glyph_wh.1 <= 0.0
            || glyph_wh.1.is_nan()
        {
            return (Vec::new(), Vec::new());
        }
        let metrics = Metrics::new(scaled_font_size, glyph_wh.1);
        let total_cols = cells.len();
        let end = total_cols;
        // Per-row visual map for consistent BiDi placement (cursor/mouse/selection).
        let bidi_map = bidi::map_row(cells);

        // Compute the row cache key up-front so clean rows can skip all text
        // building, byte-mapping, and attribute work below. Previously the
        // entire row was rebuilt/allocated on every frame even on cache hits,
        // which made scrolling and typing visibly janky.
        let row_key = Self::row_cache_key(cells, extra_table, glyph_wh.1);
        let cache_hit = self.cache.contains(&row_key);

        // Accumulators for row-level rich-text shaping.
        let mut global_text = String::new();
        let mut global_byte_to_logical: FxHashMap<usize, usize> = FxHashMap::default();
        let mut span_ranges: Vec<(usize, usize)> = Vec::new();
        let mut span_attrs_list: Vec<cosmic_text::Attrs<'_>> = Vec::new();

        let mut col = 0;
        while col < end {
            if col < total_cols && cells[col].ch == WIDE_CONT {
                col += 1;
                continue;
            }

            let span_start = col;
            let mut any_selected = false;
            let anchor = &cells[col.min(total_cols.saturating_sub(1))];
            let is_space = anchor.ch == ' ';
            while col < end && col < total_cols {
                let c = &cells[col];
                if c.ch == WIDE_CONT {
                    col += 1;
                    continue;
                }
                if c.fg != anchor.fg || c.bg != anchor.bg || c.flags != anchor.flags {
                    break;
                }
                if (c.ch == ' ') != is_space {
                    break;
                }
                // Do NOT split on selection boundaries: splitting breaks cursive
                // shaping (Arabic/Persian). Selection is rendered per-cell below.
                if selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, col)) {
                    any_selected = true;
                }
                col += 1;
            }
            let span_end = col.min(total_cols);
            let span_cells = span_end - span_start;

            let is_inverse = anchor.flags & FLAG_INVERSE != 0;
            let is_hidden = anchor.flags & FLAG_HIDDEN != 0;

            let base_bg =
                Self::resolve_color(theme, if is_inverse { anchor.fg } else { anchor.bg }, false);
            let sel_bg: [f32; 4] = (&theme.surface.selection.background).into();
            let base_fg = {
                let mut c = Self::resolve_color(
                    theme,
                    if is_inverse { anchor.bg } else { anchor.fg },
                    true,
                );
                if anchor.flags & FLAG_DIM != 0 {
                    c[3] = 0.5;
                }
                c
            };

            // Detect if this span is predominantly RTL (Arabic/Persian/Hebrew).
            // Used for font selection and to align backgrounds/decorations with
            // BiDi visual glyph placement in simple RTL spans.
            let span_is_rtl = {
                let non_space_rtl = cells[span_start..span_end]
                    .iter()
                    .filter(|c| c.ch != WIDE_CONT && c.ch != ' ')
                    .map(|c| c.ch)
                    .filter(|&ch| crate::term::scrollback::is_rtl_char(ch))
                    .count();
                let non_space_total = cells[span_start..span_end]
                    .iter()
                    .filter(|c| c.ch != WIDE_CONT && c.ch != ' ')
                    .count();
                non_space_total > 0 && non_space_rtl * 2 >= non_space_total
            };

            let bg_y = row_y.round();
            let bg_h = ((row_y + glyph_wh.1).round() - bg_y).max(1.0);
            // Determine whether the span occupies contiguous visual columns.
            // If so, a single background rect is sufficient; otherwise (BiDi
            // reordering or selection) draw per logical cell using BidiMap.
            let mut contiguous = span_cells > 0;
            let mut prev_visual: Option<usize> = None;
            for i in 0..span_cells {
                let v = bidi_map.logical_to_visual_col(span_start + i);
                if let Some(prev) = prev_visual
                    && v != prev.saturating_add(1)
                {
                    contiguous = false;
                    break;
                }
                prev_visual = Some(v);
            }
            if any_selected || !contiguous {
                for logical_i in 0..span_cells {
                    let abs_col = span_start + logical_i;
                    let visual_col = bidi_map.logical_to_visual_col(abs_col);
                    let selected = selection
                        .is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
                    let bg_x = (pane_x + visual_col as f32 * glyph_wh.0).round();
                    let bg_w =
                        ((pane_x + (visual_col + 1) as f32 * glyph_wh.0).round() - bg_x).max(1.0);
                    bg_vertices.push(BgVertex {
                        origin: [bg_x, bg_y],
                        size: [bg_w, bg_h],
                        color: if selected { sel_bg } else { base_bg },
                    });
                }
            } else {
                let first_visual = bidi_map.logical_to_visual_col(span_start);
                let last_visual =
                    bidi_map.logical_to_visual_col(span_start + span_cells.saturating_sub(1));
                let bg_x = (pane_x + first_visual as f32 * glyph_wh.0).round();
                let bg_w =
                    ((pane_x + (last_visual + 1) as f32 * glyph_wh.0).round() - bg_x).max(1.0);
                bg_vertices.push(BgVertex {
                    origin: [bg_x, bg_y],
                    size: [bg_w, bg_h],
                    color: base_bg,
                });
            }

            if is_hidden {
                continue;
            }

            if !cache_hit {
                // Build the text string for shaping in LOGICAL order.
                //
                // cosmic-text with Shaping::Advanced handles bidi (Unicode RTL)
                // internally via unicode-bidi + HarfBuzz. We feed it the cells in
                // logical (typing) order. Each returned glyph carries a `start`
                // byte offset pointing back to its LOGICAL position in our input.
                // `glyph.x` gives the visual position from the layout; in a
                // fixed-width terminal grid we snap it to cell columns.
                let span_slice = &cells[span_start..span_end];
                let text: String = span_slice
                    .iter()
                    .filter(|c| c.ch != WIDE_CONT)
                    .flat_map(|c| {
                        let suffix_iter = if c.extra_index != 0 {
                            let idx = c.extra_index as usize - 1;
                            if let Some(extra) = extra_table.get(idx) {
                                &extra.suffix[..extra.suffix_len as usize]
                            } else {
                                &[][..]
                            }
                        } else {
                            &[][..]
                        };
                        std::iter::once(c.ch).chain(suffix_iter.iter().copied())
                    })
                    .collect();
                if text.is_empty() {
                    continue;
                }

                // Pick the right font family for the span.  RTL spans use the
                // configured perso-arabic font (Vazir Code by default).  Without
                // this, cosmic-text's per-glyph fallback can pick a system font
                // (e.g. Menlo) that has minimal Arabic glyph quality.
                let mut attrs = if span_is_rtl {
                    base_attrs.clone().family(Family::Name(
                        ctx.config
                            .terminal
                            .font_family
                            .perso_arabic
                            .as_deref()
                            .unwrap_or("Vazir Code FD-WOL"),
                    ))
                } else {
                    base_attrs.clone()
                };
                if anchor.flags & FLAG_BOLD != 0 {
                    attrs = attrs.weight(Weight::BOLD);
                } else if anchor.flags & FLAG_DIM != 0 {
                    attrs = attrs.weight(Weight::THIN);
                }
                if anchor.flags & FLAG_ITALIC != 0 {
                    attrs = attrs.style(Style::Italic);
                }

                // Collect this span for row-level rich-text shaping.
                let span_start_byte = global_text.len();
                global_text.push_str(&text);
                let span_end_byte = global_text.len();
                span_ranges.push((span_start_byte, span_end_byte));
                span_attrs_list.push(attrs.clone());

                // Map byte offsets (global) to absolute logical cell columns.
                let mut current_byte = span_start_byte;
                for (i, c) in span_slice.iter().enumerate() {
                    if c.ch != WIDE_CONT {
                        global_byte_to_logical.insert(current_byte, span_start + i);
                        current_byte += c.ch.len_utf8();
                        // Advance past any suffix bytes — they belong to the same column.
                        if c.extra_index != 0 {
                            let idx = c.extra_index as usize - 1;
                            if let Some(extra) = extra_table.get(idx) {
                                for &sc in &extra.suffix[..extra.suffix_len as usize] {
                                    global_byte_to_logical.insert(current_byte, span_start + i);
                                    current_byte += sc.len_utf8();
                                }
                            }
                        }
                    }
                }
            }

            Self::decorations(
                &mut bg_vertices,
                &mut glyph_vertices,
                &cells[span_start..span_end],
                span_start,
                &bidi_map,
                (pane_x, row_y),
                glyph_wh,
                base_fg,
            );
        }

        // Row-level rich-text shaping (preserves joining across style boundaries).
        if cache_hit {
            let cached = self.cache.get(&row_key).expect("cache entry present");
            Self::emit_cached_glyphs(
                cached,
                atlas,
                queue,
                &mut font_system,
                cells,
                &bidi_map,
                pane_x,
                row_y,
                glyph_wh,
                selection,
                logical_row,
                theme,
                &mut glyph_vertices,
            );
        } else if !global_text.is_empty() {
            let mut buf = Buffer::new(&mut font_system, metrics);
            let mut spans: Vec<(&str, cosmic_text::Attrs<'_>)> = Vec::new();
            for ((start, end), attrs) in span_ranges.iter().zip(span_attrs_list.iter()) {
                if *end > *start {
                    spans.push((&global_text[*start..*end], attrs.clone()));
                }
            }
            if !spans.is_empty() {
                buf.set_rich_text(spans, &cosmic_text::Attrs::new(), Shaping::Advanced, None);
            }
            buf.shape_until_scroll(&mut font_system, false);

            let mut glyphs = Vec::new();
            let mut baseline_y = 0.0f32;
            if let Some(run) = buf.layout_runs().next() {
                baseline_y = run.line_y;
                for glyph in run.glyphs.iter() {
                    if glyph.x.is_nan()
                        || glyph.y.is_nan()
                        || glyph.x.is_infinite()
                        || glyph.y.is_infinite()
                    {
                        tracing::warn!(
                            "Skipping invalid layout glyph position: x={}, y={}, text={:?}",
                            glyph.x,
                            glyph.y,
                            global_text
                        );
                        continue;
                    }
                    let phys = glyph.physical((0.0, 0.0), 1.0);
                    let logical_col = *global_byte_to_logical.get(&glyph.start).unwrap_or(&0);
                    glyphs.push((logical_col, phys.cache_key, false));
                }
            }
            if glyphs.is_empty() {
                tracing::debug!(
                    "Row-level shaping produced no glyphs; falling back to per-span shaping"
                );
                for ((start, end), attrs) in span_ranges.iter().zip(span_attrs_list.iter()) {
                    if *end <= *start {
                        continue;
                    }
                    let span_text = &global_text[*start..*end];
                    if span_text.is_empty() {
                        continue;
                    }
                    let mut span_buf = Buffer::new(&mut font_system, metrics);
                    span_buf.set_text(span_text, attrs, Shaping::Advanced, None);
                    span_buf.shape_until_scroll(&mut font_system, false);
                    if let Some(run) = span_buf.layout_runs().next() {
                        if baseline_y == 0.0 {
                            baseline_y = run.line_y;
                        }
                        for glyph in run.glyphs.iter() {
                            if glyph.x.is_nan()
                                || glyph.y.is_nan()
                                || glyph.x.is_infinite()
                                || glyph.y.is_infinite()
                            {
                                continue;
                            }
                            let phys = glyph.physical((0.0, 0.0), 1.0);
                            let logical_col = *global_byte_to_logical
                                .get(&(*start + glyph.start))
                                .unwrap_or(&0);
                            glyphs.push((logical_col, phys.cache_key, false));
                        }
                    }
                }
            }
            for (_, key, is_color) in glyphs.iter_mut() {
                if let Some(meta) = atlas.get(queue, &mut font_system, *key) {
                    *is_color = meta.is_color;
                }
            }

            self.cache.put(row_key, CachedGlyphs { glyphs, baseline_y });
            let cached = self.cache.get(&row_key).expect("just inserted");
            Self::emit_cached_glyphs(
                cached,
                atlas,
                queue,
                &mut font_system,
                cells,
                &bidi_map,
                pane_x,
                row_y,
                glyph_wh,
                selection,
                logical_row,
                theme,
                &mut glyph_vertices,
            );
        }

        (bg_vertices, glyph_vertices)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_cached_glyphs(
        cached: &CachedGlyphs,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut cosmic_text::FontSystem,
        cells: &[Cell],
        bidi_map: &crate::term::bidi::BidiMap,
        pane_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        selection: Option<&Selection>,
        logical_row: usize,
        theme: &Theme,
        out: &mut Vec<GlyphVertex>,
    ) {
        let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();

        for (logical_col, cache_key, is_color) in cached.glyphs.iter() {
            let Some(meta) = atlas.get(queue, font_system, *cache_key) else {
                continue;
            };
            let abs_col = *logical_col;
            let visual_col = bidi_map.logical_to_visual_col(abs_col);
            let cell = cells.get(abs_col).copied().unwrap_or(Cell::BLANK);
            let cell_selected =
                selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
            let is_inverse = cell.flags & FLAG_INVERSE != 0;
            let mut base_fg =
                Self::resolve_color(theme, if is_inverse { cell.bg } else { cell.fg }, true);
            if cell.flags & FLAG_DIM != 0 {
                base_fg[3] = 0.5;
            }
            let mut fg = if cell_selected { sel_fg } else { base_fg };
            if !cell_selected && cell.flags & FLAG_DIM != 0 {
                fg[3] = 0.5;
            }
            let cell_x = pane_x + visual_col as f32 * glyph_wh.0;
            out.push(GlyphVertex {
                origin: [
                    (cell_x + meta.offset[0] as f32).round(),
                    (row_y + cached.baseline_y - meta.offset[1] as f32).round(),
                ],
                size: [meta.size[0] as f32, meta.size[1] as f32],
                uv: meta.uv,
                color: if *is_color {
                    [1.0, 1.0, 1.0, fg[3]]
                } else {
                    fg
                },
                flags: [if *is_color { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            });
        }
    }

    /// Hash the inputs that determine shaped glyphs for a row.
    fn row_cache_key(cells: &[Cell], extra_table: &[CellExtra], line_height: f32) -> u64 {
        let mut hasher = FxHasher::default();
        line_height.to_bits().hash(&mut hasher);
        for c in cells {
            c.ch.hash(&mut hasher);
            c.fg.hash(&mut hasher);
            c.bg.hash(&mut hasher);
            c.flags.hash(&mut hasher);
            if c.extra_index != 0
                && let Some(extra) = extra_table.get(c.extra_index as usize - 1)
            {
                for &sc in &extra.suffix[..extra.suffix_len as usize] {
                    sc.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    #[allow(clippy::too_many_arguments)]
    fn decorations(
        bg_vertices: &mut Vec<BgVertex>,
        glyph_vertices: &mut Vec<GlyphVertex>,
        cells: &[Cell],
        span_start: usize,
        bidi_map: &crate::term::bidi::BidiMap,
        pos: (f32, f32),
        glyph_wh: (f32, f32),
        color: [f32; 4],
    ) {
        let (pane_x, row_y) = pos;
        let row_y_rounded = row_y.round();
        for (i, cell) in cells.iter().enumerate() {
            if cell.ch == WIDE_CONT {
                continue;
            }
            let flags = cell.flags;
            let abs_col = span_start + i;
            let visual_col = bidi_map.logical_to_visual_col(abs_col);
            let x = (pane_x + visual_col as f32 * glyph_wh.0).round();
            let w = ((pane_x + (visual_col + 1) as f32 * glyph_wh.0).round() - x).max(1.0);

            if flags & FLAG_UNDERLINE != 0 {
                let t = (glyph_wh.1 * 0.08).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.85).round();
                bg_vertices.push(BgVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, t],
                    color,
                });
            }

            if flags & FLAG_STRIKETHROUGH != 0 {
                let t = (glyph_wh.1 * 0.08).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.45).round();
                bg_vertices.push(BgVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, t],
                    color,
                });
            }

            if flags & FLAG_DOUBLE_UNDERLINE != 0 {
                let t = (glyph_wh.1 * 0.06).round().max(1.0);
                let offset_y1 = (glyph_wh.1 * 0.88).round();
                let offset_y2 = (glyph_wh.1 * 0.78).round();
                bg_vertices.push(BgVertex {
                    origin: [x, row_y_rounded + offset_y1],
                    size: [w, t],
                    color,
                });
                bg_vertices.push(BgVertex {
                    origin: [x, row_y_rounded + offset_y2],
                    size: [w, t],
                    color,
                });
            }

            if flags & FLAG_CURLY_UNDERLINE != 0 {
                let h = (glyph_wh.1 * 0.25).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.65).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, h],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 2.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DOTTED_UNDERLINE != 0 {
                let h = (glyph_wh.1 * 0.12).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.88).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, h],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 3.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DASHED_UNDERLINE != 0 {
                let h = (glyph_wh.1 * 0.12).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.88).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, h],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 4.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_OVERLINED != 0 {
                let t = (glyph_wh.1 * 0.06).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.05).round();
                bg_vertices.push(BgVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, t],
                    color,
                });
            }

            if flags & FLAG_FRAMED != 0 {
                let t = (glyph_wh.1 * 0.06).round().max(1.0);
                let h = glyph_wh.1.round().max(1.0);
                bg_vertices.extend_from_slice(&[
                    BgVertex {
                        origin: [x, row_y_rounded],
                        size: [w, t],
                        color,
                    },
                    BgVertex {
                        origin: [x, row_y_rounded + h - t],
                        size: [w, t],
                        color,
                    },
                    BgVertex {
                        origin: [x, row_y_rounded],
                        size: [t, h],
                        color,
                    },
                    BgVertex {
                        origin: [x + w - t, row_y_rounded],
                        size: [t, h],
                        color,
                    },
                ]);
            }
        }
    }

    /// Returns true if the cell at the given screen row and column is selected.
    fn is_cell_selected(sel: &Selection, screen_row: usize, col: usize) -> bool {
        sel.contains(screen_row, col)
    }

    fn resolve_color(theme: &Theme, code: u32, is_fg: bool) -> [f32; 4] {
        if scrollback::color_is_default(code) {
            return if is_fg {
                (&theme.surface.primary.foreground).into()
            } else {
                (&theme.surface.primary.background).into()
            };
        }

        if scrollback::color_is_palette(code) {
            return theme
                .palettes
                .from_index(code - 1)
                .unwrap_or(&theme.surface.primary.foreground)
                .into();
        }

        Color::new(
            ((code >> 24) & 0xff) as u8,
            ((code >> 16) & 0xff) as u8,
            ((code >> 8) & 0xff) as u8,
            1.0,
        )
        .into()
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }
}
