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
        text::{Atlas, Glyph},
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

const ASCII_CACHE_START: usize = 0x20;
const ASCII_CACHE_CHARS: usize = 96; // 0x20..0x80
const ASCII_CACHE_LEN: usize = ASCII_CACHE_CHARS * 4;
const DECORATION_FLAGS: u16 = FLAG_UNDERLINE
    | FLAG_DOUBLE_UNDERLINE
    | FLAG_CURLY_UNDERLINE
    | FLAG_DOTTED_UNDERLINE
    | FLAG_DASHED_UNDERLINE
    | FLAG_STRIKETHROUGH
    | FLAG_OVERLINED
    | FLAG_FRAMED;

pub struct TermShaper {
    cache: LruCache<u64, CachedGlyphs>,
    /// Flat O(1) zero-hash glyph + atlas-metadata cache for printable ASCII
    /// × {normal, bold, italic, bold+italic}. Eliminates both HashMap lookups
    /// and `FontSystem` borrows on every ASCII cell!
    ascii_cache: [Option<CachedAscii>; ASCII_CACHE_LEN],
    /// Tracks `atlas.generation()` so `ascii_cache` invalidates if the atlas
    /// ever evicts an entry.
    atlas_gen: u64,
    /// Per-character glyph cache for non-ASCII simple LTR rows.
    cell_cache: LruCache<CellCacheKey, CachedCell>,
}

impl Default for TermShaper {
    fn default() -> Self {
        Self {
            cache: LruCache::new(NonZeroUsize::new(8192).unwrap()),
            ascii_cache: [None; ASCII_CACHE_LEN],
            atlas_gen: 0,
            cell_cache: LruCache::new(NonZeroUsize::new(8192).unwrap()),
        }
    }
}

#[derive(Clone, Copy)]
struct CachedAscii {
    glyph: Glyph,
    baseline_y: f32,
}

