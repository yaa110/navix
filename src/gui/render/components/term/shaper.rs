use std::{
    hash::{Hash, Hasher},
    num::NonZeroUsize,
    sync::Arc,
};

use cosmic_text::{Buffer, CacheKey, CacheKeyFlags, Family, Font, Metrics, Shaping, Style, Weight};
use lru::LruCache;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHasher};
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
    cache: LruCache<u64, CachedGlyphs, FxBuildHasher>,
    /// Flat O(1) zero-hash glyph + atlas-metadata cache for printable ASCII
    /// × {normal, bold, italic, bold+italic}. Eliminates both HashMap lookups
    /// and `FontSystem` borrows on every ASCII cell!
    ascii_cache: [Option<CachedAscii>; ASCII_CACHE_LEN],
    /// Tracks `atlas.generation()` so `ascii_cache` invalidates if the atlas
    /// ever evicts an entry.
    atlas_gen: u64,
    /// Primary monospace font baseline (`run.line_y`) so fallback fonts (CJK,
    /// symbols) share the exact same vertical baseline as ASCII.
    primary_baseline_y: Option<f32>,
    /// Per-character resolved glyph cache for non-ASCII simple LTR rows.
    /// Stores `Option<CachedAscii>` so missing glyphs (`None`) are negatively
    /// cached and never re-trigger expensive system font fallback scans, while
    /// hits return `Glyph` directly without borrowing `FontSystem` or hashing
    /// `Atlas`.
    cell_cache: LruCache<CellCacheKey, Option<CachedAscii>, FxBuildHasher>,
    /// Atlas-eviction-proof L2 cache mapping `(ch, style_flags)` to the
    /// resolved `(CacheKey, baseline_y)`. Survives `atlas.generation()` bumps
    /// so atlas evictions only re-rasterize the glyph without re-running font
    /// fallback or HarfRust shaping.
    glyph_key_cache: LruCache<CellCacheKey, Option<CachedCell>, FxBuildHasher>,
    /// Per-style-bucket (`normal`, `bold`, `italic`, `bold+italic`) discovered
    /// fonts (primary at index 0, color fonts next, then monochrome fallbacks).
    /// Enables ~20ns direct `swash` CMAP lookups for single-codepoint cells
    /// without invoking `cosmic_text::Buffer::shape_until_scroll` / HarfRust
    /// `hb_ot_shape_plan_t::new`.
    fallback_fonts: [Vec<CachedFallbackFont>; 4],
    /// Tracks `scaled_font_size.to_bits()` so font size / DPI changes
    /// invalidate `glyph_key_cache` automatically.
    last_font_size_bits: u32,
}

impl Default for TermShaper {
    fn default() -> Self {
        Self {
            cache: LruCache::with_hasher(NonZeroUsize::new(8192).unwrap(), FxBuildHasher),
            ascii_cache: [None; ASCII_CACHE_LEN],
            atlas_gen: 0,
            primary_baseline_y: None,
            cell_cache: LruCache::with_hasher(NonZeroUsize::new(16384).unwrap(), FxBuildHasher),
            glyph_key_cache: LruCache::with_hasher(
                NonZeroUsize::new(65536).unwrap(),
                FxBuildHasher,
            ),
            fallback_fonts: std::array::from_fn(|_| Vec::new()),
            last_font_size_bits: 0,
        }
    }
}

struct CachedFallbackFont {
    font: Arc<Font>,
    weight: Weight,
    flags: CacheKeyFlags,
}

#[derive(Clone, Copy)]
struct CachedAscii {
    glyph: Glyph,
    baseline_y: f32,
}

#[inline]
fn style_bucket(style_flags: u16) -> usize {
    usize::from(style_flags & FLAG_BOLD != 0) | (usize::from(style_flags & FLAG_ITALIC != 0) << 1)
}

#[inline]
fn ascii_cache_index(ch: char, style_flags: u16) -> Option<usize> {
    let code = ch as u32;
    if !(0x20..0x80).contains(&code) {
        return None;
    }
    Some((code as usize - ASCII_CACHE_START) * 4 + style_bucket(style_flags))
}

#[inline]
fn is_ligature_punct(ch: char) -> bool {
    matches!(
        ch,
        '-' | '='
            | '!'
            | '<'
            | '>'
            | ':'
            | '/'
            | '*'
            | '|'
            | '&'
            | '+'
            | '~'
            | '.'
            | '?'
            | '#'
            | '^'
    )
}

/// Returns `true` when `cells` contains at least two adjacent ASCII ligature
/// punctuation characters with matching style flags (e.g. `->`, `=>`, `!=`,
/// `===`). Rows without adjacent operator pairs bypass HarfBuzz shaping and
/// stay on the O(1) `ascii_cache` fast path.
#[inline]
fn has_ligature_candidate(cells: &[Cell]) -> bool {
    let mut prev_punct = false;
    let mut prev_flags = 0u16;
    for cell in cells {
        if is_ligature_punct(cell.ch) {
            let sf = cell.flags & (FLAG_BOLD | FLAG_ITALIC);
            if prev_punct && sf == prev_flags {
                return true;
            }
            prev_punct = true;
            prev_flags = sf;
        } else {
            prev_punct = false;
        }
    }
    false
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

        self.sync_atlas_gen(atlas);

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
        let font_size_bits = scaled_font_size.to_bits();
        if self.last_font_size_bits != font_size_bits {
            self.glyph_key_cache.clear();
            self.last_font_size_bits = font_size_bits;
        }
        let metrics = Metrics::new(scaled_font_size, glyph_wh.1);
        let total_cols = cells.len();
        if total_cols == 0 {
            return;
        }
        // Simple LTR rows (no RTL shaping, no combining suffixes, no ligature
        // operator pairs) use the O(1) per-cell glyph cache instead of shaping
        // the entire row. This keeps typing O(changed cells).
        let has_rtl = cells
            .iter()
            .any(|c| c.ch != WIDE_CONT && crate::term::scrollback::is_rtl_char(c.ch));
        let has_suffix = cells.iter().any(|c| {
            c.extra_index != 0
                && extra_table
                    .get(c.extra_index as usize - 1)
                    .is_some_and(|extra| extra.suffix_len > 0)
        });
        let has_ligature = ctx.config.terminal.ligatures && has_ligature_candidate(cells);
        let fast_cells = !has_rtl && !has_suffix && !has_ligature;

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
        let mut decoration_spans: Vec<(usize, usize, [f32; 4])> = Vec::new();
        let base_attrs = if !fast_cells {
            Some(ctx.config.terminal.font_family.attrs())
        } else {
            None
        };

        let mut col = range_start;
        while col < end {
            // Skip the trailing half of a real wide char (painted with its
            // lead), but never an orphaned continuation: skipping it would
            // leave stale pixels from earlier frames un-erased.
            if col < total_cols && cells[col].ch == WIDE_CONT && !Self::is_orphan_cont(cells, col) {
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

            let is_hidden = anchor.flags & FLAG_HIDDEN != 0;

            let (base_fg, base_bg) = Self::resolve_cell_colors(theme, anchor);
            let sel_bg: [f32; 4] = (&theme.surface.selection.background).into();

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

                // Pick the right font family per script sub-run so Persian/Arabic
                // glyphs ALWAYS use the configured perso-arabic font (Vazir Code
                // by default), even inside mixed Latin+Persian lines like
                // `echo "سلام"` where Latin characters outnumber RTL characters.
                let base_ref = base_attrs
                    .as_ref()
                    .expect("base_attrs initialized for non-fast path");
                let mut latin_attrs = base_ref.clone();
                if anchor.flags & FLAG_BOLD != 0 {
                    latin_attrs = latin_attrs.weight(Weight::BOLD);
                } else if anchor.flags & FLAG_DIM != 0 {
                    latin_attrs = latin_attrs.weight(Weight::THIN);
                }
                if anchor.flags & FLAG_ITALIC != 0 {
                    latin_attrs = latin_attrs.style(Style::Italic);
                }

                // Collect this span for row-level rich-text shaping.
                let span_start_byte = global_text.len();
                global_text.push_str(&text);
                let span_end_byte = global_text.len();

                if text.chars().any(is_perso_arabic_char) {
                    let fa_family = ctx
                        .config
                        .terminal
                        .font_family
                        .perso_arabic
                        .as_deref()
                        .unwrap_or("Vazir Code FD-WOL");
                    let fa_attrs = latin_attrs.clone().family(Family::Name(fa_family));

                    let mut run_start = 0usize;
                    let mut run_is_fa: Option<bool> = None;
                    for (byte_idx, ch) in text.char_indices() {
                        let ch_is_fa = if is_perso_arabic_char(ch) {
                            true
                        } else if matches!(ch, '\u{200C}' | '\u{200D}') {
                            // Keep ZWNJ/ZWJ in the active Persian/Arabic run so
                            // half-space words like "می‌خواهم" shape with Vazir.
                            run_is_fa.unwrap_or(false)
                        } else {
                            false
                        };
                        match run_is_fa {
                            None => {
                                run_start = byte_idx;
                                run_is_fa = Some(ch_is_fa);
                            },
                            Some(cur) if cur != ch_is_fa => {
                                span_ranges.push((
                                    span_start_byte + run_start,
                                    span_start_byte + byte_idx,
                                ));
                                span_attrs_list.push(if cur {
                                    fa_attrs.clone()
                                } else {
                                    latin_attrs.clone()
                                });
                                run_start = byte_idx;
                                run_is_fa = Some(ch_is_fa);
                            },
                            _ => {},
                        }
                    }
                    if let Some(cur) = run_is_fa {
                        span_ranges.push((span_start_byte + run_start, span_end_byte));
                        span_attrs_list.push(if cur { fa_attrs } else { latin_attrs });
                    }
                } else {
                    span_ranges.push((span_start_byte, span_end_byte));
                    span_attrs_list.push(latin_attrs);
                }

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
                decoration_spans.push((span_start, span_end, base_fg));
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
                ctx.screen.scale_factor,
                self.primary_baseline_y,
                selection,
                logical_row,
                theme,
                bg_vertices,
                glyph_vertices,
            );
        } else if fast_cells {
            let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();
            let mut font_system: Option<std::cell::RefMut<'_, cosmic_text::FontSystem>> = None;
            let mut lazy_base_attrs: Option<cosmic_text::Attrs<'_>> = None;
            let primary_baseline = self.primary_baseline_y;

            for (col, cell) in cells[range_start..end].iter().enumerate() {
                let col = range_start + col;
                if cell.ch == WIDE_CONT
                    || cell.ch == ' '
                    || cell.ch == '\0'
                    || cell.flags & FLAG_HIDDEN != 0
                {
                    continue;
                }
                let selected =
                    selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, col));
                let fg_color = if selected {
                    sel_fg
                } else {
                    Self::resolve_cell_colors(theme, cell).0
                };
                let cell_x = pane_x + col as f32 * glyph_wh.0;

                // Render standard box-drawing characters geometrically so they
                // align cleanly to exact cell bounds with zero row bleed.
                if Self::draw_box_char(
                    cell.ch,
                    cell_x,
                    row_y,
                    glyph_wh,
                    ctx.screen.scale_factor,
                    fg_color,
                    bg_vertices,
                ) {
                    continue;
                }

                let style_flags = cell.flags & (FLAG_BOLD | FLAG_ITALIC);
                let resolved: Option<(Glyph, f32)> = if let Some(idx) =
                    ascii_cache_index(cell.ch, style_flags)
                {
                    if let Some(hit) = self.ascii_cache[idx] {
                        Some((hit.glyph, hit.baseline_y))
                    } else {
                        let fs = font_system.get_or_insert_with(|| {
                            ctx.config.terminal.font_family.font_system().borrow_mut()
                        });
                        let attrs = lazy_base_attrs
                            .get_or_insert_with(|| ctx.config.terminal.font_family.attrs());
                        if let Some(shaped) =
                            Self::shape_cell(fs, metrics, cell.ch, style_flags, attrs, queue, atlas)
                            && let Some(meta) = atlas.get(queue, fs, shaped.cache_key)
                        {
                            let entry = CachedAscii {
                                glyph: meta,
                                baseline_y: shaped.baseline_y,
                            };
                            self.sync_atlas_gen(atlas);
                            self.ascii_cache[idx] = Some(entry);
                            if self.primary_baseline_y.is_none() {
                                self.primary_baseline_y = Some(shaped.baseline_y);
                            }
                            Some((meta, shaped.baseline_y))
                        } else {
                            None
                        }
                    }
                } else {
                    let key = CellCacheKey {
                        ch: cell.ch,
                        flags: style_flags,
                    };
                    if let Some(&hit) = self.cell_cache.get(&key) {
                        hit.map(|h| (h.glyph, primary_baseline.unwrap_or(h.baseline_y)))
                    } else {
                        let fs = font_system.get_or_insert_with(|| {
                            ctx.config.terminal.font_family.font_system().borrow_mut()
                        });
                        let attrs = lazy_base_attrs
                            .get_or_insert_with(|| ctx.config.terminal.font_family.attrs());
                        let entry = self.resolve_cell_direct(
                            fs,
                            metrics,
                            cell.ch,
                            style_flags,
                            attrs,
                            queue,
                            atlas,
                        );
                        self.sync_atlas_gen(atlas);
                        // Cache BOTH hits and misses (`None`) so unsupported codepoints
                        // never re-scan all installed system fonts on future frames.
                        self.cell_cache.put(key, entry);
                        entry.map(|h| (h.glyph, primary_baseline.unwrap_or(h.baseline_y)))
                    }
                };

                if let Some((meta, baseline_y)) = resolved {
                    let is_wide = cells.get(col + 1).is_some_and(|next| next.ch == WIDE_CONT);
                    Self::emit_glyph_quad(
                        meta,
                        baseline_y,
                        cell_x,
                        row_y,
                        glyph_wh,
                        is_wide,
                        fg_color,
                        glyph_vertices,
                    );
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
            for (logical_col, key, is_color) in glyphs.iter_mut() {
                if let Some(meta) = atlas.get(queue, &mut font_system, *key) {
                    *is_color = meta.is_color;
                    if let Some(cell) = cells.get(*logical_col)
                        && cell.flags & FLAG_DIM == 0
                    {
                        let style_flags = cell.flags & (FLAG_BOLD | FLAG_ITALIC);
                        self.record_fallback_font(
                            style_bucket(style_flags),
                            &mut font_system,
                            *key,
                            meta.is_color,
                        );
                    }
                }
            }
            self.sync_atlas_gen(atlas);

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
                ctx.screen.scale_factor,
                self.primary_baseline_y,
                selection,
                logical_row,
                theme,
                bg_vertices,
                glyph_vertices,
            );
        }

        // Emit text decorations (underline, strikethrough, curly/dotted/dashed,
        // overline, framed) AFTER glyphs so strikethrough draws cleanly on top
        // of characters and underline colors from SGR 58 are respected.
        for (span_start, span_end, base_fg) in decoration_spans {
            Self::decorations(
                bg_vertices,
                glyph_vertices,
                &cells[span_start..span_end],
                extra_table,
                theme,
                span_start,
                &bidi_map,
                selection,
                logical_row,
                (pane_x, row_y),
                glyph_wh,
                base_fg,
            );
        }
    }

    #[inline]
    fn sync_atlas_gen(&mut self, atlas: &Atlas) {
        let current_gen = atlas.generation();
        if self.atlas_gen != current_gen {
            self.ascii_cache.fill(None);
            self.cell_cache.clear();
            self.atlas_gen = current_gen;
        }
    }

    /// True when `cells[col]` is a `WIDE_CONT` with no wide lead before it.
    fn is_orphan_cont(cells: &[Cell], col: usize) -> bool {
        if col == 0 {
            return true;
        }
        let prev = &cells[col - 1];
        prev.ch == WIDE_CONT
            || (prev.extra_index == 0 && crate::term::scrollback::char_col_width(prev.ch) != 2)
    }

    fn record_fallback_font(
        &mut self,
        style_idx: usize,
        font_system: &mut cosmic_text::FontSystem,
        cache_key: CacheKey,
        is_color: bool,
    ) {
        const MAX_FALLBACK_FONTS: usize = 64;
        let list = &mut self.fallback_fonts[style_idx];
        if list.len() >= MAX_FALLBACK_FONTS || list.iter().any(|f| f.font.id() == cache_key.font_id)
        {
            return;
        }
        let Some(font) = font_system.get_font(cache_key.font_id, cache_key.font_weight) else {
            return;
        };
        let entry = CachedFallbackFont {
            font,
            weight: cache_key.font_weight,
            flags: cache_key.flags,
        };
        if list.is_empty() {
            list.push(entry);
        } else if is_color {
            // Keep color emoji fonts immediately after the primary font,
            // matching `cosmic_text`'s `FontMatchKey` priority.
            list.insert(1, entry);
        } else {
            list.push(entry);
        }
    }

    /// Resolves a single standalone codepoint (no RTL, combining marks, or
    /// ligatures) using:
    /// 1. L2 `glyph_key_cache` (survives atlas eviction — zero shaping).
    /// 2. Direct `swash` CMAP lookup across already-discovered primary & fallback fonts (~20ns,
    ///    zero HarfRust `hb_ot_shape_plan_t::new`).
    /// 3. `Self::shape_cell` discovery fallback (only on first encounter of a new fallback font or
    ///    unsupported codepoint).
    #[allow(clippy::too_many_arguments)]
    fn resolve_cell_direct(
        &mut self,
        font_system: &mut cosmic_text::FontSystem,
        metrics: Metrics,
        ch: char,
        style_flags: u16,
        base_attrs: &cosmic_text::Attrs<'_>,
        queue: &Queue,
        atlas: &mut Atlas,
    ) -> Option<CachedAscii> {
        let key = CellCacheKey {
            ch,
            flags: style_flags,
        };

        // L2: atlas-eviction-proof CacheKey cache.
        if let Some(&cached_opt) = self.glyph_key_cache.get(&key) {
            return cached_opt.and_then(|cached| {
                atlas
                    .get(queue, font_system, cached.cache_key)
                    .map(|meta| CachedAscii {
                        glyph: meta,
                        baseline_y: cached.baseline_y,
                    })
            });
        }

        // L3: direct CMAP lookup on primary + already-discovered fallback fonts.
        let style_idx = style_bucket(style_flags);
        if let Some(baseline_y) = self.primary_baseline_y {
            let mut matched: Option<CacheKey> = None;
            for entry in &self.fallback_fonts[style_idx] {
                let gid = entry.font.as_swash().charmap().map(ch);
                if gid != 0 {
                    let (ck, _, _) = CacheKey::new(
                        entry.font.id(),
                        gid,
                        metrics.font_size,
                        (0.0, 0.0),
                        entry.weight,
                        entry.flags,
                    );
                    matched = Some(ck);
                    break;
                }
            }
            if let Some(cache_key) = matched {
                if let Some(meta) = atlas.get(queue, font_system, cache_key) {
                    self.glyph_key_cache.put(
                        key,
                        Some(CachedCell {
                            cache_key,
                            baseline_y,
                        }),
                    );
                    return Some(CachedAscii {
                        glyph: meta,
                        baseline_y,
                    });
                }
                // Whitespace/control chars mapped to an empty glyph need no
                // HarfRust fallback scan; printable chars still fall through to
                // L4 in case another fallback font provides a visible glyph.
                if ch.is_whitespace() || ch.is_control() {
                    self.glyph_key_cache.put(key, None);
                    return None;
                }
            }
        }

        // L4: discover fallback font via cosmic_text once, then cache it.
        let shaped = Self::shape_cell(
            font_system,
            metrics,
            ch,
            style_flags,
            base_attrs,
            queue,
            atlas,
        );
        if let Some(shaped) = shaped {
            self.glyph_key_cache.put(key, Some(shaped));
            if let Some(meta) = atlas.get(queue, font_system, shaped.cache_key) {
                self.record_fallback_font(style_idx, font_system, shaped.cache_key, meta.is_color);
                Some(CachedAscii {
                    glyph: meta,
                    baseline_y: shaped.baseline_y,
                })
            } else {
                None
            }
        } else {
            self.glyph_key_cache.put(key, None);
            None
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

    /// Emit a single glyph quad aligned to the terminal cell grid:
    /// - Color emoji bitmaps: aspect-ratio-preserved fit centered inside the 1- or 2-cell box with
    ///   1px inner margin so borders are never clipped.
    /// - Wide non-color glyphs (CJK): centered horizontally inside `2 * cell_w` (scaled down only
    ///   if oversized) and clamped vertically to the row.
    /// - Narrow non-color glyphs (ASCII/Latin): positioned on the baseline.
    #[allow(clippy::too_many_arguments)]
    fn emit_glyph_quad(
        meta: Glyph,
        baseline_y: f32,
        cell_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        is_wide: bool,
        fg_color: [f32; 4],
        out: &mut Vec<GlyphVertex>,
    ) {
        let src_w = meta.size[0] as f32;
        let src_h = meta.size[1] as f32;
        if src_w <= 0.0 || src_h <= 0.0 {
            return;
        }
        let box_w = if is_wide {
            glyph_wh.0 * 2.0
        } else {
            glyph_wh.0
        };
        let box_h = glyph_wh.1;

        if meta.is_color {
            // Color emoji bitmaps are pre-resized by Lanczos-3 in `Atlas::insert`
            // to the exact physical font size. Draw 1:1 with zero GPU resampling
            // whenever they fit inside the cell box; only scale down if line_height
            // is unusually tight.
            let max_w = (box_w - 2.0).max(1.0);
            let max_h = (box_h - 2.0).max(1.0);
            let (draw_w, draw_h) = if src_w <= max_w && src_h <= max_h {
                (src_w, src_h)
            } else {
                let scale = (max_w / src_w).min(max_h / src_h);
                (
                    (src_w * scale).round().max(1.0),
                    (src_h * scale).round().max(1.0),
                )
            };
            let gx = (cell_x + (box_w - draw_w) * 0.5).round();
            let gy = (row_y + (box_h - draw_h) * 0.5).round();
            out.push(GlyphVertex {
                origin: [gx, gy],
                size: [draw_w, draw_h],
                uv: meta.uv,
                color: [1.0, 1.0, 1.0, fg_color[3]],
                flags: [1.0, 0.0, 0.0, 0.0],
            });
            return;
        }

        if is_wide {
            let v_pad = (box_h * 0.10).round().max(2.0);
            let avail_h = (box_h - v_pad * 2.0).max(1.0);
            let scale = (box_w / src_w).min(avail_h / src_h).min(1.0);
            let draw_w = (src_w * scale).round().max(1.0);
            let draw_h = (src_h * scale).round().max(1.0);
            let gx = (cell_x + (box_w - draw_w) * 0.5).round();
            let raw_gy = (row_y + baseline_y - meta.offset[1] as f32 * scale).round();
            let min_gy = (row_y + v_pad).round();
            let max_gy = (row_y + box_h - v_pad - draw_h).round().max(min_gy);
            let gy = raw_gy.clamp(min_gy, max_gy);
            out.push(GlyphVertex {
                origin: [gx, gy],
                size: [draw_w, draw_h],
                uv: meta.uv,
                color: fg_color,
                flags: [0.0, 0.0, 0.0, 0.0],
            });
            return;
        }

        let gx = (cell_x + meta.offset[0] as f32).round();
        let raw_gy = (row_y + baseline_y - meta.offset[1] as f32).round();
        // Keep tall narrow glyphs (e.g. `|`) strictly inside their row so they
        // never bleed upward into box-drawing stems on the row above.
        let min_gy = row_y.round();
        let max_gy = (row_y + box_h - src_h).round().max(min_gy);
        let gy = raw_gy.clamp(min_gy, max_gy);
        out.push(GlyphVertex {
            origin: [gx, gy],
            size: [src_w, src_h],
            uv: meta.uv,
            color: fg_color,
            flags: [0.0, 0.0, 0.0, 0.0],
        });
    }

    /// Draw standard Unicode box-drawing characters (`U+2500..=U+257F`) as
    /// pixel-exact geometric quads strictly inside `[cell_x, cell_x + cell_w] ×
    /// [row_y, row_y + cell_h]` so lines connect seamlessly across cells and
    /// never bleed into adjacent rows.
    fn draw_box_char(
        ch: char,
        cell_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        scale_factor: f32,
        color: [f32; 4],
        bg_vertices: &mut Vec<BgVertex>,
    ) -> bool {
        // Segment weights: 0 = none, 1 = light, 2 = heavy, 3 = double.
        // Order: (left, right, up, down)
        let (l, r, u, d): (u8, u8, u8, u8) = match ch {
            '─' => (1, 1, 0, 0),
            '━' => (2, 2, 0, 0),
            '│' => (0, 0, 1, 1),
            '┃' => (0, 0, 2, 2),
            '┌' | '╭' => (0, 1, 0, 1),
            '┍' => (0, 2, 0, 1),
            '┎' => (0, 1, 0, 2),
            '┏' => (0, 2, 0, 2),
            '┐' | '╮' => (1, 0, 0, 1),
            '┑' => (2, 0, 0, 1),
            '┒' => (1, 0, 0, 2),
            '┓' => (2, 0, 0, 2),
            '└' | '╰' => (0, 1, 1, 0),
            '┕' => (0, 2, 1, 0),
            '┖' => (0, 1, 2, 0),
            '┗' => (0, 2, 2, 0),
            '┘' | '╯' => (1, 0, 1, 0),
            '┙' => (2, 0, 1, 0),
            '┚' => (1, 0, 2, 0),
            '┛' => (2, 0, 2, 0),
            '├' => (0, 1, 1, 1),
            '┝' => (0, 2, 1, 1),
            '┞' => (0, 1, 2, 1),
            '┟' => (0, 1, 1, 2),
            '┠' => (0, 1, 2, 2),
            '┡' => (0, 2, 2, 1),
            '┢' => (0, 2, 1, 2),
            '┣' => (0, 2, 2, 2),
            '┤' => (1, 0, 1, 1),
            '┥' => (2, 0, 1, 1),
            '┦' => (1, 0, 2, 1),
            '┧' => (1, 0, 1, 2),
            '┨' => (1, 0, 2, 2),
            '┩' => (2, 0, 2, 1),
            '┪' => (2, 0, 1, 2),
            '┫' => (2, 0, 2, 2),
            '┬' => (1, 1, 0, 1),
            '┭' => (2, 1, 0, 1),
            '┮' => (1, 2, 0, 1),
            '┯' => (2, 2, 0, 1),
            '┰' => (1, 1, 0, 2),
            '┱' => (2, 1, 0, 2),
            '┲' => (1, 2, 0, 2),
            '┳' => (2, 2, 0, 2),
            '┴' => (1, 1, 1, 0),
            '┵' => (2, 1, 1, 0),
            '┶' => (1, 2, 1, 0),
            '┷' => (2, 2, 1, 0),
            '┸' => (1, 1, 2, 0),
            '┹' => (2, 1, 2, 0),
            '┺' => (1, 2, 2, 0),
            '┻' => (2, 2, 2, 0),
            '┼' => (1, 1, 1, 1),
            '╋' => (2, 2, 2, 2),
            '═' => (3, 3, 0, 0),
            '║' => (0, 0, 3, 3),
            '╔' => (0, 3, 0, 3),
            '╗' => (3, 0, 0, 3),
            '╚' => (0, 3, 3, 0),
            '╝' => (3, 0, 3, 0),
            '╠' => (0, 3, 3, 3),
            '╣' => (3, 0, 3, 3),
            '╦' => (3, 3, 0, 3),
            '╩' => (3, 3, 3, 0),
            '╬' => (3, 3, 3, 3),
            '╴' => (1, 0, 0, 0),
            '╵' => (0, 0, 1, 0),
            '╶' => (0, 1, 0, 0),
            '╷' => (0, 0, 0, 1),
            '╸' => (2, 0, 0, 0),
            '╹' => (0, 0, 2, 0),
            '╺' => (0, 2, 0, 0),
            '╻' => (0, 0, 0, 2),
            _ => return false,
        };

        let x0 = cell_x.round();
        let x1 = (cell_x + glyph_wh.0).round();
        let y0 = row_y.round();
        let y1 = (row_y + glyph_wh.1).round();
        let light = scale_factor.round().max(1.0);
        let heavy = (light * 2.0).round();
        let cx = ((x0 + x1 - light) * 0.5).round();
        let cy = (y0 + (glyph_wh.1 * 0.48).round()).min(y1 - light);

        let mut push_rect = |rx0: f32, ry0: f32, rx1: f32, ry1: f32| {
            let w = (rx1 - rx0).max(0.0);
            let h = (ry1 - ry0).max(0.0);
            if w > 0.0 && h > 0.0 {
                bg_vertices.push(BgVertex {
                    origin: [rx0, ry0],
                    size: [w, h],
                    color,
                });
            }
        };

        let thick = |w: u8| if w == 2 { heavy } else { light };
        let gap = (light * 2.0).round();

        // Horizontal segments
        if l == 3 || r == 3 {
            let top_y = (cy - gap * 0.5).round();
            let bot_y = (top_y + gap).round();
            let start = if l == 3 { x0 } else { cx };
            let end = if r == 3 { x1 } else { cx + light };
            push_rect(start, top_y, end, top_y + light);
            push_rect(start, bot_y, end, bot_y + light);
        } else {
            if l > 0 {
                let t = thick(l);
                let y = (cy - (t - light) * 0.5).round();
                let end = cx + thick(u.max(d).max(1));
                push_rect(x0, y, end.min(x1), y + t);
            }
            if r > 0 {
                let t = thick(r);
                let y = (cy - (t - light) * 0.5).round();
                push_rect(cx, y, x1, y + t);
            }
        }

        // Vertical segments
        if u == 3 || d == 3 {
            let left_x = (cx - gap * 0.5).round();
            let right_x = (left_x + gap).round();
            let start = if u == 3 { y0 } else { cy };
            let end = if d == 3 { y1 } else { cy + light };
            push_rect(left_x, start, left_x + light, end);
            push_rect(right_x, start, right_x + light, end);
        } else {
            if u > 0 {
                let t = thick(u);
                let x = (cx - (t - light) * 0.5).round();
                let end = cy + thick(l.max(r).max(1));
                push_rect(x, y0, x + t, end.min(y1));
            }
            if d > 0 {
                let t = thick(d);
                let x = (cx - (t - light) * 0.5).round();
                push_rect(x, cy, x + t, y1);
            }
        }

        true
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
        scale_factor: f32,
        primary_baseline_y: Option<f32>,
        selection: Option<&Selection>,
        logical_row: usize,
        theme: &Theme,
        bg_vertices: &mut Vec<BgVertex>,
        out: &mut Vec<GlyphVertex>,
    ) {
        let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();
        let baseline_y = primary_baseline_y.unwrap_or(cached.baseline_y);

        for (logical_col, cache_key, _is_color) in cached.glyphs.iter() {
            let abs_col = *logical_col;
            let visual_col = bidi_map.logical_to_visual_col(abs_col);
            let cell = cells.get(abs_col).copied().unwrap_or(Cell::BLANK);
            let cell_selected =
                selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
            let (base_fg, _) = Self::resolve_cell_colors(theme, &cell);
            let fg = if cell_selected { sel_fg } else { base_fg };
            let cell_x = pane_x + visual_col as f32 * glyph_wh.0;

            if Self::draw_box_char(
                cell.ch,
                cell_x,
                row_y,
                glyph_wh,
                scale_factor,
                fg,
                bg_vertices,
            ) {
                continue;
            }

            let Some(meta) = atlas.get(queue, font_system, *cache_key) else {
                continue;
            };
            let is_wide = cells
                .get(abs_col + 1)
                .is_some_and(|next| next.ch == WIDE_CONT);
            Self::emit_glyph_quad(meta, baseline_y, cell_x, row_y, glyph_wh, is_wide, fg, out);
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
        extra_table: &[CellExtra],
        theme: &Theme,
        span_start: usize,
        bidi_map: &crate::term::bidi::BidiMap,
        selection: Option<&Selection>,
        logical_row: usize,
        pos: (f32, f32),
        glyph_wh: (f32, f32),
        base_color: [f32; 4],
    ) {
        let (pane_x, row_y) = pos;
        let row_y_rounded = row_y.round();
        let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();
        for (i, cell) in cells.iter().enumerate() {
            if cell.ch == WIDE_CONT {
                continue;
            }
            let flags = cell.flags;
            let abs_col = span_start + i;
            let visual_col = bidi_map.logical_to_visual_col(abs_col);
            let cell_span = if cells.get(i + 1).is_some_and(|next| next.ch == WIDE_CONT) {
                2
            } else {
                crate::term::scrollback::char_col_width(cell.ch)
            };
            let x = (pane_x + visual_col as f32 * glyph_wh.0).round();
            let w = ((pane_x + (visual_col + cell_span) as f32 * glyph_wh.0).round() - x).max(1.0);
            let selected =
                selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
            let color = if selected { sel_fg } else { base_color };

            let ul_color = Cell::extra(extra_table, cell)
                .filter(|ex| ex.underline_color != 0)
                .map(|ex| Self::resolve_color(theme, ex.underline_color, true))
                .unwrap_or(color);

            if flags & FLAG_UNDERLINE != 0 {
                let t = (glyph_wh.1 * 0.08).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.85).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, t],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_STRIKETHROUGH != 0 {
                let t = (glyph_wh.1 * 0.08).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.54).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, t],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DOUBLE_UNDERLINE != 0 {
                let t = (glyph_wh.1 * 0.06).round().max(1.0);
                let offset_y1 = (glyph_wh.1 * 0.88).round();
                let offset_y2 = (glyph_wh.1 * 0.78).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y1],
                    size: [w, t],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y2],
                    size: [w, t],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_CURLY_UNDERLINE != 0 {
                let h = (glyph_wh.1 * 0.25).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.65).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, h],
                    uv: [0.0; 4],
                    color: ul_color,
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
                    color: ul_color,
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
                    color: ul_color,
                    flags: [0.0, 4.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_OVERLINED != 0 {
                let t = (glyph_wh.1 * 0.06).round().max(1.0);
                let offset_y = (glyph_wh.1 * 0.05).round();
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + offset_y],
                    size: [w, t],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 1.0, 0.0, 0.0],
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

    /// Resolves `(fg, bg)` for a cell, resolving default foreground/background
    /// against `theme` *before* applying `FLAG_INVERSE` (SGR 7) so reversing a
    /// cell with default colors genuinely swaps the theme's light foreground
    /// and dark background instead of resolving `0` back to the unswapped side.
    fn resolve_cell_colors(theme: &Theme, cell: &Cell) -> ([f32; 4], [f32; 4]) {
        let raw_fg = Self::resolve_color(theme, cell.fg, true);
        let raw_bg = Self::resolve_color(theme, cell.bg, false);
        let (mut fg, bg) = if cell.flags & FLAG_INVERSE != 0 {
            (raw_bg, raw_fg)
        } else {
            (raw_fg, raw_bg)
        };
        if cell.flags & FLAG_DIM != 0 {
            fg[3] = 0.5;
        }
        (fg, bg)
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
        self.primary_baseline_y = None;
        self.cell_cache.clear();
        self.glyph_key_cache.clear();
        for list in &mut self.fallback_fonts {
            list.clear();
        }
        self.last_font_size_bits = 0;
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
            let style_idx = style_bucket(flags);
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
                    if flags == 0 && ch == 'M' {
                        self.primary_baseline_y = Some(cached.baseline_y);
                    }
                    if self.fallback_fonts[style_idx].is_empty() {
                        self.record_fallback_font(
                            style_idx,
                            &mut font_system,
                            cached.cache_key,
                            meta.is_color,
                        );
                    }
                    self.ascii_cache[idx] = Some(CachedAscii {
                        glyph: meta,
                        baseline_y: cached.baseline_y,
                    });
                }
            }
        }
        self.last_font_size_bits = scaled.to_bits();
        self.atlas_gen = atlas.generation();
    }
}