#[inline]
fn ascii_cache_index(ch: char, style_flags: u16) -> Option<usize> {
    let code = ch as u32;
    if !(0x20..0x80).contains(&code) {
        return None;
    }
    let style_idx = usize::from(style_flags & FLAG_BOLD != 0)
        | (usize::from(style_flags & FLAG_ITALIC != 0) << 1);
    Some((code as usize - ASCII_CACHE_START) * 4 + style_idx)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CellCacheKey {
    ch: char,
    flags: u16,
}

#[derive(Clone, Copy)]
struct CachedCell {
    cache_key: CacheKey,
    baseline_y: f32,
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
        logical_row: usize,
        bg_vertices: &mut Vec<BgVertex>,
        glyph_vertices: &mut Vec<GlyphVertex>,
    ) {
        self.shape_row_range(
            ctx,
            queue,
            atlas,
            cells,
            extra_table,
            pos,
            glyph_wh,
            selection,
            logical_row,
            None,
            bg_vertices,
            glyph_vertices,
        );
    }

    /// Shape a row (or a dirty column subrange `[col_start, col_end)` when
    /// `col_range` is `Some` and the row is pure LTR without combining suffixes).
    #[allow(clippy::too_many_arguments)]
    pub fn shape_row_range(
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
        col_range: Option<(usize, usize)>,
        bg_vertices: &mut Vec<BgVertex>,
        glyph_vertices: &mut Vec<GlyphVertex>,
    ) {
        let (pane_x, row_y) = pos;

        if self.atlas_gen != atlas.generation() {
            self.ascii_cache.fill(None);
            self.atlas_gen = atlas.generation();
        }

        let theme = ctx.config.theme(ctx.is_dark);
        let scaled_font_size = ctx.font_size * ctx.screen.scale_factor;
        if scaled_font_size <= 0.0
            || scaled_font_size.is_nan()
            || glyph_wh.0 <= 0.0
            || glyph_wh.0.is_nan()
            || glyph_wh.1 <= 0.0
            || glyph_wh.1.is_nan()
        {
            return;
        }
        let metrics = Metrics::new(scaled_font_size, glyph_wh.1);
        let total_cols = cells.len();
        if total_cols == 0 {
            return;
        }
        // Simple LTR rows (no RTL shaping, no combining suffixes) can use the
        // per-cell glyph cache instead of shaping the entire row. This makes
        // typing O(changed cells) rather than O(row width).
        let has_rtl = cells
            .iter()
            .any(|c| c.ch != WIDE_CONT && crate::term::scrollback::is_rtl_char(c.ch));
        let has_suffix = cells.iter().any(|c| {
            c.extra_index != 0
                && extra_table
                    .get(c.extra_index as usize - 1)
                    .is_some_and(|extra| extra.suffix_len > 0)
        });
        let fast_cells = !has_rtl && !has_suffix;

        // Compute the active column range. For pure-LTR partial-cell updates,
        // expand by 1 cell on each side (and never split a wide character) so
        // slight glyph overhangs and wide-char halves are cleanly repainted.
        let (range_start, end) = if fast_cells
            && let Some((raw_start, raw_end)) = col_range
            && !(raw_start == 0 && raw_end >= total_cols)
        {
            let mut s = raw_start.saturating_sub(1).min(total_cols);
            if s < total_cols && cells[s].ch == WIDE_CONT && s > 0 {
                s -= 1;
            }
            let mut e = raw_end.saturating_add(1).min(total_cols);
            if e < total_cols && cells[e].ch == WIDE_CONT {
                e = (e + 1).min(total_cols);
            }
            if s >= e {
                return;
            }
            (s, e)
        } else {
            (0, total_cols)
        };

        // Only build a per-row BiDi map when the row actually contains RTL characters;
        // pure LTR rows are identity-mapped with zero heap allocations.
        let bidi_map = if has_rtl {
            bidi::map_row(cells)
        } else {
            bidi::BidiMap {
                visual_to_logical: Vec::new(),
                logical_to_visual: Vec::new(),
                is_rtl: false,
            }
        };

        // Only hash/lookup the row shaping cache for complex (RTL/combining) rows;
        // fast LTR rows read directly from `ascii_cache`/`cell_cache` with zero row-cache churn.
        let row_key = if fast_cells {
            0
        } else {
            Self::row_cache_key(cells, extra_table, glyph_wh.1)
        };
        let cache_hit = !fast_cells && self.cache.contains(&row_key);

        // Accumulators for row-level rich-text shaping (only populated when !fast_cells).
        let mut global_text = String::new();
        let mut global_byte_to_logical: FxHashMap<usize, usize> = FxHashMap::default();
        let mut span_ranges: Vec<(usize, usize)> = Vec::new();
        let mut span_attrs_list: Vec<cosmic_text::Attrs<'_>> = Vec::new();
        let base_attrs = if !fast_cells {
            Some(ctx.config.terminal.font_family.attrs())
        } else {
            None
        };

        let mut col = range_start;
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
            // Skip scanning completely on pure-LTR rows (the 99.9% common case).
            let span_is_rtl = if has_rtl {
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
            } else {
                false
            };

            let bg_y = row_y.round();
            let bg_h = ((row_y + glyph_wh.1).round() - bg_y).max(1.0);
            // Determine whether the span occupies contiguous visual columns.
            // Pure-LTR rows are always contiguous (identity mapping).
            let mut contiguous = span_cells > 0;
            if has_rtl {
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

            if !cache_hit && !fast_cells {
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
                let base_ref = base_attrs.as_ref().expect("base_attrs initialized for non-fast path");
                let mut attrs = if span_is_rtl {
                    base_ref.clone().family(Family::Name(
                        ctx.config
                            .terminal
                            .font_family
                            .perso_arabic
                            .as_deref()
                            .unwrap_or("Vazir Code FD-WOL"),
                    ))
                } else {
                    base_ref.clone()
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

            if anchor.flags & DECORATION_FLAGS != 0 {
                Self::decorations(
                    bg_vertices,
                    glyph_vertices,
                    &cells[span_start..span_end],
                    span_start,
                    &bidi_map,
                    (pane_x, row_y),
                    glyph_wh,
                    base_fg,
                );
            }
        }

        // Row-level rich-text shaping (preserves joining across style boundaries).
        if cache_hit {
            let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();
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
                glyph_vertices,
            );
        } else if fast_cells {
            let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();
            let mut font_system: Option<std::cell::RefMut<'_, cosmic_text::FontSystem>> = None;
            let mut lazy_base_attrs: Option<cosmic_text::Attrs<'_>> = None;

            for (col, cell) in cells[range_start..end].iter().enumerate() {
                let col = range_start + col;
                if cell.ch == WIDE_CONT
                    || cell.ch == ' '
                    || cell.ch == '\0'
                    || cell.flags & FLAG_HIDDEN != 0
                {
                    continue;
                }
                let style_flags = cell.flags & (FLAG_BOLD | FLAG_ITALIC);
                let resolved: Option<(Glyph, f32)> =
                    if let Some(idx) = ascii_cache_index(cell.ch, style_flags) {
                        if let Some(hit) = self.ascii_cache[idx] {
                            Some((hit.glyph, hit.baseline_y))
                        } else {
                            let fs = font_system.get_or_insert_with(|| {
                                ctx.config.terminal.font_family.font_system().borrow_mut()
                            });
                            let attrs = lazy_base_attrs.get_or_insert_with(|| {
                                ctx.config.terminal.font_family.attrs()
                            });
                            if let Some(shaped) = Self::shape_cell(
                                fs,
                                metrics,
                                cell.ch,
                                style_flags,
                                attrs,
                                queue,
                                atlas,
                            ) && let Some(meta) = atlas.get(queue, fs, shaped.cache_key)
                            {
                                let entry = CachedAscii {
                                    glyph: meta,
                                    baseline_y: shaped.baseline_y,
                                };
                                self.ascii_cache[idx] = Some(entry);
                                self.atlas_gen = atlas.generation();
                                Some((meta, shaped.baseline_y))
                            } else {
                                None
                            }
                        }
                    } else {
                        let fs = font_system.get_or_insert_with(|| {
                            ctx.config.terminal.font_family.font_system().borrow_mut()
                        });
                        let key = CellCacheKey {
                            ch: cell.ch,
                            flags: style_flags,
                        };
                        let cached = if let Some(&c) = self.cell_cache.get(&key) {
                            Some(c)
                        } else {
                            let attrs = lazy_base_attrs.get_or_insert_with(|| {
                                ctx.config.terminal.font_family.attrs()
                            });
                            if let Some(c) = Self::shape_cell(
                                fs,
                                metrics,
                                cell.ch,
                                style_flags,
                                attrs,
                                queue,
                                atlas,
                            ) {
                                self.cell_cache.put(key, c);
                                Some(c)
                            } else {
                                None
                            }
                        };
                        cached.and_then(|c| {
                            atlas.get(queue, fs, c.cache_key).map(|m| (m, c.baseline_y))
                        })
                    };

                if let Some((meta, baseline_y)) = resolved {
                    let selected = selection
                        .is_some_and(|sel| Self::is_cell_selected(sel, logical_row, col));
                    let color = if selected {
                        sel_fg
                    } else {
                        let is_inverse = cell.flags & FLAG_INVERSE != 0;
                        let mut c = Self::resolve_color(
                            theme,
                            if is_inverse { cell.bg } else { cell.fg },
                            true,
                        );
                        if cell.flags & FLAG_DIM != 0 {
                            c[3] = 0.5;
                        }
                        c
                    };
                    let gx = (pane_x + col as f32 * glyph_wh.0 + meta.offset[0] as f32).round();
                    let gy = (row_y + baseline_y - meta.offset[1] as f32).round();
                    glyph_vertices.push(GlyphVertex {
                        origin: [gx, gy],
                        size: [meta.size[0] as f32, meta.size[1] as f32],
                        uv: meta.uv,
                        color,
                        flags: [if meta.is_color { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
                    });
                }
            }
        } else if !global_text.is_empty() {
            let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();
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
                glyph_vertices,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_cell(
        font_system: &mut cosmic_text::FontSystem,
        metrics: Metrics,
        ch: char,
        flags: u16,
        base_attrs: &cosmic_text::Attrs<'_>,
        queue: &Queue,
        atlas: &mut Atlas,
    ) -> Option<CachedCell> {
        let mut attrs = base_attrs.clone();
        if flags & FLAG_BOLD != 0 {
            attrs = attrs.weight(Weight::BOLD);
        } else if flags & FLAG_DIM != 0 {
            attrs = attrs.weight(Weight::THIN);
        }
        if flags & FLAG_ITALIC != 0 {
            attrs = attrs.style(Style::Italic);
        }

        let mut text = String::with_capacity(4);
        text.push(ch);
        let mut buf = Buffer::new(font_system, metrics);
        buf.set_text(&text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);

        let run = buf.layout_runs().next()?;
        let glyph = run.glyphs.first()?;
        if glyph.x.is_nan() || glyph.y.is_nan() || glyph.x.is_infinite() || glyph.y.is_infinite() {
            return None;
        }
        let phys = glyph.physical((0.0, 0.0), 1.0);
        let _meta = atlas.get(queue, font_system, phys.cache_key)?;
        Some(CachedCell {
            cache_key: phys.cache_key,
            baseline_y: run.line_y,
        })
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

    /// Hash the inputs that determine shaped glyphs for a row (color-independent).
    fn row_cache_key(cells: &[Cell], extra_table: &[CellExtra], line_height: f32) -> u64 {
        let mut hasher = FxHasher::default();
        line_height.to_bits().hash(&mut hasher);
        for c in cells {
            c.ch.hash(&mut hasher);
            (c.flags & (FLAG_BOLD | FLAG_ITALIC)).hash(&mut hasher);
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
            let cell_span = crate::term::scrollback::char_col_width(cell.ch);
            let x = (pane_x + visual_col as f32 * glyph_wh.0).round();
            let w =
                ((pane_x + (visual_col + cell_span) as f32 * glyph_wh.0).round() - x).max(1.0);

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
        self.ascii_cache.fill(None);
        self.cell_cache.clear();
    }

    /// Warm the per-cell glyph cache for printable ASCII in the common
    /// styles. This removes the first-use rasterization hitch when typing.
    pub fn prewarm_ascii(&mut self, ctx: &Context, queue: &Queue, atlas: &mut Atlas, glyph_h: f32) {
        let scaled = ctx.font_size * ctx.screen.scale_factor;
        if scaled <= 0.0 || glyph_h <= 0.0 {
            return;
        }
        let metrics = Metrics::new(scaled, glyph_h);
        let base_attrs = ctx.config.terminal.font_family.attrs();
        let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();

        for flags in [0, FLAG_BOLD, FLAG_ITALIC, FLAG_BOLD | FLAG_ITALIC] {
            for byte in 0x21u8..=0x7e {
                let ch = byte as char;
                let Some(idx) = ascii_cache_index(ch, flags) else {
                    continue;
                };
                if self.ascii_cache[idx].is_some() {
                    continue;
                }
                if let Some(cached) = Self::shape_cell(
                    &mut font_system,
                    metrics,
                    ch,
                    flags,
                    &base_attrs,
                    queue,
                    atlas,
                ) && let Some(meta) = atlas.get(queue, &mut font_system, cached.cache_key)
                {
                    self.ascii_cache[idx] = Some(CachedAscii {
                        glyph: meta,
                        baseline_y: cached.baseline_y,
                    });
                }
            }
        }
        self.atlas_gen = atlas.generation();
    }
}