/// Returns `true` for Persian and Arabic script characters (letters, marks,
/// Persian/Arabic digits, punctuation, presentation forms) so they always shape
/// with the configured `perso_arabic` font (`Vazir Code FD-WOL` by default).
#[inline]
fn is_perso_arabic_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x0870..=0x089F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr7_inverse_swaps_resolved_default_fg_and_bg() {
        let theme = Theme::default_dark();
        let expected_fg: [f32; 4] = (&theme.surface.primary.foreground).into();
        let expected_bg: [f32; 4] = (&theme.surface.primary.background).into();
        assert_ne!(
            expected_fg, expected_bg,
            "default theme fg and bg must differ"
        );

        // Normal cell with default fg (0) and default bg (0).
        let normal = Cell::BLANK;
        assert_eq!(
            TermShaper::resolve_cell_colors(&theme, &normal),
            (expected_fg, expected_bg)
        );

        // SGR 7 inverse on default fg + default bg: background must become the
        // resolved light foreground color, and foreground the dark background.
        let inverted = Cell {
            ch: ' ',
            fg: 0,
            bg: 0,
            flags: FLAG_INVERSE,
            extra_index: 0,
        };
        let (inv_fg, inv_bg) = TermShaper::resolve_cell_colors(&theme, &inverted);
        assert_eq!(inv_bg, expected_fg);
        assert_eq!(inv_fg, expected_bg);

        // SGR 7 inverse on default fg + explicit input-box bg (e.g. Gemini CLI):
        // background must still be the resolved light foreground, not dark primary bg.
        let input_bar_bg = scrollback::encode_rgb(40, 44, 52);
        let input_cursor = Cell {
            ch: ' ',
            fg: 0,
            bg: input_bar_bg,
            flags: FLAG_INVERSE,
            extra_index: 0,
        };
        let (cur_fg, cur_bg) = TermShaper::resolve_cell_colors(&theme, &input_cursor);
        let expected_input_bg: [f32; 4] = Color::new(40, 44, 52, 1.0).into();
        assert_eq!(cur_bg, expected_fg);
        assert_eq!(cur_fg, expected_input_bg);
    }

    #[test]
    fn sgr7_27_and_0_do_not_leak_inverse_into_adjacent_cells() {
        use navix_vte::parser::ParserState;

        use crate::term::{TerminalGrid, vte::handler::TermHandler};

        let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let p = ParserState::default();
        let _ = navix_vte::parse(&p, b"A\x1b[7m \x1b[27mB\x1b[7m \x1b[0mC", &mut handler);

        let mut row = vec![Cell::BLANK; 20];
        handler.grid.scrollback().read_row(0, &mut row);
        assert_eq!(row[0].flags & FLAG_INVERSE, 0);
        assert_ne!(row[1].flags & FLAG_INVERSE, 0);
        assert_eq!(row[2].flags & FLAG_INVERSE, 0);
        assert_ne!(row[3].flags & FLAG_INVERSE, 0);
        assert_eq!(row[4].flags & FLAG_INVERSE, 0);
    }
}
