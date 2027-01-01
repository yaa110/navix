#[cfg(test)]
use std::cmp::Ordering;
use std::{
    array,
    cell::RefMut,
    hash::{Hash, Hasher},
    iter,
    num::NonZeroUsize,
    slice,
    sync::Arc,
};

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Family, Font, FontSystem, Metrics, Shaping, Style,
    Weight,
    fontdb::{self, ID as FontId, Query},
    harfrust,
};
use lru::LruCache;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};
use tracing::{debug, warn};
use wgpu::Queue;

use super::dirty::row_has_rtl_overhang;
#[cfg(test)]
use crate::gui::render::components::term::blocks;
use crate::{
    color::Color,
    gui::{
        Context,
        render::components::term::{
            BgVertex, GlyphVertex,
            blocks::{BlockElement, blend_shade, block_element, cell_bounds},
        },
        text::{Atlas, Glyph, SystemFallback},
    },
    manifest::{FontFamily, Theme},
    term::{
        bidi,
        bidi::BidiMap,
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
/// Extra downward nudge for the underline family (about two logical pixels at
/// the default font size), rounded to physical pixels and clamped inside the
/// row cell so decorations never bleed into adjacent rows.
const UNDERLINE_LOWER_EM: f32 = 0.125;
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
    /// Dynamic operating-system fallback resolver (CoreText on macOS,
    /// Fontconfig on Linux), used only after primary/default shaping yields
    /// `.notdef` (`glyph_id == 0`).
    os_fallback: SystemFallback,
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
            fallback_fonts: array::from_fn(|_| Vec::new()),
            os_fallback: SystemFallback::default(),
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
    constrain_width: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct DecorationFontMetrics {
    ascent: f32,
    descent: f32,
    leading: f32,
    underline_offset: f32,
    underline_thickness: f32,
    strikeout_offset: f32,
    strikeout_thickness: f32,
}

impl Default for DecorationFontMetrics {
    fn default() -> Self {
        Self {
            ascent: 0.8,
            descent: -0.2,
            leading: 0.0,
            underline_offset: -0.125,
            underline_thickness: 1.0 / 14.0,
            strikeout_offset: 0.3,
            strikeout_thickness: 1.0 / 14.0,
        }
    }
}

impl DecorationFontMetrics {
    fn sanitized(self) -> Self {
        let defaults = Self::default();
        let finite_or = |value: f32, fallback: f32| {
            if value.is_finite() { value } else { fallback }
        };
        let positive_or = |value: f32, fallback: f32| {
            if value.is_finite() && value > 0.0 {
                value.min(4.0)
            } else {
                fallback
            }
        };
        Self {
            ascent: finite_or(self.ascent, defaults.ascent).clamp(0.0, 4.0),
            descent: finite_or(self.descent, defaults.descent).clamp(-4.0, 0.0),
            leading: finite_or(self.leading, defaults.leading).clamp(-4.0, 4.0),
            underline_offset: finite_or(self.underline_offset, defaults.underline_offset)
                .clamp(-4.0, 4.0),
            underline_thickness: positive_or(
                self.underline_thickness,
                defaults.underline_thickness,
            ),
            strikeout_offset: finite_or(self.strikeout_offset, defaults.strikeout_offset)
                .clamp(-4.0, 4.0),
            strikeout_thickness: positive_or(
                self.strikeout_thickness,
                defaults.strikeout_thickness,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct DecorationLayout {
    baseline: f32,
    underline_y: f32,
    underline_thickness: f32,
    double_underline_top_y: f32,
    double_underline_bottom_y: f32,
    strikeout_y: f32,
    strikeout_thickness: f32,
    overline_y: f32,
    overline_thickness: f32,
    curly_y: f32,
    curly_height: f32,
    dotted_y: f32,
    dotted_height: f32,
    dashed_y: f32,
    dashed_height: f32,
}

impl DecorationLayout {
    fn new(font_size: f32, row_height: f32, metrics: DecorationFontMetrics) -> Self {
        let font_size = if font_size.is_finite() && font_size > 0.0 {
            font_size
        } else {
            0.0
        };
        let row_height = if row_height.is_finite() && row_height > 0.0 {
            row_height
        } else {
            0.0
        };
        let m = metrics.sanitized();
        let baseline =
            (row_height - (m.ascent - m.descent) * font_size) * 0.5 + m.ascent * font_size;
        let thickness = |ratio: f32| ((ratio * font_size).ceil().max(1.0)).min(row_height);
        let underline_thickness = thickness(m.underline_thickness);
        let max_underline_y = (row_height - underline_thickness).max(0.0);
        // Match Ghostty's font-metric underline placement: round the font's
        // line box to whole pixels, round the baseline onto that cell grid,
        // then apply the font's underline offset. Nudge the underline family
        // lower (rounded to physical pixels) but clamp every decoration inside
        // its own row cell; partial incremental repaints only clear dirty row
        // rectangles, so cross-row overflow would leave stale pixels behind.
        let face_height = (m.ascent - m.descent + m.leading) * font_size;
        let rounded_face_height = face_height.round();
        let face_baseline = m.leading * font_size * 0.5 - m.descent * font_size;
        let cell_baseline = (face_baseline - (rounded_face_height - face_height) * 0.5).round();
        let top_to_baseline = rounded_face_height - cell_baseline;
        let metric_underline_y = (top_to_baseline - m.underline_offset * font_size).round();
        let underline_y = (metric_underline_y + (UNDERLINE_LOWER_EM * font_size).round())
            .clamp(0.0, max_underline_y);

        let strikeout_thickness = thickness(m.strikeout_thickness);
        let max_strikeout_y = (row_height - strikeout_thickness).max(0.0);
        let strikeout_y = (baseline - m.strikeout_offset * font_size)
            .round()
            .clamp(0.0, max_strikeout_y);

        let overline_thickness = underline_thickness;
        let max_overline_y = (row_height - overline_thickness).max(0.0);
        let overline_y = (baseline - m.ascent * font_size)
            .round()
            .clamp(0.0, max_overline_y);

        // The lower double bar aligns with the single underline stroke; the
        // upper bar sits one thickness above it with one thickness of gap.
        let max_origin = underline_y;
        let mut double_top = underline_y - underline_thickness;
        let mut double_bottom = underline_y + underline_thickness;
        if double_bottom > max_origin {
            let shift = double_bottom - max_origin;
            double_bottom = max_origin;
            double_top -= shift;
        }
        if double_top < 0.0 {
            double_top = 0.0;
            double_bottom = double_bottom.max(0.0);
        }

        let curly_height = (row_height * 0.25).round().max(1.0).min(row_height);
        let max_curly_y = (underline_y + underline_thickness - curly_height).max(0.0);
        let curly_y = (underline_y - curly_height * 0.5)
            .round()
            .clamp(0.0, max_curly_y);

        Self {
            baseline,
            underline_y,
            underline_thickness,
            double_underline_top_y: double_top,
            double_underline_bottom_y: double_bottom,
            strikeout_y,
            strikeout_thickness,
            overline_y,
            overline_thickness,
            curly_y,
            curly_height,
            dotted_y: underline_y,
            dotted_height: underline_thickness,
            dashed_y: underline_y,
            dashed_height: underline_thickness,
        }
    }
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
    constrain_width: bool,
}

#[derive(Clone, Copy)]
struct CachedRowGlyph {
    logical_col: usize,
    /// Exclusive end column of the logical cluster this glyph belongs to.
    /// Ligatures such as Arabic lam-alef can span more than one grid cell.
    logical_end_col: usize,
    cache_key: CacheKey,
    is_color: bool,
    constrain_width: bool,
    /// Shaper-relative horizontal layout origin (logical advance position, em-scaled),
    /// excluding HarfBuzz `x_offset`.
    layout_x: f32,
    /// Horizontal advance reported by the shaper in physical pixels.
    advance: f32,
    /// Integer physical x origin used to build `cache_key` (includes `x_offset`).
    phys_x: i32,
    /// Integer physical y origin used to build `cache_key` (includes `y_offset`).
    phys_y: i32,
    /// Resolved BiDi embedding level from cosmic-text / HarfBuzz layout.
    level: unicode_bidi::Level,
}

#[derive(Clone)]
struct CachedGlyphs {
    glyphs: Vec<CachedRowGlyph>,
    baseline_y: f32,
}

struct ShapedFallbackGlyph {
    /// Byte offset into the fallback cluster text.
    cluster: usize,
    cache_key: CacheKey,
    layout_x: f32,
    advance: f32,
    x_offset: f32,
    y_offset: f32,
}

struct RawLayoutGlyph {
    start: usize,
    end: usize,
    glyph_id: u16,
    font_id: FontId,
    cache_key: CacheKey,
    layout_x: f32,
    advance: f32,
    phys_x: i32,
    phys_y: i32,
    level: unicode_bidi::Level,
}

/// Horizontal fit for a contiguous BiDi run. The shaper lays the run out
/// naturally; RTL/Arabic runs are translated and stretched (positions and
/// glyph widths together, preserving cursive joins) into the grid cells
/// allocated to that run by the row's BiDi map.
#[derive(Clone, Copy)]
struct RunPlacement {
    alloc_x: f32,
    scale_x: f32,
    natural_min: f32,
    shaped: bool,
}

#[derive(Clone, Copy)]
struct DashedUnderlineCell {
    x: f32,
    width: f32,
    color: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
struct BoxDrawingMetrics {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    stroke: f32,
    /// Left edge of the vertical light stroke rectangle (integer pixel).
    vx0: f32,
    /// Top edge of the horizontal light stroke rectangle (integer pixel).
    hy0: f32,
    /// Centerline of the vertical light stroke.
    x_center: f32,
    /// Centerline of the horizontal light stroke.
    y_center: f32,
}

impl TermShaper {
    fn styled_attrs<'a>(base_attrs: &Attrs<'a>, flags: u16) -> Attrs<'a> {
        let mut attrs = base_attrs.clone();
        if flags & FLAG_BOLD != 0 {
            attrs = attrs.weight(Weight::BOLD);
        }
        if flags & FLAG_ITALIC != 0 {
            attrs = attrs.style(Style::Italic);
        }
        attrs
    }

    fn decoration_font_metrics(
        font_system: &mut FontSystem,
        attrs: &Attrs<'_>,
    ) -> DecorationFontMetrics {
        let query = Query {
            families: slice::from_ref(&attrs.family),
            weight: Weight::NORMAL,
            stretch: attrs.stretch,
            style: Style::Normal,
        };
        let id = font_system.db().query(&query);
        let Some(font) = id.and_then(|id| font_system.get_font(id, Weight::NORMAL)) else {
            return DecorationFontMetrics::default();
        };
        let metrics = font.metrics();
        let upem = metrics.units_per_em as f32;
        if !upem.is_finite() || upem <= 0.0 {
            return DecorationFontMetrics::default();
        }
        let defaults = DecorationFontMetrics::default();
        DecorationFontMetrics {
            ascent: metrics.ascent / upem,
            descent: metrics.descent / upem,
            leading: metrics.leading / upem,
            underline_offset: metrics
                .underline
                .map_or(defaults.underline_offset, |d| d.offset / upem),
            underline_thickness: metrics
                .underline
                .map_or(defaults.underline_thickness, |d| d.thickness / upem),
            strikeout_offset: metrics
                .strikeout
                .map_or(defaults.strikeout_offset, |d| d.offset / upem),
            strikeout_thickness: metrics
                .strikeout
                .map_or(defaults.strikeout_thickness, |d| d.thickness / upem),
        }
        .sanitized()
    }

    fn decoration_layout(ctx: &Context, font_size: f32, row_height: f32) -> DecorationLayout {
        let attrs = ctx.config.terminal.font_family.attrs();
        let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();
        let metrics = Self::decoration_font_metrics(&mut font_system, &attrs);
        DecorationLayout::new(font_size, row_height, metrics)
    }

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

        let theme = ctx.active_theme();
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
        let has_rtl = row_has_rtl_overhang(cells);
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
        let base_attrs = if !fast_cells {
            Some(ctx.config.terminal.font_family.attrs())
        } else {
            None
        };
        // Force the paragraph base direction to LTR so cosmic-text's BiDi visual
        // order matches `bidi::map_row` (terminal rows always use an LTR base).
        // A leading LRM has zero advance and does not affect shaping/joining.
        let mut global_text = if !fast_cells && has_rtl {
            "\u{200e}".to_owned()
        } else {
            String::new()
        };
        let lrm_prefix_len = global_text.len();
        let mut global_byte_to_logical: FxHashMap<usize, usize> = FxHashMap::default();
        let mut span_ranges: Vec<(usize, usize)> = Vec::new();
        let mut span_attrs_list: Vec<Attrs<'_>> = Vec::new();
        if lrm_prefix_len > 0 {
            span_ranges.push((0, lrm_prefix_len));
            span_attrs_list.push(base_attrs.as_ref().expect("base_attrs").clone());
        }
        let mut decoration_spans: Vec<(usize, usize, [f32; 4])> = Vec::new();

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
                        iter::once(c.ch).chain(suffix_iter.iter().copied())
                    })
                    .collect();
                if text.is_empty() {
                    continue;
                }

                // Pick the right font family per script sub-run so Persian/Arabic
                // glyphs ALWAYS use the configured perso-arabic font (Noto Sans
                // Arabic by default), even inside mixed Latin+Persian lines like
                // `echo "سلام"` where Latin characters outnumber RTL characters.
                let base_ref = base_attrs
                    .as_ref()
                    .expect("base_attrs initialized for non-fast path");
                let latin_attrs = Self::styled_attrs(base_ref, anchor.flags);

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
                        .unwrap_or("Noto Sans Arabic");
                    let fa_attrs = latin_attrs.clone().family(Family::Name(fa_family));

                    let mut run_start = 0usize;
                    let mut run_is_fa: Option<bool> = None;
                    for (byte_idx, ch) in text.char_indices() {
                        let ch_is_fa = if is_perso_arabic_char(ch) {
                            true
                        } else if matches!(ch, '\u{200C}' | '\u{200D}') {
                            // Keep ZWNJ/ZWJ in the active Persian/Arabic run so
                            // half-space words like "می‌خواهم" shape with Noto Sans Arabic.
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
            let sel_bg: [f32; 4] = (&theme.surface.selection.background).into();
            let mut font_system: Option<RefMut<'_, FontSystem>> = None;
            let mut lazy_base_attrs: Option<Attrs<'_>> = None;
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
                let (resolved_fg, resolved_bg) = Self::resolve_cell_colors(theme, cell);
                let fg_color = if selected { sel_fg } else { resolved_fg };
                let block_bg = if selected { sel_bg } else { resolved_bg };
                let cell_x = pane_x + col as f32 * glyph_wh.0;

                // Render block elements (U+2580..=U+259F) as integer-snapped
                // quads so adjacent rows and half-blocks share exact split
                // lines with zero hairline seams or atlas AA fringes.
                if Self::draw_block_char(
                    cell.ch,
                    cell_x,
                    row_y,
                    glyph_wh,
                    fg_color,
                    block_bg,
                    bg_vertices,
                ) {
                    continue;
                }

                // Render standard box-drawing characters geometrically so they
                // align cleanly to exact cell bounds with zero row bleed.
                // never bleed into adjacent rows.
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

                if Self::draw_braille_char(
                    cell.ch,
                    cell_x,
                    row_y,
                    glyph_wh,
                    ctx.screen.scale_factor,
                    fg_color,
                    glyph_vertices,
                ) {
                    continue;
                }
                let style_flags = cell.flags & (FLAG_BOLD | FLAG_ITALIC);
                let resolved: Option<(Glyph, f32, bool)> =
                    if let Some(idx) = ascii_cache_index(cell.ch, style_flags) {
                        if let Some(hit) = self.ascii_cache[idx] {
                            Some((hit.glyph, hit.baseline_y, hit.constrain_width))
                        } else {
                            let fs = font_system.get_or_insert_with(|| {
                                ctx.config.terminal.font_family.font_system().borrow_mut()
                            });
                            let attrs = lazy_base_attrs
                                .get_or_insert_with(|| ctx.config.terminal.font_family.attrs());
                            if let Some(shaped) =
                                self.shape_cell(fs, metrics, cell.ch, style_flags, attrs)
                                && let Some(meta) = atlas.get(queue, fs, shaped.cache_key)
                            {
                                let entry = CachedAscii {
                                    glyph: meta,
                                    baseline_y: shaped.baseline_y,
                                    constrain_width: shaped.constrain_width,
                                };
                                self.sync_atlas_gen(atlas);
                                self.ascii_cache[idx] = Some(entry);
                                if self.primary_baseline_y.is_none() {
                                    self.primary_baseline_y = Some(shaped.baseline_y);
                                }
                                Some((meta, shaped.baseline_y, shaped.constrain_width))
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
                            hit.map(|h| {
                                (
                                    h.glyph,
                                    primary_baseline.unwrap_or(h.baseline_y),
                                    h.constrain_width,
                                )
                            })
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
                            entry.map(|h| {
                                (
                                    h.glyph,
                                    primary_baseline.unwrap_or(h.baseline_y),
                                    h.constrain_width,
                                )
                            })
                        }
                    };

                if let Some((meta, baseline_y, constrain_width)) = resolved {
                    let grid_w = Self::cluster_grid_width(cells, col);
                    let is_wide = grid_w > 1;
                    let narrow_width_limit =
                        Self::narrow_width_limit(cells, col, glyph_wh.0, grid_w, constrain_width);
                    Self::emit_glyph_quad(
                        meta,
                        baseline_y,
                        cell_x,
                        row_y,
                        glyph_wh,
                        is_wide,
                        narrow_width_limit,
                        fg_color,
                        glyph_vertices,
                    );
                }
            }
        } else if !global_text.is_empty() {
            let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();
            let mut buf = Buffer::new(&mut font_system, metrics);
            let mut spans: Vec<(&str, Attrs<'_>)> = Vec::new();
            for ((start, end), attrs) in span_ranges.iter().zip(span_attrs_list.iter()) {
                if *end > *start {
                    spans.push((&global_text[*start..*end], attrs.clone()));
                }
            }
            if !spans.is_empty() {
                buf.set_rich_text(spans, &Attrs::new(), Shaping::Advanced, None);
            }
            buf.shape_until_scroll(&mut font_system, false);

            let mut raw_glyphs = Vec::new();
            let mut baseline_y = 0.0f32;
            if let Some(run) = buf.layout_runs().next() {
                baseline_y = run.line_y;
                for glyph in run.glyphs.iter() {
                    Self::collect_layout_glyph(&mut raw_glyphs, &global_text, 0, glyph);
                }
            }
            if raw_glyphs.is_empty() {
                debug!("Row-level shaping produced no glyphs; falling back to per-span shaping");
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
                            Self::collect_layout_glyph(
                                &mut raw_glyphs,
                                &global_text,
                                *start,
                                glyph,
                            );
                        }
                    }
                }
            }
            // Drop the synthetic LRM glyph used to pin the paragraph base direction.
            if lrm_prefix_len > 0 {
                raw_glyphs.retain(|glyph| glyph.start >= lrm_prefix_len);
            }
            let mut glyphs = self.resolve_raw_glyphs(
                &mut font_system,
                metrics,
                &raw_glyphs,
                &global_text,
                &global_byte_to_logical,
                cells,
                &ctx.config.terminal.font_family,
            );
            for glyph in glyphs.iter_mut() {
                if let Some(meta) = atlas.get(queue, &mut font_system, glyph.cache_key) {
                    glyph.is_color = meta.is_color;
                    if let Some(cell) = cells.get(glyph.logical_col)
                        && cell.flags & FLAG_DIM == 0
                    {
                        let style_flags = cell.flags & (FLAG_BOLD | FLAG_ITALIC);
                        self.record_fallback_font(
                            style_bucket(style_flags),
                            &mut font_system,
                            glyph.cache_key,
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
        if !decoration_spans.is_empty() {
            let decoration_layout = Self::decoration_layout(ctx, scaled_font_size, glyph_wh.1);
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
                    &decoration_layout,
                );
            }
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
        prev.ch == WIDE_CONT || (prev.extra_index == 0 && scrollback::char_col_width(prev.ch) != 2)
    }

    fn record_fallback_font(
        &mut self,
        style_idx: usize,
        font_system: &mut FontSystem,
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
        font_system: &mut FontSystem,
        metrics: Metrics,
        ch: char,
        style_flags: u16,
        base_attrs: &Attrs<'_>,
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
                        constrain_width: cached.constrain_width,
                    })
            });
        }

        // L3: direct CMAP lookup on primary + already-discovered fallback fonts.
        let style_idx = style_bucket(style_flags);
        if let Some(baseline_y) = self.primary_baseline_y {
            let styled = Self::styled_attrs(base_attrs, style_flags);
            let mut matched: Option<(CacheKey, bool)> = None;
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
                    matched = Some((
                        ck,
                        !Self::is_primary_face(font_system, entry.font.id(), &styled),
                    ));
                    break;
                }
            }
            if let Some((cache_key, constrain_width)) = matched {
                if let Some(meta) = atlas.get(queue, font_system, cache_key) {
                    self.glyph_key_cache.put(
                        key,
                        Some(CachedCell {
                            cache_key,
                            baseline_y,
                            constrain_width,
                        }),
                    );
                    return Some(CachedAscii {
                        glyph: meta,
                        baseline_y,
                        constrain_width,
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
        let shaped = self.shape_cell(font_system, metrics, ch, style_flags, base_attrs);
        if let Some(shaped) = shaped {
            self.glyph_key_cache.put(key, Some(shaped));
            if let Some(meta) = atlas.get(queue, font_system, shaped.cache_key) {
                self.record_fallback_font(style_idx, font_system, shaped.cache_key, meta.is_color);
                Some(CachedAscii {
                    glyph: meta,
                    baseline_y: shaped.baseline_y,
                    constrain_width: shaped.constrain_width,
                })
            } else {
                None
            }
        } else {
            self.glyph_key_cache.put(key, None);
            None
        }
    }

    fn shape_cell(
        &mut self,
        font_system: &mut FontSystem,
        metrics: Metrics,
        ch: char,
        flags: u16,
        base_attrs: &Attrs<'_>,
    ) -> Option<CachedCell> {
        let attrs = Self::styled_attrs(base_attrs, flags);

        let mut text = String::with_capacity(4);
        text.push(ch);
        let mut buf = Buffer::new(font_system, metrics);
        buf.set_text(&text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);

        let (primary_cache_key, glyph_font_id, missing, baseline_y) = {
            let run = buf.layout_runs().next()?;
            let glyph = run.glyphs.first()?;
            if glyph.x.is_nan()
                || glyph.y.is_nan()
                || glyph.x.is_infinite()
                || glyph.y.is_infinite()
            {
                return None;
            }
            let phys = glyph.physical((0.0, 0.0), 1.0);
            (
                phys.cache_key,
                glyph.font_id,
                glyph.glyph_id == 0,
                run.line_y,
            )
        };
        let constrain_width = !Self::is_primary_face(font_system, glyph_font_id, &attrs);

        if !missing {
            return Some(CachedCell {
                cache_key: primary_cache_key,
                baseline_y,
                constrain_width,
            });
        }

        // The primary/bundled fallback chain could not encode this codepoint.
        // Try the OS fallback before anything reaches the atlas. Only if the
        // OS cannot provide a real glyph do we keep the primary `.notdef`.
        if let Some(cache_key) = self.shape_os_fallback_single(font_system, metrics, &text, flags) {
            return Some(CachedCell {
                cache_key,
                baseline_y,
                constrain_width: true,
            });
        }
        Some(CachedCell {
            cache_key: primary_cache_key,
            baseline_y,
            constrain_width,
        })
    }

    fn is_primary_face(font_system: &FontSystem, font_id: FontId, attrs: &Attrs<'_>) -> bool {
        let Some(face) = font_system.db().face(font_id) else {
            return false;
        };
        match &attrs.family {
            Family::Name(name) => face
                .families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(name)),
            _ => {
                let query = Query {
                    families: slice::from_ref(&attrs.family),
                    weight: attrs.weight,
                    stretch: attrs.stretch,
                    style: attrs.style,
                };
                font_system.db().query(&query) == Some(font_id)
            },
        }
    }

    fn shape_os_fallback_single(
        &mut self,
        font_system: &mut FontSystem,
        metrics: Metrics,
        text: &str,
        flags: u16,
    ) -> Option<CacheKey> {
        let glyphs = self.shape_os_fallback(font_system, metrics, text, flags)?;
        glyphs.into_iter().next().map(|glyph| glyph.cache_key)
    }

    fn shape_os_fallback(
        &mut self,
        font_system: &mut FontSystem,
        metrics: Metrics,
        text: &str,
        flags: u16,
    ) -> Option<Vec<ShapedFallbackGlyph>> {
        let generation = self.os_fallback.generation();
        let face_id = self.os_fallback.resolve(font_system, text)?;
        if self.os_fallback.generation() != generation {
            // A previously unresolved codepoint now has an OS face; drop
            // stale `.notdef`/row caches so the base codepoint can resolve too.
            self.cache.clear();
            self.cell_cache.clear();
            self.glyph_key_cache.clear();
        }
        Self::shape_with_face(font_system, face_id, metrics, text, flags)
    }

    fn collect_layout_glyph(
        raw_glyphs: &mut Vec<RawLayoutGlyph>,
        global_text: &str,
        byte_base: usize,
        glyph: &cosmic_text::LayoutGlyph,
    ) {
        if glyph.x.is_nan() || glyph.y.is_nan() || glyph.x.is_infinite() || glyph.y.is_infinite() {
            warn!(
                "Skipping invalid layout glyph position: x={}, y={}, text={:?}",
                glyph.x, glyph.y, global_text
            );
            return;
        }
        let physical = glyph.physical((0.0, 0.0), 1.0);
        raw_glyphs.push(RawLayoutGlyph {
            start: byte_base + glyph.start,
            end: byte_base + glyph.end,
            glyph_id: glyph.glyph_id,
            font_id: glyph.font_id,
            cache_key: physical.cache_key,
            layout_x: glyph.x,
            advance: glyph.w,
            phys_x: physical.x,
            phys_y: physical.y,
            level: glyph.level,
        });
    }

    fn is_configured_font_family(
        font_system: &FontSystem,
        font_id: FontId,
        font_family: &FontFamily,
    ) -> bool {
        let Some(face) = font_system.db().face(font_id) else {
            return false;
        };
        let latin = font_family.latin.as_deref().unwrap_or("JetBrains Mono");
        let perso = font_family
            .perso_arabic
            .as_deref()
            .unwrap_or("Noto Sans Arabic");
        let cjk = font_family.cjk.as_deref();
        face.families.iter().any(|(name, _)| {
            name.eq_ignore_ascii_case(latin)
                || name.eq_ignore_ascii_case(perso)
                || cjk.is_some_and(|cjk| name.eq_ignore_ascii_case(cjk))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_raw_glyphs(
        &mut self,
        font_system: &mut FontSystem,
        metrics: Metrics,
        raw_glyphs: &[RawLayoutGlyph],
        global_text: &str,
        global_byte_to_logical: &FxHashMap<usize, usize>,
        cells: &[Cell],
        font_family: &FontFamily,
    ) -> Vec<CachedRowGlyph> {
        let mut missing_ranges = Vec::new();
        let mut seen_ranges = FxHashSet::default();
        for glyph in raw_glyphs {
            if glyph.glyph_id == 0 && seen_ranges.insert((glyph.start, glyph.end)) {
                missing_ranges.push((glyph.start, glyph.end));
            }
        }

        let mut replacements: FxHashMap<(usize, usize), Option<Vec<ShapedFallbackGlyph>>> =
            FxHashMap::default();
        for &(start, end) in &missing_ranges {
            let logical_col = *global_byte_to_logical.get(&start).unwrap_or(&0);
            let style_flags = cells
                .get(logical_col)
                .map_or(0, |cell| cell.flags & (FLAG_BOLD | FLAG_ITALIC));
            let replacement = global_text
                .get(start..end)
                .filter(|text| !text.is_empty())
                .and_then(|cluster_text| {
                    self.shape_os_fallback(font_system, metrics, cluster_text, style_flags)
                });
            replacements.insert((start, end), replacement);
        }

        let mut glyphs = Vec::with_capacity(raw_glyphs.len());
        let mut emitted_ranges = FxHashSet::default();
        for glyph in raw_glyphs {
            let range = (glyph.start, glyph.end);
            if let Some(Some(fallback_glyphs)) = replacements.get(&range) {
                if !emitted_ranges.insert(range) {
                    continue;
                }
                let parent_col = *global_byte_to_logical.get(&glyph.start).unwrap_or(&0);
                for fallback_glyph in fallback_glyphs {
                    let col = *global_byte_to_logical
                        .get(&(glyph.start + fallback_glyph.cluster))
                        .unwrap_or(&parent_col);
                    let (_, end_col) = Self::logical_span_for_bytes(
                        global_text,
                        global_byte_to_logical,
                        glyph.start,
                        glyph.end,
                        parent_col,
                    );
                    let layout_x = glyph.layout_x + fallback_glyph.layout_x;
                    let x_pos = layout_x + fallback_glyph.x_offset;
                    let y_pos = -fallback_glyph.y_offset;
                    let (cache_key, phys_x, phys_y) = CacheKey::new(
                        fallback_glyph.cache_key.font_id,
                        fallback_glyph.cache_key.glyph_id,
                        f32::from_bits(fallback_glyph.cache_key.font_size_bits),
                        (x_pos, y_pos),
                        fallback_glyph.cache_key.font_weight,
                        fallback_glyph.cache_key.flags,
                    );
                    glyphs.push(CachedRowGlyph {
                        logical_col: col,
                        logical_end_col: end_col.max(col.saturating_add(1)),
                        cache_key,
                        is_color: false,
                        constrain_width: true,
                        layout_x,
                        advance: fallback_glyph.advance,
                        phys_x,
                        phys_y,
                        level: glyph.level,
                    });
                }
                continue;
            }
            let (logical_col, logical_end_col) = Self::logical_span_for_bytes(
                global_text,
                global_byte_to_logical,
                glyph.start,
                glyph.end,
                0,
            );
            glyphs.push(CachedRowGlyph {
                logical_col,
                logical_end_col,
                cache_key: glyph.cache_key,
                is_color: false,
                constrain_width: !Self::is_configured_font_family(
                    font_system,
                    glyph.font_id,
                    font_family,
                ),
                layout_x: glyph.layout_x,
                advance: glyph.advance,
                phys_x: glyph.phys_x,
                phys_y: glyph.phys_y,
                level: glyph.level,
            });
        }
        glyphs
    }

    fn logical_span_for_bytes(
        global_text: &str,
        global_byte_to_logical: &FxHashMap<usize, usize>,
        start: usize,
        end: usize,
        fallback_col: usize,
    ) -> (usize, usize) {
        let start_col = *global_byte_to_logical.get(&start).unwrap_or(&fallback_col);
        let mut last_col = start_col;
        if end > start
            && let Some(cluster) = global_text.get(start..end)
        {
            let mut byte = start;
            for ch in cluster.chars() {
                if let Some(&col) = global_byte_to_logical.get(&byte) {
                    last_col = last_col.max(col);
                }
                byte += ch.len_utf8();
            }
        }
        (start_col, last_col.saturating_add(1))
    }

    fn shape_with_face(
        font_system: &mut FontSystem,
        face_id: fontdb::ID,
        metrics: Metrics,
        text: &str,
        flags: u16,
    ) -> Option<Vec<ShapedFallbackGlyph>> {
        let weight = if flags & FLAG_BOLD != 0 {
            Weight::BOLD
        } else {
            Weight::NORMAL
        };
        let italic = flags & FLAG_ITALIC != 0;
        let font = font_system.get_font(face_id, weight)?;
        let face_style = font_system.db().face(face_id)?.style;
        let mut cache_flags = CacheKeyFlags::empty();
        if italic && !matches!(face_style, Style::Italic | Style::Oblique) {
            cache_flags |= CacheKeyFlags::FAKE_ITALIC;
        }

        let upem = font.metrics().units_per_em as f32;
        if !upem.is_finite() || upem <= 0.0 {
            return None;
        }
        let unit_scale = metrics.font_size / upem;
        let mut buffer = harfrust::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let glyph_buffer = font.shaper().shape(buffer, &[]);
        let mut glyphs = Vec::new();
        let mut cursor_x = 0.0f32;
        for (info, pos) in glyph_buffer
            .glyph_infos()
            .iter()
            .zip(glyph_buffer.glyph_positions().iter())
        {
            let advance = pos.x_advance as f32 * unit_scale;
            let layout_x = cursor_x;
            cursor_x += advance;
            if info.glyph_id == 0 {
                continue;
            }
            let Ok(glyph_id) = u16::try_from(info.glyph_id) else {
                continue;
            };
            let x_offset = pos.x_offset as f32 * unit_scale;
            let y_offset = pos.y_offset as f32 * unit_scale;
            let (cache_key, _, _) = CacheKey::new(
                face_id,
                glyph_id,
                metrics.font_size,
                (layout_x + x_offset, -y_offset),
                weight,
                cache_flags,
            );
            glyphs.push(ShapedFallbackGlyph {
                cluster: info.cluster as usize,
                cache_key,
                layout_x,
                advance,
                x_offset,
                y_offset,
            });
        }
        (!glyphs.is_empty()).then_some(glyphs)
    }

    /// Returns true for single-cell mask, geometric, and symbol glyphs that
    /// should remain inside their grid cell even before trailing whitespace.
    #[inline]
    fn is_mask_or_geometric_symbol(ch: char) -> bool {
        matches!(
            ch as u32,
            0x2022..=0x2023 | 0x2219 | 0x2500..=0x25FF
        )
    }

    /// Returns true for symbol blocks and private-use codepoints that often
    /// contain over-wide Nerd Font / Powerline icons.
    #[inline]
    fn is_symbol_or_pua(ch: char) -> bool {
        Self::is_mask_or_geometric_symbol(ch)
            || matches!(
                ch as u32,
                0x2190..=0x21FF
                    | 0x2200..=0x23FF
                    | 0x2460..=0x24FF
                    | 0x2600..=0x27BF
                    | 0x27C0..=0x2BFF
                    | 0xE000..=0xF8FF
                    | 0xF0000..=0xFFFFD
                    | 0x100000..=0x10FFFD
                    | 0x1F000..=0x1FAFF
            )
    }

    #[inline]
    fn is_overflow_whitespace(ch: char) -> bool {
        ch == '\0' || ch.is_whitespace()
    }

    /// Symbol/PUA icons may overflow into an adjacent empty/whitespace cell at
    /// their natural raster size. Only clamp them to a single cell when the
    /// next cell is non-empty or there is no trailing cell to overflow into.
    fn narrow_symbol_width_limit(cells: &[Cell], col: usize, cell_w: f32) -> Option<f32> {
        let cell = cells.get(col)?;
        if !Self::is_symbol_or_pua(cell.ch) {
            return None;
        }
        // Mask and geometric glyphs (notably U+25CF BLACK CIRCLE) are cell
        // content, not Nerd Font icons. Never let them borrow a trailing
        // whitespace cell: keep them clamped to their own grid cell even at
        // the end of a row.
        if Self::is_mask_or_geometric_symbol(cell.ch) {
            return Some(cell_w);
        }
        let can_overflow = cells
            .get(col + 1)
            .is_some_and(|next| Self::is_overflow_whitespace(next.ch));
        if can_overflow { None } else { Some(cell_w) }
    }

    /// Grid width of the cluster anchored at `col` (`1` or `2` cells), using
    /// the terminal's Unicode/Mode 2027 width state rather than font advances.
    fn cluster_grid_width(cells: &[Cell], col: usize) -> usize {
        if cells.get(col + 1).is_some_and(|next| next.ch == WIDE_CONT) {
            return 2;
        }
        cells
            .get(col)
            .filter(|cell| cell.ch != WIDE_CONT)
            .map_or(1, |cell| scrollback::char_col_width(cell.ch))
            .clamp(1, 2)
    }

    /// Width cap for non-color glyphs emitted at `col`.
    ///
    /// Fallback fonts can have advances/raster widths much wider than a grid
    /// cell (e.g. Noto Sans Javanese with Latin-relative metrics). Constrain
    /// those glyphs to the cluster's grid width so they cannot paint over the
    /// next cells/sidebar. Nerd Font symbol/PUA overflow into trailing
    /// whitespace stays supported via `narrow_symbol_width_limit`.
    fn narrow_width_limit(
        cells: &[Cell],
        col: usize,
        cell_w: f32,
        grid_w: usize,
        constrain_width: bool,
    ) -> Option<f32> {
        let cell = cells.get(col)?;
        if Self::is_symbol_or_pua(cell.ch) {
            return Self::narrow_symbol_width_limit(cells, col, cell_w);
        }
        constrain_width.then_some(cell_w * grid_w as f32)
    }

    /// Emit a single glyph quad aligned to the terminal cell grid:
    /// - Color emoji bitmaps: aspect-ratio-preserved fit centered inside the 1- or 2-cell box with
    ///   1px inner margin so borders are never clipped.
    /// - Wide non-color glyphs (CJK): centered horizontally inside `2 * cell_w` (scaled down only
    ///   if oversized) and clamped vertically to the row.
    /// - Narrow non-color glyphs (ASCII/Latin): positioned on the baseline.
    /// - Narrow symbol/PUA glyphs with `narrow_width_limit`: fit into one cell; without a limit
    ///   (trailing whitespace) they keep their natural width and may overflow into that whitespace
    ///   cell while still fitting row height.
    #[allow(clippy::too_many_arguments)]
    fn emit_glyph_quad(
        meta: Glyph,
        baseline_y: f32,
        cell_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        is_wide: bool,
        narrow_width_limit: Option<f32>,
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

        let top = row_y.round();
        let bottom = (row_y + box_h).round();
        let max_h = (bottom - top).max(1.0);
        // Fallback fonts can rasterize glyphs taller than the cell's line
        // height. Scale them down proportionally so they stay strictly inside
        // the row instead of leaving clipped slivers in the row below (e.g.
        // under the separator between OpenCode's diff box and input box).
        let width_limit = narrow_width_limit.map(|w| w.max(1.0));
        // A glyph whose rasterized width reaches or exceeds its cell cap gets
        // a small horizontal inset so adjacent symbols (e.g. password mask
        // dots) keep a visible gap instead of merely touching at cell edges.
        // The same scale applies on both axes to preserve aspect ratio.
        const WIDTH_CLAMP_INSET: f32 = 0.9;
        let width_clamped = width_limit.is_some_and(|limit| src_w >= limit - 0.01);
        let fit_limit = width_limit.map(|limit| {
            let limit = if width_clamped {
                limit * WIDTH_CLAMP_INSET
            } else {
                limit
            };
            limit.max(1.0).floor().max(1.0)
        });
        let mut scale = (max_h / src_h).min(1.0);
        if let Some(limit) = fit_limit {
            scale = scale.min(limit / src_w);
        }
        let mut draw_w = (src_w * scale).round().max(1.0);
        if let Some(limit) = fit_limit {
            draw_w = draw_w.min(limit);
        }
        // Snap height to whole physical pixels as well. A fractional bottom
        // edge drops the final raster row at pixel centers and visibly clips
        // the bottom of rounded glyphs such as `●`.
        let draw_h = (src_h * scale).round().min(max_h).max(1.0);
        let raw_gx = (cell_x + meta.offset[0] as f32 * scale).round();
        let gx = if width_clamped {
            // Center fitted mask/symbol glyphs within their grid cell so the
            // inset is symmetric and cursor/selection alignment stays intact,
            // even when the raster has a negative horizontal bearing.
            (cell_x + (box_w - draw_w) * 0.5).round()
        } else if width_limit.is_some() {
            raw_gx.clamp(cell_x, (cell_x + box_w - draw_w).max(cell_x))
        } else {
            raw_gx
        };
        let raw_gy = if width_limit.is_some() {
            // Keep a width-clamped icon centered around its natural raster
            // position instead of drifting upward with the scaled baseline.
            let natural_top = row_y + baseline_y - meta.offset[1] as f32;
            (natural_top + (src_h - draw_h) * 0.5).round()
        } else {
            (row_y + baseline_y * scale - meta.offset[1] as f32 * scale).round()
        };
        // Clamp both top and bottom so tall glyphs (e.g. `|`) never bleed into
        // adjacent rows or box-drawing stems.
        let gy = raw_gy.clamp(top, bottom - draw_h);
        out.push(GlyphVertex {
            origin: [gx, gy],
            size: [draw_w, draw_h],
            uv: meta.uv,
            color: fg_color,
            flags: [0.0, 0.0, 0.0, 0.0],
        });
    }

    /// Draw Unicode block elements (`U+2580..=U+259F`) as integer-snapped
    /// quads so half-blocks, full blocks and quadrants tile flush with zero
    /// hairline seams or dark font-atlas antialiasing fringes.
    #[allow(clippy::too_many_arguments)]
    fn draw_block_char(
        ch: char,
        cell_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        fg_color: [f32; 4],
        bg_color: [f32; 4],
        bg_vertices: &mut Vec<BgVertex>,
    ) -> bool {
        let bounds = cell_bounds(cell_x, row_y, glyph_wh);
        match block_element(ch, bounds) {
            Some(BlockElement::Rects(rects)) => {
                for rect in rects.into_iter().flatten() {
                    bg_vertices.push(BgVertex {
                        origin: [rect.x0 as f32, rect.y0 as f32],
                        size: [(rect.x1 - rect.x0) as f32, (rect.y1 - rect.y0) as f32],
                        color: fg_color,
                    });
                }
                true
            },
            Some(BlockElement::Shade(numerator)) => {
                bg_vertices.push(BgVertex {
                    origin: [bounds.x0 as f32, bounds.y0 as f32],
                    size: [
                        (bounds.x1 - bounds.x0) as f32,
                        (bounds.y1 - bounds.y0) as f32,
                    ],
                    color: blend_shade(fg_color, bg_color, numerator as f32 / 4.0),
                });
                true
            },
            None => false,
        }
    }

    /// Draw Braille characters (U+2800..=U+28FF) as perfect circles.
    #[allow(clippy::too_many_arguments)]
    fn draw_braille_char(
        ch: char,
        cell_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        scale_factor: f32,
        fg_color: [f32; 4],
        out: &mut Vec<GlyphVertex>,
    ) -> bool {
        let cp = ch as u32;
        if !(0x2800..=0x28ff).contains(&cp) {
            return false;
        }

        let bits = cp - 0x2800;
        if bits == 0 {
            return true;
        }

        let box_w = glyph_wh.0;
        let box_h = glyph_wh.1;

        let dot_r = (1.5 * scale_factor).round().max(1.0);
        let dot_d = dot_r * 2.0;
        let col_spacing = (box_w * 0.45).round();
        let row_spacing = (box_h * 0.22).round();

        let start_x = cell_x + (box_w - col_spacing - dot_d) * 0.5;
        let start_y = row_y + (box_h - 3.0 * row_spacing - dot_d) * 0.5;

        for row in 0..4 {
            for col in 0..2 {
                let bit = if col == 0 {
                    [0, 1, 2, 6][row]
                } else {
                    [3, 4, 5, 7][row]
                };
                if (bits >> bit) & 1 != 0 {
                    let cx = (start_x + col as f32 * col_spacing).round();
                    let cy = (start_y + row as f32 * row_spacing).round();

                    out.push(GlyphVertex {
                        origin: [cx, cy],
                        size: [dot_d, dot_d],
                        uv: [-1.0, -1.0, -1.0, -1.0],
                        color: fg_color,
                        flags: [0.0, 0.0, 1.0, 0.0], // is_braille = 1.0 (flags.z)
                    });
                }
            }
        }
        true
    }

    /// Shared pixel-snapped metrics for box-drawing characters. Straight
    /// segments and rounded corners all use the same integer-aligned stroke
    /// rectangles and centerlines.
    fn box_drawing_metrics(
        cell_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        scale_factor: f32,
    ) -> BoxDrawingMetrics {
        let bounds = cell_bounds(cell_x, row_y, glyph_wh);
        let x0 = bounds.x0 as f32;
        let x1 = bounds.x1 as f32;
        let y0 = bounds.y0 as f32;
        let y1 = bounds.y1 as f32;
        let stroke = scale_factor.round().max(1.0);
        let vx0 = ((x0 + x1 - stroke) * 0.5)
            .round()
            .clamp(x0, (x1 - stroke).max(x0));
        let hy0 = (y0 + (glyph_wh.1 * 0.48).round()).min(y1 - stroke).max(y0);
        BoxDrawingMetrics {
            x0,
            x1,
            y0,
            y1,
            stroke,
            vx0,
            hy0,
            x_center: vx0 + stroke * 0.5,
            y_center: hy0 + stroke * 0.5,
        }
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
        let metrics = Self::box_drawing_metrics(cell_x, row_y, glyph_wh, scale_factor);
        if matches!(ch as u32, 0x256d..=0x2570) {
            return Self::draw_rounded_box_corner(ch, metrics, color, bg_vertices);
        }

        // Segment weights: 0 = none, 1 = light, 2 = heavy, 3 = double.
        // Order: (left, right, up, down)
        let (l, r, u, d): (u8, u8, u8, u8) = match ch {
            '─' => (1, 1, 0, 0),
            '━' => (2, 2, 0, 0),
            '│' => (0, 0, 1, 1),
            '┃' => (0, 0, 2, 2),
            '┌' => (0, 1, 0, 1),
            '┍' => (0, 2, 0, 1),
            '┎' => (0, 1, 0, 2),
            '┏' => (0, 2, 0, 2),
            '┐' => (1, 0, 0, 1),
            '┑' => (2, 0, 0, 1),
            '┒' => (1, 0, 0, 2),
            '┓' => (2, 0, 0, 2),
            '└' => (0, 1, 1, 0),
            '┕' => (0, 2, 1, 0),
            '┖' => (0, 1, 2, 0),
            '┗' => (0, 2, 2, 0),
            '┘' => (1, 0, 1, 0),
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

        let BoxDrawingMetrics {
            x0,
            x1,
            y0,
            y1,
            stroke: light,
            vx0: cx,
            hy0: cy,
            ..
        } = metrics;
        let heavy = (light * 2.0).round();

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

        // Pure horizontal/vertical strokes are single rects spanning the full
        // cell so adjacent cells meet without overlapping translucent quads.
        if (l, r, u, d) == (1, 1, 0, 0) {
            push_rect(x0, cy, x1, cy + light);
            return true;
        }
        if (l, r, u, d) == (0, 0, 1, 1) {
            push_rect(cx, y0, cx + light, y1);
            return true;
        }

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

    /// Draw a light rounded box corner (`U+256D..=U+2570`): a pixel-snapped
    /// quarter-circle arc joined tangentially to straight stems at the shared
    /// horizontal/vertical centerlines. The whole corner is rasterized as one
    /// coverage union so stems, arc, and tangent extensions never double-blend
    /// or leave seams at cell boundaries.
    fn draw_rounded_box_corner(
        ch: char,
        metrics: BoxDrawingMetrics,
        color: [f32; 4],
        bg_vertices: &mut Vec<BgVertex>,
    ) -> bool {
        let BoxDrawingMetrics {
            x0,
            x1,
            y0,
            y1,
            stroke: light,
            vx0,
            hy0,
            x_center,
            y_center,
        } = metrics;
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        let (left_corner, top_corner) = match ch {
            '╭' => (true, true),
            '╮' => (false, true),
            '╯' => (false, false),
            '╰' => (true, false),
            _ => return false,
        };

        let horizontal_reach = if left_corner {
            x1 - x_center
        } else {
            x_center - x0
        };
        let vertical_reach = if top_corner {
            y1 - y_center
        } else {
            y_center - y0
        };
        let radius = horizontal_reach.min(vertical_reach).max(0.0);
        let center_x = if left_corner {
            x_center + radius
        } else {
            x_center - radius
        };
        let center_y = if top_corner {
            y_center + radius
        } else {
            y_center - radius
        };
        let quadrant_x = if left_corner { -1.0 } else { 1.0 };
        let quadrant_y = if top_corner { -1.0 } else { 1.0 };

        // Extend straight stems by one physical pixel into the arc's tangent
        // region so the boundary pixel is solid and never leaves a brightness
        // dip where the anti-aliased arc meets the neighboring cell.
        const TANGENT_OVERLAP: f32 = 1.0;
        let hband_x0 = if left_corner {
            (center_x - TANGENT_OVERLAP).max(x0)
        } else {
            x0
        };
        let hband_x1 = if left_corner {
            x1
        } else {
            (center_x + TANGENT_OVERLAP).min(x1)
        };
        let vband_y0 = if top_corner {
            (center_y - TANGENT_OVERLAP).max(y0)
        } else {
            y0
        };
        let vband_y1 = if top_corner {
            y1
        } else {
            (center_y + TANGENT_OVERLAP).min(y1)
        };
        let hband_y0 = hy0;
        let hband_y1 = hy0 + light;
        let vband_x0 = vx0;
        let vband_x1 = vx0 + light;

        let hx0 = hband_x0.round() as i32;
        let hx1 = hband_x1.round() as i32;
        let hy0_i = hband_y0.round() as i32;
        let hy1_i = hband_y1.round() as i32;
        let vx0_i = vband_x0.round() as i32;
        let vx1_i = vband_x1.round() as i32;
        let vy0_i = vband_y0.round() as i32;
        let vy1_i = vband_y1.round() as i32;

        let bounds = cell_bounds(x0, y0, (x1 - x0, y1 - y0));
        let x_start = bounds.x0;
        let x_end = bounds.x1;
        let y_start = bounds.y0;
        let y_end = bounds.y1;

        let half_stroke = light * 0.5;
        let inner = (radius - half_stroke).max(0.0);
        let outer = radius + half_stroke;
        let inner_sq = inner * inner;
        let outer_sq = outer * outer;

        let arc_min_x = if quadrant_x < 0.0 {
            center_x - outer
        } else {
            center_x
        };
        let arc_max_x = if quadrant_x < 0.0 {
            center_x
        } else {
            center_x + outer
        };
        let arc_min_y = if quadrant_y < 0.0 {
            center_y - outer
        } else {
            center_y
        };
        let arc_max_y = if quadrant_y < 0.0 {
            center_y
        } else {
            center_y + outer
        };

        const AA: usize = 8;
        let inv_aa = 1.0 / AA as f32;
        let samples = (AA * AA) as f32;
        let arc_coverage = |px: i32, py: i32| -> f32 {
            let px0 = px as f32;
            let py0 = py as f32;
            if px0 + 1.0 <= arc_min_x
                || px0 >= arc_max_x
                || py0 + 1.0 <= arc_min_y
                || py0 >= arc_max_y
            {
                return 0.0;
            }
            let mut hits = 0usize;
            for sy in 0..AA {
                let yy = py0 + (sy as f32 + 0.5) * inv_aa;
                let dy = (yy - center_y) * quadrant_y;
                if dy < 0.0 {
                    continue;
                }
                let dy_sq = dy * dy;
                if dy_sq > outer_sq {
                    continue;
                }
                for sx in 0..AA {
                    let xx = px0 + (sx as f32 + 0.5) * inv_aa;
                    let dx = (xx - center_x) * quadrant_x;
                    if dx < 0.0 {
                        continue;
                    }
                    let dist_sq = dx * dx + dy_sq;
                    if dist_sq >= inner_sq && dist_sq <= outer_sq {
                        hits += 1;
                    }
                }
            }
            hits as f32 / samples
        };

        for py in y_start..y_end {
            let mut full_run_start: Option<i32> = None;
            for px in x_start..x_end {
                let in_hband = px >= hx0 && px < hx1 && py >= hy0_i && py < hy1_i;
                let in_vband = px >= vx0_i && px < vx1_i && py >= vy0_i && py < vy1_i;
                let coverage = if in_hband || in_vband {
                    1.0
                } else {
                    arc_coverage(px, py)
                };
                if coverage >= 1.0 - 1e-4 {
                    full_run_start.get_or_insert(px);
                    continue;
                }
                if let Some(run_start) = full_run_start.take() {
                    bg_vertices.push(BgVertex {
                        origin: [run_start as f32, py as f32],
                        size: [(px - run_start) as f32, 1.0],
                        color,
                    });
                }
                if coverage > 0.0 {
                    bg_vertices.push(BgVertex {
                        origin: [px as f32, py as f32],
                        size: [1.0, 1.0],
                        color: [color[0], color[1], color[2], color[3] * coverage],
                    });
                }
            }
            if let Some(run_start) = full_run_start {
                bg_vertices.push(BgVertex {
                    origin: [run_start as f32, py as f32],
                    size: [(x_end - run_start) as f32, 1.0],
                    color,
                });
            }
        }
        true
    }

    /// True when a shaped-row glyph represents a single-cell mask or symbol.
    /// These glyphs stay on the per-cell path instead of joining a shaped run.
    fn is_standalone_cell_symbol(glyph: &CachedRowGlyph, cells: &[Cell]) -> bool {
        let col = glyph.logical_col;
        glyph.logical_end_col <= col.saturating_add(1)
            && Self::cluster_grid_width(cells, col) == 1
            && cells
                .get(col)
                .is_some_and(|cell| Self::is_symbol_or_pua(cell.ch))
    }

    /// Computes per-glyph horizontal placement for shaped rows.
    ///
    /// Consecutive glyphs with the same BiDi embedding level form one shaped
    /// run. RTL / Perso-Arabic runs are fitted into the grid cells allocated to
    /// that run by the row BiDi map by scaling the shaper's relative positions
    /// and glyph widths together (preserving cursive connections). Single-cell
    /// mask/symbol glyphs break out of shaped runs so repeated `●` cells can
    /// never be merged or stretched with overlapping advances. Otherwise a
    /// glyph stays on the existing monospace cell-grid path. Glyphs in trailing
    /// blank cells are filtered out so they do not inflate run extents.
    fn complex_run_placements(
        glyphs: &[CachedRowGlyph],
        cells: &[Cell],
        bidi_map: &BidiMap,
        pane_x: f32,
        glyph_wh: (f32, f32),
    ) -> Vec<Option<RunPlacement>> {
        let mut placements = vec![None; glyphs.len()];
        let content_cols = cells
            .iter()
            .rposition(|c| c.ch != ' ' && c.ch != '\0' && c.ch != WIDE_CONT)
            .map_or(0, |i| i + 1);
        if content_cols == 0 {
            return placements;
        }

        let mut i = 0usize;
        while i < glyphs.len() {
            if glyphs[i].logical_col >= content_cols {
                i += 1;
                continue;
            }
            if Self::is_standalone_cell_symbol(&glyphs[i], cells) {
                let visual = bidi_map.logical_to_visual_col(glyphs[i].logical_col);
                placements[i] = Some(RunPlacement {
                    alloc_x: pane_x + visual as f32 * glyph_wh.0,
                    scale_x: 1.0,
                    natural_min: glyphs[i].layout_x,
                    shaped: false,
                });
                i += 1;
                continue;
            }
            let level = glyphs[i].level;
            let start = i;
            i += 1;
            while i < glyphs.len()
                && glyphs[i].logical_col < content_cols
                && glyphs[i].level == level
                && !Self::is_standalone_cell_symbol(&glyphs[i], cells)
            {
                i += 1;
            }
            let group = &glyphs[start..i];
            if group.is_empty() {
                continue;
            }

            let mut natural_min = f32::INFINITY;
            let mut natural_max = f32::NEG_INFINITY;
            let mut fallback_min = f32::INFINITY;
            let mut fallback_max = f32::NEG_INFINITY;
            let mut vis_start = usize::MAX;
            let mut vis_end = 0usize;
            let mut shaped = level.is_rtl();
            for glyph in group {
                let g_start = glyph.layout_x;
                let g_end = glyph.layout_x + glyph.advance;
                fallback_min = fallback_min.min(g_start);
                fallback_max = fallback_max.max(g_end);
                if glyph.advance.abs() > f32::EPSILON {
                    natural_min = natural_min.min(g_start);
                    natural_max = natural_max.max(g_end);
                }
                let col = glyph.logical_col;
                let end_col = glyph.logical_end_col.max(col.saturating_add(1));
                for cluster_col in col..end_col {
                    if cells
                        .get(cluster_col)
                        .is_some_and(|cell| cell.ch == WIDE_CONT)
                    {
                        continue;
                    }
                    let visual = bidi_map.logical_to_visual_col(cluster_col);
                    let grid_w = Self::cluster_grid_width(cells, cluster_col);
                    vis_start = vis_start.min(visual);
                    vis_end = vis_end.max(visual + grid_w);
                }
                if cells
                    .get(col)
                    .is_some_and(|cell| is_perso_arabic_char(cell.ch))
                {
                    shaped = true;
                }
            }
            if !natural_min.is_finite() || !natural_max.is_finite() {
                natural_min = fallback_min;
                natural_max = fallback_max;
            }
            if !natural_min.is_finite() {
                natural_min = 0.0;
                natural_max = 0.0;
            }
            if vis_start == usize::MAX {
                continue;
            }
            let alloc_x = pane_x + vis_start as f32 * glyph_wh.0;
            let alloc_w = vis_end.saturating_sub(vis_start) as f32 * glyph_wh.0;
            let natural_w = (natural_max - natural_min).max(0.0);
            let scale_x = if shaped && natural_w > f32::EPSILON && alloc_w > 0.0 {
                alloc_w / natural_w
            } else {
                1.0
            };
            let placement = RunPlacement {
                alloc_x,
                scale_x,
                natural_min,
                shaped,
            };
            for slot in &mut placements[start..i] {
                *slot = Some(placement);
            }
        }
        placements
    }

    /// Emits a glyph at its shaper-derived position (including HarfBuzz
    /// `x_offset` / `y_offset`) with an optional horizontal run scale. Unlike
    /// the monospace cell path this does not vertically shrink or clamp the
    /// glyph to the row box, so Arabic/Persian dots and diacritics keep their
    /// true vertical metrics.
    fn emit_positioned_glyph_quad(
        meta: Glyph,
        placement: RunPlacement,
        glyph: &CachedRowGlyph,
        baseline_y: f32,
        row_y: f32,
        fg_color: [f32; 4],
        out: &mut Vec<GlyphVertex>,
    ) {
        let src_w = meta.size[0] as f32;
        let src_h = meta.size[1] as f32;
        if src_w <= 0.0 || src_h <= 0.0 {
            return;
        }
        let scale_x = placement.scale_x;
        let draw_w = (src_w * scale_x).max(0.01);
        let draw_h = src_h;
        let gx = placement.alloc_x
            + (glyph.phys_x as f32 + meta.offset[0] as f32 - placement.natural_min) * scale_x;
        let gy = row_y + baseline_y + glyph.phys_y as f32 - meta.offset[1] as f32;
        if !gx.is_finite() || !gy.is_finite() || !draw_w.is_finite() || !draw_h.is_finite() {
            return;
        }
        let (color, flags) = if meta.is_color {
            ([1.0, 1.0, 1.0, fg_color[3]], [1.0, 0.0, 0.0, 0.0])
        } else {
            (fg_color, [0.0, 0.0, 0.0, 0.0])
        };
        out.push(GlyphVertex {
            origin: [gx, gy],
            size: [draw_w, draw_h],
            uv: meta.uv,
            color,
            flags,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_cached_glyphs(
        cached: &CachedGlyphs,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        cells: &[Cell],
        bidi_map: &BidiMap,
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
        let sel_bg: [f32; 4] = (&theme.surface.selection.background).into();
        let baseline_y = primary_baseline_y.unwrap_or(cached.baseline_y);
        let placements =
            Self::complex_run_placements(&cached.glyphs, cells, bidi_map, pane_x, glyph_wh);

        for (glyph_idx, glyph) in cached.glyphs.iter().enumerate() {
            let Some(placement) = placements.get(glyph_idx).copied().flatten() else {
                continue;
            };
            let abs_col = glyph.logical_col;
            let visual_col = bidi_map.logical_to_visual_col(abs_col);
            let cell = cells.get(abs_col).copied().unwrap_or(Cell::BLANK);
            let cell_selected =
                selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
            let (base_fg, base_bg) = Self::resolve_cell_colors(theme, &cell);
            let fg = if cell_selected { sel_fg } else { base_fg };
            let block_bg = if cell_selected { sel_bg } else { base_bg };
            let cell_x = pane_x + visual_col as f32 * glyph_wh.0;

            if Self::draw_block_char(cell.ch, cell_x, row_y, glyph_wh, fg, block_bg, bg_vertices) {
                continue;
            }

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

            if Self::draw_braille_char(cell.ch, cell_x, row_y, glyph_wh, scale_factor, fg, out) {
                continue;
            }

            let Some(meta) = atlas.get(queue, font_system, glyph.cache_key) else {
                continue;
            };
            let grid_w = Self::cluster_grid_width(cells, abs_col);
            let single_cell_symbol = grid_w == 1 && Self::is_symbol_or_pua(cell.ch);
            if placement.shaped && !single_cell_symbol {
                Self::emit_positioned_glyph_quad(
                    meta, placement, glyph, baseline_y, row_y, fg, out,
                );
                continue;
            }
            let is_wide = grid_w > 1;
            let narrow_width_limit =
                Self::narrow_width_limit(cells, abs_col, glyph_wh.0, grid_w, glyph.constrain_width);
            Self::emit_glyph_quad(
                meta,
                baseline_y,
                cell_x,
                row_y,
                glyph_wh,
                is_wide,
                narrow_width_limit,
                fg,
                out,
            );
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

    /// Returns the pixel-snapped dash length for one physical cell. Ghostty's
    /// dashed-underline sprite splits a cell into stripes of `width / 3 + 1`;
    /// at the cell boundary the even stripe and the next cell's even stripe
    /// join into the longer steady-state run (`width - stripe`). Using that
    /// same length for every period keeps one normalized duty cycle and gap.
    fn dashed_underline_dash_width(cell_width: f32) -> f32 {
        let cell_width = cell_width.round().max(1.0);
        let stripe = (cell_width / 3.0).floor() + 1.0;
        stripe.max(cell_width - stripe).clamp(1.0, cell_width)
    }

    fn push_dashed_quad(
        glyph_vertices: &mut Vec<GlyphVertex>,
        start: f32,
        end: f32,
        color: [f32; 4],
        y: f32,
        height: f32,
    ) {
        if end <= start {
            return;
        }
        glyph_vertices.push(GlyphVertex {
            origin: [start, y],
            size: [end - start, height],
            uv: [0.0; 4],
            color,
            // Pixel-snapped solid quad; the run-level dashed pattern is laid
            // out on the CPU.
            flags: [0.0, 1.0, 0.0, 0.0],
        });
    }

    /// Emits a dashed underline run with one continuous phase across cells.
    /// The phase is offset symmetrically so partial dashes cover both word
    /// edges while all interior gaps stay uniform. Every cell clips the same
    /// run-level pattern, so SGR 58 colors can change between cells without
    /// restarting or drifting dashes.
    #[allow(clippy::too_many_arguments)]
    fn emit_dashed_underline_run(
        glyph_vertices: &mut Vec<GlyphVertex>,
        cells: &[DashedUnderlineCell],
        run_start: f32,
        period: f32,
        dash_width: f32,
        y: f32,
        height: f32,
    ) {
        if cells.is_empty() || period <= 0.0 || dash_width <= 0.0 {
            return;
        }
        let pattern_start = run_start - (dash_width * 0.5).round();
        let mut pending: Option<(f32, f32, [f32; 4])> = None;
        for cell in cells {
            let cell_end = cell.x + cell.width;
            let mut dash_index = ((cell.x - pattern_start) / period).floor() as i64 - 1;
            loop {
                let dash_start = pattern_start + dash_index as f32 * period;
                if dash_start >= cell_end {
                    break;
                }
                let dash_end = dash_start + dash_width;
                let segment_start = dash_start.max(cell.x);
                let segment_end = dash_end.min(cell_end);
                if segment_end > segment_start {
                    // A dash can cross a cell boundary; keep one continuous
                    // quad when the SGR 58 color is unchanged and split only
                    // where the cell color actually changes.
                    match &mut pending {
                        Some((_, pending_end, pending_color))
                            if *pending_color == cell.color
                                && (segment_start - *pending_end).abs() <= 0.01 =>
                        {
                            *pending_end = segment_end;
                        },
                        _ => {
                            if let Some((start, end, color)) = pending.take() {
                                Self::push_dashed_quad(
                                    glyph_vertices,
                                    start,
                                    end,
                                    color,
                                    y,
                                    height,
                                );
                            }
                            pending = Some((segment_start, segment_end, cell.color));
                        },
                    }
                }
                dash_index += 1;
            }
        }
        if let Some((start, end, color)) = pending {
            Self::push_dashed_quad(glyph_vertices, start, end, color, y, height);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn decorations(
        bg_vertices: &mut Vec<BgVertex>,
        glyph_vertices: &mut Vec<GlyphVertex>,
        cells: &[Cell],
        extra_table: &[CellExtra],
        theme: &Theme,
        span_start: usize,
        bidi_map: &BidiMap,
        selection: Option<&Selection>,
        logical_row: usize,
        pos: (f32, f32),
        glyph_wh: (f32, f32),
        base_color: [f32; 4],
        layout: &DecorationLayout,
    ) {
        let (pane_x, row_y) = pos;
        let row_y_rounded = row_y.round();
        let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();
        let mut dashed_cells: Vec<DashedUnderlineCell> = Vec::new();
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
                scrollback::char_col_width(cell.ch)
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
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.underline_y],
                    size: [w, layout.underline_thickness],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_STRIKETHROUGH != 0 {
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.strikeout_y],
                    size: [w, layout.strikeout_thickness],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DOUBLE_UNDERLINE != 0 {
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.double_underline_top_y],
                    size: [w, layout.underline_thickness],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.double_underline_bottom_y],
                    size: [w, layout.underline_thickness],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 1.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_CURLY_UNDERLINE != 0 {
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.curly_y],
                    size: [w, layout.curly_height],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [0.0, 2.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DOTTED_UNDERLINE != 0 {
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.dotted_y],
                    size: [w, layout.dotted_height],
                    uv: [0.0; 4],
                    color: ul_color,
                    flags: [
                        0.0,
                        3.0,
                        0.0,
                        if layout.dotted_height > 0.0 {
                            w / layout.dotted_height
                        } else {
                            1.0
                        },
                    ],
                });
            }

            if flags & FLAG_DASHED_UNDERLINE != 0 {
                dashed_cells.push(DashedUnderlineCell {
                    x,
                    width: w,
                    color: ul_color,
                });
            }

            if flags & FLAG_OVERLINED != 0 {
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y_rounded + layout.overline_y],
                    size: [w, layout.overline_thickness],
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

        if !dashed_cells.is_empty() {
            dashed_cells.sort_by(|a, b| a.x.total_cmp(&b.x));
            let period = glyph_wh.0.round().max(1.0);
            let dash_width = Self::dashed_underline_dash_width(period);
            let dash_y = row_y_rounded + layout.dashed_y;
            let mut run = 0;
            while run < dashed_cells.len() {
                let run_start = dashed_cells[run].x;
                let mut run_end = run_start + dashed_cells[run].width;
                let mut next = run + 1;
                while next < dashed_cells.len() && dashed_cells[next].x <= run_end + 0.01 {
                    run_end = run_end.max(dashed_cells[next].x + dashed_cells[next].width);
                    next += 1;
                }
                Self::emit_dashed_underline_run(
                    glyph_vertices,
                    &dashed_cells[run..next],
                    run_start,
                    period,
                    dash_width,
                    dash_y,
                    layout.dashed_height,
                );
                run = next;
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
        self.os_fallback.clear();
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
                if let Some(cached) =
                    self.shape_cell(&mut font_system, metrics, ch, flags, &base_attrs)
                    && let Some(meta) = atlas.get(queue, &mut font_system, cached.cache_key)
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
                        constrain_width: cached.constrain_width,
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
/// with the configured `perso_arabic` font (`Noto Sans Arabic` by default).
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

    fn fixture_decoration_metrics() -> DecorationFontMetrics {
        DecorationFontMetrics {
            ascent: 0.984,
            descent: -0.273,
            leading: 0.0,
            underline_offset: -0.05,
            underline_thickness: 0.05,
            strikeout_offset: 0.291,
            strikeout_thickness: 0.05,
        }
    }

    #[test]
    fn decoration_layout_matches_font_metrics_across_scales() {
        // Values are derived from the fixture font metrics:
        // baseline = ((row_h - (ascent + |descent|) * font_size) / 2)
        //          + ascent * font_size
        // Underline uses Ghostty-style rounded cell metrics:
        // face_height = (ascent - descent + leading) * font_size
        // cell_height = round(face_height)
        // face_baseline = leading * font_size / 2 - descent * font_size
        // cell_baseline = round(face_baseline - (cell_height - face_height) / 2)
        // underline y = round((cell_height - cell_baseline) - underline_offset * font_size)
        //             + round(0.125 * font_size), clamped inside the row cell.
        let cases = [
            // font_size, row_h, baseline, underline_y/t, strike_y/t,
            // overline_y, double(top,bottom), curly(y,h), dotted/dashed y/t
            (
                15.0, 18.0, 14.3325, 17.0, 1.0, 10.0, 1.0, 0.0, 15.0, 17.0, 13.0, 5.0,
            ),
            (
                22.5, 27.0, 21.49875, 25.0, 2.0, 15.0, 2.0, 0.0, 21.0, 25.0, 20.0, 7.0,
            ),
            (
                30.0, 36.0, 28.665, 34.0, 2.0, 20.0, 2.0, 0.0, 30.0, 34.0, 27.0, 9.0,
            ),
            (
                45.0, 54.0, 42.9975, 51.0, 3.0, 30.0, 3.0, 0.0, 45.0, 51.0, 40.0, 14.0,
            ),
        ];
        for (
            font_size,
            row_h,
            baseline,
            ul_y,
            ul_t,
            st_y,
            st_t,
            over_y,
            double_top,
            double_bottom,
            curly_y,
            curly_h,
        ) in cases
        {
            let layout = DecorationLayout::new(font_size, row_h, fixture_decoration_metrics());
            assert!(
                (layout.baseline - baseline).abs() < 0.001,
                "baseline at {font_size}/{row_h}: {} != {baseline}",
                layout.baseline
            );
            assert_eq!(
                layout.underline_y, ul_y,
                "underline y at {font_size}/{row_h}"
            );
            assert_eq!(
                layout.underline_thickness, ul_t,
                "underline thickness at {font_size}/{row_h}"
            );
            assert_eq!(layout.strikeout_y, st_y, "strike y at {font_size}/{row_h}");
            assert_eq!(
                layout.strikeout_thickness, st_t,
                "strike thickness at {font_size}/{row_h}"
            );
            assert_eq!(
                layout.overline_y, over_y,
                "overline y at {font_size}/{row_h}"
            );
            assert_eq!(
                layout.overline_thickness, ul_t,
                "overline thickness at {font_size}/{row_h}"
            );
            assert_eq!(
                layout.double_underline_top_y, double_top,
                "double top at {font_size}/{row_h}"
            );
            assert_eq!(
                layout.double_underline_bottom_y, double_bottom,
                "double bottom at {font_size}/{row_h}"
            );
            assert_eq!(layout.curly_y, curly_y, "curly y at {font_size}/{row_h}");
            assert_eq!(
                layout.curly_height, curly_h,
                "curly h at {font_size}/{row_h}"
            );
            assert_eq!(layout.dotted_y, ul_y, "dotted y at {font_size}/{row_h}");
            assert_eq!(
                layout.dotted_height, ul_t,
                "dotted height at {font_size}/{row_h}"
            );
            assert_eq!(layout.dashed_y, ul_y, "dashed y at {font_size}/{row_h}");
            assert_eq!(
                layout.dashed_height, ul_t,
                "dashed height at {font_size}/{row_h}"
            );
            // Incremental partial repaints clear only each dirty row's own
            // cell rectangle. Any decoration crossing into the next row would
            // leave stale pixels behind after the decoration is removed.
            assert!(
                layout.underline_y + layout.underline_thickness <= row_h,
                "single underline must stay inside its row at {font_size}/{row_h}"
            );
            assert!(
                layout.double_underline_bottom_y + layout.underline_thickness <= row_h,
                "double underline must stay inside its row at {font_size}/{row_h}"
            );
            assert!(
                layout.curly_y + layout.curly_height <= row_h,
                "curly underline must stay inside its row at {font_size}/{row_h}"
            );
            assert!(
                layout.dotted_y + layout.dotted_height <= row_h,
                "dotted underline must stay inside its row at {font_size}/{row_h}"
            );
            assert!(
                layout.dashed_y + layout.dashed_height <= row_h,
                "dashed underline must stay inside its row at {font_size}/{row_h}"
            );
        }
    }

    #[test]
    fn decoration_layout_clamps_low_and_extreme_metrics_inside_row() {
        let low = DecorationFontMetrics {
            ascent: 1.0,
            descent: 0.0,
            leading: 0.0,
            underline_offset: -0.9,
            underline_thickness: 0.2,
            strikeout_offset: -0.9,
            strikeout_thickness: 0.2,
        };
        let layout = DecorationLayout::new(20.0, 20.0, low);
        assert_eq!(layout.underline_thickness, 4.0);
        assert_eq!(layout.underline_y, 16.0);
        assert_eq!(layout.strikeout_thickness, 4.0);
        assert_eq!(layout.strikeout_y, 16.0);
        assert_eq!(layout.double_underline_top_y, 8.0);
        assert_eq!(layout.double_underline_bottom_y, 16.0);
        assert!(layout.curly_y >= 0.0 && layout.curly_y + layout.curly_height <= 20.0);

        // A tiny row must clamp thickness to the row instead of producing a zero-height quad.
        let tiny = DecorationLayout::new(14.0, 0.5, fixture_decoration_metrics());
        assert_eq!(tiny.underline_thickness, 0.5);
        assert!(tiny.underline_y >= 0.0 && tiny.underline_y + tiny.underline_thickness <= 0.5);
        assert!(tiny.strikeout_y >= 0.0 && tiny.strikeout_y + tiny.strikeout_thickness <= 0.5);
        assert!(tiny.overline_y >= 0.0 && tiny.overline_y + tiny.overline_thickness <= 0.5);
        assert!(tiny.double_underline_top_y >= 0.0);
        assert!(
            tiny.double_underline_bottom_y + tiny.underline_thickness <= 0.5,
            "double underline must stay inside tiny row"
        );
        assert!(tiny.curly_y >= 0.0 && tiny.curly_y + tiny.curly_height <= 0.5);

        // Defaults match cosmic-text decoration fallbacks and remain finite.
        let d = DecorationFontMetrics::default();
        assert_eq!(d.underline_offset, -0.125);
        assert!((d.underline_thickness - 1.0 / 14.0).abs() < 1e-6);
        assert_eq!(d.strikeout_offset, 0.3);
        assert!((d.strikeout_thickness - 1.0 / 14.0).abs() < 1e-6);
        let fallback = DecorationLayout::new(15.0, 18.0, d);
        assert!(fallback.underline_y.is_finite() && fallback.curly_height >= 1.0);

        let absurd = DecorationFontMetrics {
            ascent: f32::NAN,
            descent: f32::INFINITY,
            leading: f32::NAN,
            underline_offset: f32::INFINITY,
            underline_thickness: f32::NAN,
            strikeout_offset: f32::NEG_INFINITY,
            strikeout_thickness: -1.0,
        };
        let sane = DecorationLayout::new(15.0, 18.0, absurd);
        for v in [
            sane.baseline,
            sane.underline_y,
            sane.underline_thickness,
            sane.double_underline_top_y,
            sane.double_underline_bottom_y,
            sane.strikeout_y,
            sane.strikeout_thickness,
            sane.overline_y,
            sane.overline_thickness,
            sane.curly_y,
            sane.curly_height,
            sane.dotted_y,
            sane.dotted_height,
            sane.dashed_y,
            sane.dashed_height,
        ] {
            assert!(
                v.is_finite(),
                "layout field must stay finite with absurd metrics"
            );
        }
        assert!(sane.underline_y >= 0.0 && sane.underline_y + sane.underline_thickness <= 18.0);
    }

    #[test]
    fn decoration_underline_clamps_to_cell_bottom_and_keeps_descender_room() {
        let metrics = fixture_decoration_metrics();

        // Fixture at 30px (15pt @2x): baseline is 28.665px, Ghostty's
        // font-metric rounding puts the underline at 32px, and Navix lowers
        // the underline family to the bottom of the row at 34px without
        // crossing into the next row.
        let layout = DecorationLayout::new(30.0, 36.0, metrics);
        assert_eq!(layout.underline_y, 34.0);
        assert_eq!(layout.underline_thickness, 2.0);
        assert!(
            layout.underline_y - layout.baseline >= 5.0,
            "lowered underline must still sit clearly below the glyph baseline"
        );
        assert_eq!(layout.underline_y + layout.underline_thickness, 36.0);
        assert_eq!(layout.dotted_y, layout.underline_y);
        assert_eq!(layout.dashed_y, layout.underline_y);
        assert_eq!(layout.double_underline_top_y, 30.0);
        assert_eq!(layout.double_underline_bottom_y, 34.0);
        assert!(layout.double_underline_bottom_y + layout.underline_thickness <= 36.0);
        assert_eq!(layout.curly_y, 27.0);
        assert_eq!(layout.curly_y + layout.curly_height, 36.0);

        // A row shorter than the font-metric underline position must clamp
        // every underline variant inside the cell bounds.
        let clamped = DecorationLayout::new(30.0, 20.0, metrics);
        assert_eq!(clamped.underline_thickness, 2.0);
        assert_eq!(clamped.underline_y, 18.0);
        assert_eq!(clamped.underline_y + clamped.underline_thickness, 20.0);
        assert_eq!(clamped.double_underline_top_y, 14.0);
        assert_eq!(clamped.double_underline_bottom_y, 18.0);
        assert!(clamped.double_underline_bottom_y + clamped.underline_thickness <= 20.0);
        assert_eq!(clamped.curly_y, 15.0);
        assert!(clamped.curly_y + clamped.curly_height <= 20.0);
    }

    #[test]
    fn decoration_vertices_use_metric_layout_and_pass_dotted_aspect() {
        let theme = Theme::default_dark();
        let layout = DecorationLayout::new(15.0, 18.0, fixture_decoration_metrics());
        let fg = [0.25, 0.5, 0.75, 1.0];
        let row_y = 100.4_f32;
        let glyph_wh = (9.0_f32, 18.0_f32);

        let emit = |flags: u16, glyph_wh: (f32, f32)| {
            let cells = vec![Cell {
                ch: 'a',
                fg: 0,
                bg: 0,
                flags,
                extra_index: 0,
            }];
            let bidi = bidi::map_row(&cells);
            let mut bg = Vec::new();
            let mut glyphs = Vec::new();
            TermShaper::decorations(
                &mut bg,
                &mut glyphs,
                &cells,
                &[],
                &theme,
                0,
                &bidi,
                None,
                0,
                (0.0, row_y),
                glyph_wh,
                fg,
                &layout,
            );
            (bg, glyphs)
        };

        let (_, v) = emit(FLAG_UNDERLINE, glyph_wh);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].origin, [0.0, 117.0]);
        assert_eq!(v[0].size, [9.0, 1.0]);
        assert_eq!(v[0].flags, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(v[0].color, fg);

        let (_, v) = emit(FLAG_STRIKETHROUGH, glyph_wh);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].origin, [0.0, 110.0]);
        assert_eq!(v[0].size, [9.0, 1.0]);

        let (_, v) = emit(FLAG_DOUBLE_UNDERLINE, glyph_wh);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].origin, [0.0, 115.0]);
        assert_eq!(v[1].origin, [0.0, 117.0]);
        assert_eq!(v[0].size, [9.0, 1.0]);
        assert_eq!(v[1].size, [9.0, 1.0]);

        let (_, v) = emit(FLAG_CURLY_UNDERLINE, glyph_wh);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].origin, [0.0, 113.0]);
        assert_eq!(v[0].size, [9.0, 5.0]);
        assert_eq!(v[0].flags, [0.0, 2.0, 0.0, 0.0]);

        let (_, v) = emit(FLAG_DOTTED_UNDERLINE, glyph_wh);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].origin, [0.0, 117.0]);
        assert_eq!(v[0].size, [9.0, 1.0]);
        assert_eq!(v[0].flags, [0.0, 3.0, 0.0, 9.0]);

        let _ = emit(FLAG_DOTTED_UNDERLINE, (9.0, 36.0));
        let tall_layout = DecorationLayout::new(30.0, 36.0, fixture_decoration_metrics());
        let mut cells = vec![Cell {
            ch: 'a',
            fg: 0,
            bg: 0,
            flags: FLAG_DOTTED_UNDERLINE,
            extra_index: 0,
        }];
        let bidi = bidi::map_row(&cells);
        let mut bg = Vec::new();
        let mut tall = Vec::new();
        TermShaper::decorations(
            &mut bg,
            &mut tall,
            &cells,
            &[],
            &theme,
            0,
            &bidi,
            None,
            0,
            (0.0, row_y),
            (9.0, 36.0),
            fg,
            &tall_layout,
        );
        assert_eq!(tall.len(), 1);
        assert_eq!(tall[0].flags[3], 9.0 / 2.0);
        cells.clear();

        let (_, v) = emit(FLAG_DASHED_UNDERLINE, glyph_wh);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].origin, [0.0, 117.0]);
        assert_eq!(v[0].size, [2.0, 1.0]);
        assert_eq!(v[0].flags, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(v[1].origin, [6.0, 117.0]);
        assert_eq!(v[1].size, [3.0, 1.0]);
        assert_eq!(v[1].flags, [0.0, 1.0, 0.0, 0.0]);

        let (_, v) = emit(FLAG_OVERLINED, glyph_wh);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].origin, [0.0, 100.0]);
        assert_eq!(v[0].size, [9.0, 1.0]);

        // Framed stays unchanged: four opaque background rects covering the row.
        let (bg, v) = emit(FLAG_FRAMED, glyph_wh);
        assert!(v.is_empty());
        assert_eq!(bg.len(), 4);
        assert_eq!(bg[0].origin, [0.0, 100.0]);
    }

    #[test]
    fn dashed_underline_uses_run_normalized_pixel_snapped_dashes() {
        let theme = Theme::default_dark();
        let row_y = 100.4_f32;
        let fg = [0.25, 0.5, 0.75, 0.5];

        let emit = |glyph_wh: (f32, f32),
                    layout: &DecorationLayout,
                    cells: &[Cell],
                    pane_x: f32|
         -> Vec<GlyphVertex> {
            let bidi = bidi::map_row(cells);
            let mut bg = Vec::new();
            let mut glyphs = Vec::new();
            TermShaper::decorations(
                &mut bg,
                &mut glyphs,
                cells,
                &[],
                &theme,
                0,
                &bidi,
                None,
                0,
                (pane_x, row_y),
                glyph_wh,
                fg,
                layout,
            );
            glyphs
        };
        let make_cells = |flags| {
            (0..3)
                .map(|_| Cell {
                    ch: 'a',
                    fg: 0,
                    bg: 0,
                    flags,
                    extra_index: 0,
                })
                .collect::<Vec<_>>()
        };

        let cases = [
            // physical cell w/h, layout, underline y/thickness, run segments
            // (offset from run start, width)
            (
                9.0_f32,
                18.0_f32,
                DecorationLayout::new(15.0, 18.0, fixture_decoration_metrics()),
                17.0_f32,
                1.0_f32,
                &[(0.0, 2.0), (6.0, 5.0), (15.0, 5.0), (24.0, 3.0)][..],
            ),
            (
                18.0,
                36.0,
                DecorationLayout::new(30.0, 36.0, fixture_decoration_metrics()),
                34.0,
                2.0,
                &[(0.0, 5.0), (12.0, 11.0), (30.0, 11.0), (48.0, 6.0)][..],
            ),
            (
                27.0,
                54.0,
                DecorationLayout::new(45.0, 54.0, fixture_decoration_metrics()),
                51.0,
                3.0,
                &[(0.0, 8.0), (18.0, 17.0), (45.0, 17.0), (72.0, 9.0)][..],
            ),
        ];
        for (cell_w, cell_h, layout, ul_y, thickness, expected) in cases {
            let run_width = 3.0 * cell_w;
            let dashed_cells = make_cells(FLAG_DASHED_UNDERLINE);
            let dashed = emit((cell_w, cell_h), &layout, &dashed_cells, 16.0);
            let solid_cells = make_cells(FLAG_UNDERLINE);
            let solid = emit((cell_w, cell_h), &layout, &solid_cells, 16.0);
            assert_eq!(
                dashed.len(),
                expected.len(),
                "normalized run segment count at cell width {cell_w}"
            );
            assert_eq!(solid.len(), 3);
            for (dash, &(offset, width)) in dashed.iter().zip(expected) {
                assert_eq!(
                    dash.origin,
                    [16.0 + offset, row_y.round() + ul_y],
                    "run segment at offset {offset} for cell width {cell_w}"
                );
                assert_eq!(
                    dash.size,
                    [width, thickness],
                    "run segment at offset {offset} for cell width {cell_w}"
                );
                assert_eq!(dash.flags, [0.0, 1.0, 0.0, 0.0]);
                assert_eq!(dash.color, fg);
                assert_eq!(dash.origin[1], solid[0].origin[1]);
                assert_eq!(dash.size[1], solid[0].size[1]);
            }
            assert_eq!(
                dashed.first().unwrap().origin[0],
                16.0,
                "dash run must cover the left edge of the word"
            );
            assert_eq!(
                dashed.last().map(|v| v.origin[0] + v.size[0]),
                Some(16.0 + run_width),
                "dash run must cover the right edge of the word"
            );
            let full_dash = expected
                .iter()
                .map(|&(_, width)| width)
                .fold(0.0_f32, f32::max);
            for pair in dashed.windows(2) {
                let gap = pair[1].origin[0] - (pair[0].origin[0] + pair[0].size[0]);
                assert_eq!(
                    gap,
                    cell_w - full_dash,
                    "all dashes in a run must keep one normalized gap width"
                );
            }
        }

        // A double-width cell is two grid columns and must keep the same
        // run-normalized period rather than stretching or stuttering one dash.
        let wide_cells = vec![
            Cell {
                ch: '界',
                fg: 0,
                bg: 0,
                flags: FLAG_DASHED_UNDERLINE,
                extra_index: 0,
            },
            Cell {
                ch: WIDE_CONT,
                fg: 0,
                bg: 0,
                flags: FLAG_DASHED_UNDERLINE,
                extra_index: 0,
            },
        ];
        let layout = DecorationLayout::new(30.0, 36.0, fixture_decoration_metrics());
        let wide = emit((18.0, 36.0), &layout, &wide_cells, 16.0);
        assert_eq!(wide.len(), 3);
        let expected_wide = [(0.0, 5.0), (12.0, 11.0), (30.0, 6.0)];
        for (dash, &(offset, width)) in wide.iter().zip(expected_wide.iter()) {
            assert_eq!(dash.origin, [16.0 + offset, row_y.round() + 34.0]);
            assert_eq!(dash.size, [width, 2.0]);
        }
        assert_eq!(
            wide.last().map(|v| v.origin[0] + v.size[0]),
            Some(16.0 + 36.0)
        );
    }

    #[test]
    fn dashed_underline_run_normalizes_phase_and_duty_across_colored_cells() {
        let theme = Theme::default_dark();
        let layout = DecorationLayout::new(30.0, 36.0, fixture_decoration_metrics());
        let red = scrollback::encode_rgb(255, 0, 0);
        let blue = scrollback::encode_rgb(0, 0, 255);
        let expected_red = TermShaper::resolve_color(&theme, red, true);
        let expected_blue = TermShaper::resolve_color(&theme, blue, true);
        let extra = vec![
            CellExtra {
                underline_color: red,
                ..Default::default()
            },
            CellExtra {
                underline_color: blue,
                ..Default::default()
            },
        ];
        let cells = (0..6)
            .map(|i| Cell {
                ch: 'a',
                fg: 0,
                bg: 0,
                flags: FLAG_DASHED_UNDERLINE,
                extra_index: if i < 3 { 1 } else { 2 },
            })
            .collect::<Vec<_>>();
        let bidi = bidi::map_row(&cells);
        let mut bg = Vec::new();
        let mut glyphs = Vec::new();

        // 9.4px gives rounded cell bounds 16..25, 25..35, 35..44, 44..54,
        // 54..63, 63..72. A run-level 9px period (dash 5px) must keep one
        // phase across these cell boundaries, clip cleanly at the SGR 58
        // color change, and cover both edges of the word.
        TermShaper::decorations(
            &mut bg,
            &mut glyphs,
            &cells,
            &extra,
            &theme,
            0,
            &bidi,
            None,
            0,
            (16.0, 100.0),
            (9.4, 36.0),
            [1.0; 4],
            &layout,
        );

        let actual = glyphs
            .iter()
            .map(|v| (v.origin[0], v.size[0], v.origin[1], v.size[1], v.color))
            .collect::<Vec<_>>();
        let expected = [
            (16.0, 2.0, expected_red),
            (22.0, 5.0, expected_red),
            (31.0, 5.0, expected_red),
            (40.0, 4.0, expected_red),
            (44.0, 1.0, expected_blue),
            (49.0, 5.0, expected_blue),
            (58.0, 5.0, expected_blue),
            (67.0, 5.0, expected_blue),
        ]
        .map(|(x, width, color)| (x, width, 134.0, 2.0, color));
        assert_eq!(
            actual, expected,
            "dash phase, duty cycle, and SGR 58 colors must stay normalized across the run"
        );
        assert_eq!(
            glyphs.first().map(|v| v.origin[0]),
            Some(16.0),
            "dashed run must start at the left edge of the word"
        );
        assert_eq!(
            glyphs.last().map(|v| v.origin[0] + v.size[0]),
            Some(72.0),
            "dashed pattern must continue through the final cell"
        );
        assert!(
            glyphs.iter().all(|v| v.flags == [0.0, 1.0, 0.0, 0.0]),
            "every normalized dash segment must render as a snapped solid quad"
        );
    }

    #[test]
    fn colored_underlines_use_lowered_layout_for_single_and_dashed() {
        let theme = Theme::default_dark();
        let layout = DecorationLayout::new(30.0, 36.0, fixture_decoration_metrics());
        let red = scrollback::encode_rgb(255, 0, 0);
        let expected_color = TermShaper::resolve_color(&theme, red, true);

        for (flags, expected_segments) in [
            (FLAG_UNDERLINE, &[(0.0, 18.0)][..]),
            (FLAG_DASHED_UNDERLINE, &[(0.0, 5.0), (12.0, 6.0)][..]),
        ] {
            let cells = vec![Cell {
                ch: 'a',
                fg: 0,
                bg: 0,
                flags,
                extra_index: 1,
            }];
            let extra = vec![CellExtra {
                underline_color: red,
                ..Default::default()
            }];
            let bidi = bidi::map_row(&cells);
            let mut bg = Vec::new();
            let mut glyphs = Vec::new();
            TermShaper::decorations(
                &mut bg,
                &mut glyphs,
                &cells,
                &extra,
                &theme,
                0,
                &bidi,
                None,
                0,
                (10.0, 100.0),
                (18.0, 36.0),
                [1.0; 4],
                &layout,
            );
            assert_eq!(glyphs.len(), expected_segments.len());
            for (glyph, &(offset, width)) in glyphs.iter().zip(expected_segments.iter()) {
                assert_eq!(glyph.origin, [10.0 + offset, 134.0]);
                assert_eq!(glyph.size, [width, 2.0]);
                assert_eq!(glyph.color, expected_color);
                assert_eq!(glyph.flags, [0.0, 1.0, 0.0, 0.0]);
            }
        }
    }

    #[test]
    fn decoration_shader_matches_layout_geometry() {
        let src = include_str!("../../../shaders/term/glyph.wgsl");
        assert!(
            !src.contains("dashed_underline_mask"),
            "dashed underline must use pixel-snapped geometry instead of a fragment mask"
        );
        assert!(
            !src.contains("period = 2.0"),
            "dashed period 2.0 makes dashes nearly solid"
        );
        assert!(
            !src.contains("period = 0.5") && !src.contains("fwidth(x_phase)"),
            "dashed phase must not use unscaled fragment coordinates or fwidth(fract())"
        );
        assert!(
            src.contains("dotted_underline_mask(in.local_uv, in.flags.w)"),
            "dotted mask must receive cell aspect from flags.w"
        );
        assert!(
            !src.contains("step(0.375, local_uv.y)") && !src.contains("step(0.35, local_uv.y)"),
            "vertical masks would shrink decoration quad height"
        );
        assert!(
            src.contains("0.5 + wave_offset"),
            "curly wave must be centered in its quad"
        );
        assert!(
            !src.contains("0.65 + wave_offset"),
            "old curly wave center would misalign underline"
        );
    }

    #[test]
    fn styled_attrs_keeps_regular_weight_for_dim_flag() {
        let base = Attrs::new().family(Family::Name("JetBrains Mono"));

        let dim = TermShaper::styled_attrs(&base, FLAG_DIM);
        assert_eq!(dim.weight, Weight::NORMAL);
        assert_eq!(dim.style, Style::Normal);

        let bold_italic_dim = TermShaper::styled_attrs(&base, FLAG_BOLD | FLAG_ITALIC | FLAG_DIM);
        assert_eq!(bold_italic_dim.weight, Weight::BOLD);
        assert_eq!(bold_italic_dim.style, Style::Italic);
    }

    #[test]
    fn default_jetbrains_mono_styles_use_bundled_faces() {
        use crate::manifest::{Config, Spec as _};

        let mut config = Config::default();
        config.mutate();
        let base_attrs = config.terminal.font_family.attrs();
        let mut font_system = config.terminal.font_family.font_system().borrow_mut();
        let metrics = Metrics::new(15.0, 18.0);
        let mut shaper = TermShaper::default();
        let cases = [
            (0, "JetBrainsMono-Regular", Weight::NORMAL),
            (FLAG_BOLD, "JetBrainsMono-Bold", Weight::BOLD),
            (FLAG_ITALIC, "JetBrainsMono-Italic", Weight::NORMAL),
            (
                FLAG_BOLD | FLAG_ITALIC,
                "JetBrainsMono-BoldItalic",
                Weight::BOLD,
            ),
        ];

        for (flags, expected_ps_name, expected_weight) in cases {
            let shaped = shaper
                .shape_cell(&mut font_system, metrics, 'M', flags, &base_attrs)
                .expect("bundled JetBrains Mono style must shape");
            assert_eq!(shaped.cache_key.font_weight, expected_weight);
            assert!(!shaped.constrain_width);
            let face = font_system
                .db()
                .face(shaped.cache_key.font_id)
                .expect("shaped face must exist");
            assert_eq!(face.post_script_name, expected_ps_name);
            assert!(
                matches!(face.source, fontdb::Source::Binary(_)),
                "default style {expected_ps_name} must use embedded font bytes"
            );
        }
    }

    #[test]
    fn rich_shaping_dim_hint_keeps_primary_regular_monospace_advance() {
        use crate::manifest::{Config, Spec as _};

        let mut config = Config::default();
        config.mutate();
        let base_attrs = config.terminal.font_family.attrs();
        let regular_attrs = TermShaper::styled_attrs(&base_attrs, 0);
        let dim_attrs = TermShaper::styled_attrs(&base_attrs, FLAG_DIM);
        let mut font_system = config.terminal.font_family.font_system().borrow_mut();
        let metrics = Metrics::new(15.0, 18.0);

        let (primary_font_id, primary_advance) = {
            let mut measure = Buffer::new(&mut font_system, metrics);
            measure.set_text("M", &base_attrs, Shaping::Advanced, None);
            measure.shape_until_scroll(&mut font_system, false);
            let glyph = &measure
                .layout_runs()
                .next()
                .expect("primary glyph run")
                .glyphs[0];
            (glyph.font_id, glyph.w)
        };

        let cases = [
            (
                "->  =>  !=  ===  <=  >=  ::",
                "joined, if the font has them",
            ),
            ("|👍|👍🏽|🇬🇧|👨‍👩‍👧|", "four glyphs, bars on ruler"),
        ];
        for (text, hint) in cases {
            let mut buffer = Buffer::new(&mut font_system, metrics);
            buffer.set_rich_text(
                [(text, regular_attrs.clone()), (hint, dim_attrs.clone())],
                &Attrs::new(),
                Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(&mut font_system, false);
            let run = buffer.layout_runs().next().expect("rich text run");
            let hint_glyphs: Vec<_> = run
                .glyphs
                .iter()
                .filter(|glyph| glyph.start >= text.len())
                .collect();
            assert!(!hint_glyphs.is_empty(), "hint must produce glyphs");
            for glyph in hint_glyphs {
                assert_eq!(
                    glyph.font_id,
                    primary_font_id,
                    "dim hint {:?} must stay in primary monospace font",
                    &run.text[glyph.start..glyph.end]
                );
                assert_eq!(
                    glyph.font_weight,
                    Weight::NORMAL,
                    "dim must not thin hint glyph {:?}",
                    &run.text[glyph.start..glyph.end]
                );
                assert!(
                    (glyph.w - primary_advance).abs() < 0.01,
                    "dim hint glyph {:?} width {} != primary advance {}",
                    &run.text[glyph.start..glyph.end],
                    glyph.w,
                    primary_advance
                );
            }
        }
    }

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
    fn narrow_glyphs_never_bleed_into_the_row_below() {
        let fg = [1.0; 4];
        for scale in [1.0f32, 1.5, 2.0, 3.0] {
            let box_h = (18.0 * scale).round();
            let row_y = 100.0 * scale;
            let top = row_y.round();
            let bottom = (row_y + box_h).round();
            // Rasterized fallback glyph taller than the cell line height.
            let meta = Glyph::for_test(
                [0.0, 0.0, 0.1, 1.0],
                [0, 0],
                [10, (box_h + 5.0 * scale).round() as u32],
                false,
            );
            let mut out = Vec::new();
            TermShaper::emit_glyph_quad(
                meta,
                box_h * 0.85,
                0.0,
                row_y,
                (10.0 * scale, box_h),
                false,
                None,
                fg,
                &mut out,
            );
            assert_eq!(out.len(), 1);
            assert!(
                out[0].origin[1] >= top,
                "glyph bleeds above row at scale {scale}"
            );
            assert!(
                out[0].origin[1] + out[0].size[1] <= bottom,
                "glyph bleeds below row at scale {scale}: {} > {bottom}",
                out[0].origin[1] + out[0].size[1]
            );
        }
    }

    #[test]
    fn symbol_width_limit_only_clamps_before_non_empty_cells() {
        let cell = |ch| Cell { ch, ..Cell::BLANK };

        let trailing_space = [cell('\u{f09b}'), Cell::BLANK];
        assert_eq!(
            TermShaper::narrow_symbol_width_limit(&trailing_space, 0, 18.0),
            None,
            "symbols followed by whitespace may overflow into the space cell"
        );

        let trailing_nul = [cell('\u{f09b}'), cell('\0')];
        assert_eq!(
            TermShaper::narrow_symbol_width_limit(&trailing_nul, 0, 18.0),
            None,
            "symbols followed by an unwritten cell may overflow into it"
        );

        let non_empty = [cell('\u{f09b}'), cell('x')];
        assert_eq!(
            TermShaper::narrow_symbol_width_limit(&non_empty, 0, 18.0),
            Some(18.0),
            "symbols followed by a non-empty cell must fit in one cell"
        );

        let row_end = [cell('\u{f09b}')];
        assert_eq!(
            TermShaper::narrow_symbol_width_limit(&row_end, 0, 18.0),
            Some(18.0),
            "symbols at the end of a row have no trailing cell to overflow into"
        );

        let ordinary = [cell('a'), cell('x')];
        assert_eq!(
            TermShaper::narrow_symbol_width_limit(&ordinary, 0, 18.0),
            None,
            "ordinary narrow glyphs keep the existing height-only fit"
        );
    }

    #[test]
    fn mask_dots_are_clamped_to_single_cells_with_padding() {
        let fg = [1.0; 4];
        let cells: Vec<Cell> = "●●●●●●●●"
            .chars()
            .map(|ch| Cell { ch, ..Cell::BLANK })
            .collect();

        for scale in [1.0f32, 1.5, 2.0, 3.0] {
            let cell_w = (9.0 * scale).round();
            let cell_h = (18.0 * scale).round();
            let glyph_wh = (cell_w, cell_h);
            let row_y = 40.0;
            let baseline_y = cell_h * 0.8;
            // JetBrains Mono U+25CF has a 600-unit advance but a 620-unit
            // raster extent with a negative left bearing, so at cell size its
            // bitmap is wider than one grid cell.
            let src_w = (cell_w * 620.0 / 600.0).ceil() as u32;
            let src_h = src_w.saturating_sub(1);
            let meta = Glyph::for_test(
                [0.0, 0.0, 0.1, 1.0],
                [-1, src_w as i32],
                [src_w, src_h],
                false,
            );
            let mut out = Vec::new();
            for (col, _) in cells.iter().enumerate() {
                let limit = TermShaper::narrow_width_limit(&cells, col, glyph_wh.0, 1, false);
                assert!(
                    limit.is_some(),
                    "primary-font mask glyphs must still be width-clamped as symbols"
                );
                TermShaper::emit_glyph_quad(
                    meta,
                    baseline_y,
                    col as f32 * cell_w,
                    row_y,
                    glyph_wh,
                    false,
                    limit,
                    fg,
                    &mut out,
                );
            }
            assert_eq!(out.len(), cells.len());
            for (col, quad) in out.iter().enumerate() {
                let left = col as f32 * cell_w;
                let right = left + cell_w;
                assert!(
                    quad.origin[0] >= left - 0.01,
                    "dot {col} leaked left of its cell: {} < {left}",
                    quad.origin[0]
                );
                assert!(
                    quad.origin[0] + quad.size[0] <= right + 0.01,
                    "dot {col} leaked right of its cell: {} > {right}",
                    quad.origin[0] + quad.size[0]
                );
                let center = quad.origin[0] + quad.size[0] * 0.5;
                let cell_center = left + cell_w * 0.5;
                assert!(
                    (center - cell_center).abs() <= 0.6,
                    "dot {col} is not centered in its cell: {center} vs {cell_center}"
                );
                assert_eq!(
                    quad.origin[1].fract(),
                    0.0,
                    "fitted glyph origin must land on a physical pixel row"
                );
                assert_eq!(
                    quad.size[1].fract(),
                    0.0,
                    "fitted glyph height must be pixel-snapped so the bottom is not cut"
                );
                assert!(
                    quad.origin[1] >= row_y && quad.origin[1] + quad.size[1] <= row_y + cell_h,
                    "dot {col} must stay vertically inside its row"
                );
                if col > 0 {
                    let prev = out[col - 1];
                    let gap = quad.origin[0] - (prev.origin[0] + prev.size[0]);
                    assert!(
                        gap >= 0.9,
                        "dots {} and {col} touch/overlap at scale {scale}: gap={gap}",
                        col - 1
                    );
                }
            }
        }

        // Even before trailing whitespace, mask dots must stay inside one cell
        // instead of borrowing part of the empty cell.
        let trailing_space = [
            Cell {
                ch: '●',
                ..Cell::BLANK
            },
            Cell::BLANK,
        ];
        assert_eq!(
            TermShaper::narrow_width_limit(&trailing_space, 0, 18.0, 1, false),
            Some(18.0)
        );
    }

    #[test]
    fn standalone_symbol_glyphs_break_out_of_rtl_shaped_runs() {
        let cells = row_cells("ا●", 4);
        let bidi = bidi::map_row(&cells);
        let cell_w = 16.0_f32;
        let pane_x = 10.0_f32;
        let mut arabic = test_cached_glyph(0, 0.0, 9.0, 0, 0, unicode_bidi::Level::rtl());
        arabic.logical_end_col = 1;
        let dot = test_cached_glyph(1, 9.0, 9.0, 9, 0, unicode_bidi::Level::rtl());
        let placements = TermShaper::complex_run_placements(
            &[arabic, dot],
            &cells,
            &bidi,
            pane_x,
            (cell_w, 33.6),
        );
        let dot_placement = placements[1].expect("dot placement");
        assert!(
            !dot_placement.shaped,
            "mask glyphs must not be stretched as part of a shaped RTL run"
        );
        let visual = bidi.logical_to_visual_col(1);
        assert!((dot_placement.alloc_x - (pane_x + visual as f32 * cell_w)).abs() < 0.01);
        assert_eq!(dot_placement.scale_x, 1.0);
    }

    #[test]
    fn wide_nerd_font_icons_keep_height_before_space_and_clamp_before_text() {
        let fg = [1.0; 4];
        let glyph_wh = (18.0, 36.0);
        let row_y = 100.0;
        let baseline_y = 28.665;

        // Ink boxes measured from non-Mono Hack Nerd Font at 30px. These
        // match Ghostty's embedded Symbols Nerd Font geometry for the icons
        // on terminal-test.sh's nerd font row.
        let icons = [
            ("GitHub", 27u32, 27u32),
            ("Python", 23, 24),
            ("Rust", 25, 25),
            ("Apple", 21, 25),
        ];
        for (name, width, height) in icons {
            let meta = Glyph::for_test(
                [0.0, 0.0, 0.1, 1.0],
                [0, height as i32],
                [width, height],
                false,
            );
            let mut overflow = Vec::new();
            TermShaper::emit_glyph_quad(
                meta,
                baseline_y,
                0.0,
                row_y,
                glyph_wh,
                false,
                None,
                fg,
                &mut overflow,
            );
            assert_eq!(overflow.len(), 1);
            let wide = overflow[0];
            assert_eq!(
                wide.size,
                [width as f32, height as f32],
                "{name} must render at natural height before a trailing space"
            );
            assert!(
                wide.origin[0] + wide.size[0] > glyph_wh.0,
                "{name} must be allowed to overflow into the trailing space cell"
            );
            assert!(wide.origin[1] >= row_y);
            assert!(wide.origin[1] + wide.size[1] <= row_y + glyph_wh.1);

            // A same-height narrow glyph (width fits one cell) gives the
            // reference vertical extent when followed by whitespace.
            let narrow_meta = Glyph::for_test(
                [0.0, 0.0, 0.1, 1.0],
                [0, height as i32],
                [12, height],
                false,
            );
            let mut narrow = Vec::new();
            TermShaper::emit_glyph_quad(
                narrow_meta,
                baseline_y,
                0.0,
                row_y,
                glyph_wh,
                false,
                None,
                fg,
                &mut narrow,
            );
            assert_eq!(
                wide.size[1], narrow[0].size[1],
                "{name} must match the narrow icon vertical height before a space"
            );
            assert_eq!(wide.origin[1], narrow[0].origin[1]);

            let mut clamped = Vec::new();
            TermShaper::emit_glyph_quad(
                meta,
                baseline_y,
                0.0,
                row_y,
                glyph_wh,
                false,
                Some(glyph_wh.0),
                fg,
                &mut clamped,
            );
            assert_eq!(clamped.len(), 1);
            let clamped = clamped[0];
            assert!(
                clamped.size[0] <= glyph_wh.0,
                "{name} width must clamp to one cell before non-empty text"
            );
            assert!(
                clamped.size[0] < wide.size[0],
                "{name} must shrink when the next cell is non-empty"
            );
            let expected_h = clamped.size[0] * height as f32 / width as f32;
            assert!(
                (clamped.size[1] - expected_h).abs() <= 1.0,
                "{name} must keep aspect ratio when width-clamped: {:?}",
                clamped.size
            );
            assert!(clamped.origin[1] >= row_y);
            assert!(clamped.origin[1] + clamped.size[1] <= row_y + glyph_wh.1);
        }
    }

    #[test]
    fn overflowing_nerd_icon_does_not_shift_subsequent_cell_alignment() {
        let fg = [1.0; 4];
        let cell_w = 18.0;
        let glyph_wh = (cell_w, 36.0);
        let row_y = 100.0;
        let baseline_y = 28.665;
        let cells = [
            Cell {
                ch: '\u{f09b}',
                ..Cell::BLANK
            },
            Cell::BLANK,
            Cell::BLANK,
            Cell {
                ch: '|',
                ..Cell::BLANK
            },
        ];

        let mut out = Vec::new();
        for (col, cell) in cells.iter().enumerate() {
            if cell.ch == ' ' {
                continue;
            }
            let meta = if col == 0 {
                Glyph::for_test([0.0; 4], [0, 27], [27, 27], false)
            } else {
                Glyph::for_test([0.0; 4], [0, 0], [6, 30], false)
            };
            let narrow_width_limit = TermShaper::narrow_symbol_width_limit(&cells, col, glyph_wh.0);
            TermShaper::emit_glyph_quad(
                meta,
                baseline_y,
                col as f32 * cell_w,
                row_y,
                glyph_wh,
                false,
                narrow_width_limit,
                fg,
                &mut out,
            );
        }

        assert_eq!(out.len(), 2);
        let icon = out[0];
        let next = out[1];
        assert!(
            icon.origin[0] + icon.size[0] > cell_w,
            "icon must overflow into the trailing space cell"
        );
        assert_eq!(next.origin[0], 3.0 * cell_w);
        assert_eq!(next.size, [6.0, 30.0]);
        assert!(
            icon.origin[0] + icon.size[0] <= 3.0 * cell_w,
            "overflow must not reach the following non-empty cell"
        );
    }

    #[test]
    fn block_elements_emit_pixel_aligned_quads_across_dpi_scales() {
        use crate::gui::render::components::term::blocks::cell_bounds;

        let fg: [f32; 4] = Color::new(0x8a, 0xc8, 0xfa, 1.0).into();
        let bg: [f32; 4] = Color::new(0x1e, 0x1e, 0x1e, 1.0).into();

        for scale in [1.0f32, 1.5, 2.0, 3.0] {
            let wh = ((9.0 * scale).round(), (18.0 * scale).round());
            let cell_x = 13.4 * scale;
            let row_y = 27.6 * scale;
            let bounds = cell_bounds(cell_x, row_y, wh);
            let split = bounds.y0 + (bounds.y1 - bounds.y0 + 1) / 2;

            let mut upper = Vec::new();
            assert!(TermShaper::draw_block_char(
                '▀', cell_x, row_y, wh, fg, bg, &mut upper
            ));
            assert_eq!(upper.len(), 1);
            assert_eq!(
                upper[0].origin,
                [bounds.x0 as f32, bounds.y0 as f32],
                "upper origin at scale {scale}"
            );
            assert_eq!(
                upper[0].size,
                [(bounds.x1 - bounds.x0) as f32, (split - bounds.y0) as f32]
            );
            assert_eq!(upper[0].color, fg);

            let mut lower = Vec::new();
            assert!(TermShaper::draw_block_char(
                '▄', cell_x, row_y, wh, fg, bg, &mut lower
            ));
            assert_eq!(lower.len(), 1);
            assert_eq!(
                lower[0].origin[1],
                upper[0].origin[1] + upper[0].size[1],
                "upper/lower halves must meet flush at scale {scale}"
            );
            assert_eq!(
                lower[0].origin[1] + lower[0].size[1],
                bounds.y1 as f32,
                "lower half must end flush with cell bottom at scale {scale}"
            );
            assert_eq!(lower[0].color, fg);

            // A full block on the next row starts exactly where this row ends.
            let mut next_row_full = Vec::new();
            assert!(TermShaper::draw_block_char(
                '█',
                cell_x,
                row_y + wh.1,
                wh,
                fg,
                bg,
                &mut next_row_full
            ));
            assert_eq!(
                next_row_full[0].origin[1],
                lower[0].origin[1] + lower[0].size[1],
                "adjacent rows must meet flush at scale {scale}"
            );
        }
    }

    #[test]
    fn box_drawing_segments_stay_inside_cell_bounds() {
        let fg = [1.0; 4];
        for scale in [1.0f32, 1.5, 2.0, 3.0] {
            let wh = ((9.0 * scale).round(), (18.0 * scale).round());
            let (x0, y0) = (17.0, 33.0);
            let bounds = blocks::cell_bounds(x0, y0, wh);
            for cp in 0x2500u32..=0x257f {
                let ch = char::from_u32(cp).unwrap();
                let mut verts = Vec::new();
                if !TermShaper::draw_box_char(ch, x0, y0, wh, scale, fg, &mut verts) {
                    continue;
                }
                for v in &verts {
                    let vx0 = v.origin[0].round() as i32;
                    let vy0 = v.origin[1].round() as i32;
                    let vx1 = (v.origin[0] + v.size[0]).round() as i32;
                    let vy1 = (v.origin[1] + v.size[1]).round() as i32;
                    assert!(
                        vx0 >= bounds.x0
                            && vx1 <= bounds.x1
                            && vy0 >= bounds.y0
                            && vy1 <= bounds.y1,
                        "U+{cp:04X} overdraw at scale {scale}: [{vx0},{vy0},{vx1},{vy1}] vs {:?}",
                        bounds
                    );
                }
            }
        }
    }

    fn pixel_alpha(verts: &[BgVertex], px: i32, py: i32) -> f32 {
        let x = px as f32 + 0.5;
        let y = py as f32 + 0.5;
        verts
            .iter()
            .filter(|v| {
                x >= v.origin[0]
                    && x < v.origin[0] + v.size[0]
                    && y >= v.origin[1]
                    && y < v.origin[1] + v.size[1]
            })
            .map(|v| v.color[3])
            .fold(0.0, f32::max)
    }

    #[test]
    fn rounded_box_corners_are_distinct_from_square_corners() {
        let fg = [1.0; 4];
        for (rounded, square) in [('╭', '┌'), ('╮', '┐'), ('╯', '┘'), ('╰', '└')] {
            for scale in [1.0f32, 1.5, 2.0, 3.0] {
                let wh = ((9.0 * scale).round(), (18.0 * scale).round());
                let mut r_verts = Vec::new();
                let mut s_verts = Vec::new();
                assert!(TermShaper::draw_box_char(
                    rounded,
                    0.0,
                    0.0,
                    wh,
                    scale,
                    fg,
                    &mut r_verts
                ));
                assert!(TermShaper::draw_box_char(
                    square,
                    0.0,
                    0.0,
                    wh,
                    scale,
                    fg,
                    &mut s_verts
                ));
                assert!(
                    !r_verts.is_empty(),
                    "{rounded} must render at scale {scale}"
                );
                let r_sig: Vec<_> = r_verts
                    .iter()
                    .map(|v| (v.origin, v.size, v.color))
                    .collect();
                let s_sig: Vec<_> = s_verts
                    .iter()
                    .map(|v| (v.origin, v.size, v.color))
                    .collect();
                assert_ne!(
                    r_sig, s_sig,
                    "{rounded} must not render as square {square} at scale {scale}"
                );
            }
        }
    }

    #[test]
    fn rounded_corner_arcs_are_antialiased_with_straight_rgb() {
        let fg = [0.25, 0.5, 0.75, 1.0];
        let mut verts = Vec::new();
        assert!(TermShaper::draw_box_char(
            '╭',
            0.0,
            0.0,
            (9.0, 18.0),
            1.0,
            fg,
            &mut verts
        ));
        let unit_pixels: Vec<_> = verts.iter().filter(|v| v.size == [1.0, 1.0]).collect();
        assert!(
            !unit_pixels.is_empty(),
            "rounded arc must be rasterized into unit pixel quads"
        );
        assert!(
            unit_pixels
                .iter()
                .any(|v| v.color[3] > 0.0 && v.color[3] < fg[3]),
            "curved edge must produce partial alpha coverage"
        );
        for v in &unit_pixels {
            assert_eq!(&v.color[..3], &fg[..3], "arc color must stay straight RGB");
            assert!(v.color[3] > 0.0 && v.color[3] <= fg[3]);
        }

        let translucent = [0.25, 0.5, 0.75, 0.5];
        let mut alpha_verts = Vec::new();
        assert!(TermShaper::draw_box_char(
            '╭',
            0.0,
            0.0,
            (9.0, 18.0),
            1.0,
            translucent,
            &mut alpha_verts
        ));
        let partial_arc = alpha_verts
            .iter()
            .filter(|v| v.size == [1.0, 1.0])
            .any(|v| v.color[3] > 0.0 && v.color[3] < translucent[3]);
        assert!(
            partial_arc,
            "arc coverage must multiply the foreground alpha"
        );
        for v in &alpha_verts {
            assert!(
                v.color[3] <= translucent[3] + f32::EPSILON,
                "coverage must never exceed source alpha"
            );
        }
    }

    #[test]
    fn rounded_corner_arcs_and_stems_follow_hand_derived_geometry() {
        let fg = [1.0; 4];
        // Cell 9x18 at scale 1: light=1, centerline intersection (4.5, 9.5),
        // radius 4.5. Expected coverage at pixel centers is derived from the
        // quarter-circle centered 4.5 px inside the tangent corner.
        type RoundCase = (char, &'static [(i32, i32)], &'static [(i32, i32)]);
        let cases: [RoundCase; 4] = [
            ('╭', &[(8, 9), (5, 10), (4, 15)], &[(5, 9), (4, 9), (4, 10)]),
            ('╮', &[(0, 9), (3, 10), (4, 15)], &[(4, 10), (8, 9)]),
            ('╯', &[(0, 9), (3, 8), (4, 1)], &[(4, 9), (4, 8)]),
            ('╰', &[(8, 9), (5, 8), (4, 1)], &[(4, 9), (4, 8)]),
        ];
        for (ch, covered, empty) in cases {
            let mut verts = Vec::new();
            assert!(TermShaper::draw_box_char(
                ch,
                0.0,
                0.0,
                (9.0, 18.0),
                1.0,
                fg,
                &mut verts
            ));
            for &(x, y) in covered {
                assert!(
                    pixel_alpha(&verts, x, y) > 0.0,
                    "{ch} must cover pixel ({x},{y})"
                );
            }
            for &(x, y) in empty {
                assert_eq!(
                    pixel_alpha(&verts, x, y),
                    0.0,
                    "{ch} must leave rounded-corner pixel ({x},{y}) empty"
                );
            }
            for v in &verts {
                assert!(
                    v.origin[0] >= 0.0
                        && v.origin[1] >= 0.0
                        && v.origin[0] + v.size[0] <= 9.0
                        && v.origin[1] + v.size[1] <= 18.0,
                    "{ch} vertex {:?} escapes cell bounds",
                    (v.origin, v.size)
                );
            }
        }
    }

    #[test]
    fn box_drawing_grids_have_full_coverage_at_every_seam_across_scales() {
        let fg = [1.0; 4];
        // Covers DPI scales with odd/even stroke widths and several font sizes
        // producing odd/even cell widths and heights.
        let cases: [(f32, (f32, f32)); 8] = [
            (1.0, (9.0, 18.0)),
            (1.0, (8.0, 16.0)),
            (1.0, (10.0, 20.0)),
            (1.5, (14.0, 27.0)),
            (2.0, (17.0, 34.0)),
            (2.0, (18.0, 36.0)),
            (3.0, (27.0, 54.0)),
            (3.0, (26.0, 52.0)),
        ];
        let rounded_rows = ["╭───╮", "│   │", "╰───╯"];
        let square_rows = ["┌───┐", "│   │", "└───┘"];

        for (scale, wh) in cases {
            for rows in [rounded_rows, square_rows] {
                let origin_x = 13.4;
                let origin_y = 7.6;
                let cell_metrics = |c: usize, r: usize| {
                    TermShaper::box_drawing_metrics(
                        origin_x + c as f32 * wh.0,
                        origin_y + r as f32 * wh.1,
                        wh,
                        scale,
                    )
                };

                let mut verts = Vec::new();
                for (r, row) in rows.iter().enumerate() {
                    for (c, ch) in row.chars().enumerate() {
                        if ch == ' ' {
                            continue;
                        }
                        let cell_x = origin_x + c as f32 * wh.0;
                        let row_y = origin_y + r as f32 * wh.1;
                        assert!(TermShaper::draw_box_char(
                            ch, cell_x, row_y, wh, scale, fg, &mut verts
                        ));
                    }
                }

                // Horizontal borders: every seam between corner/straight cells
                // is solid across the exact shared stroke rows.
                for r in [0usize, 2] {
                    let m = cell_metrics(0, r);
                    let stroke = m.stroke as i32;
                    let hy0 = m.hy0 as i32;
                    for c in 0..4 {
                        let left = cell_metrics(c, r);
                        let right = cell_metrics(c + 1, r);
                        assert_eq!(
                            left.x1, right.x0,
                            "adjacent cells must share a snapped vertical edge"
                        );
                        assert_eq!(left.hy0, right.hy0);
                        assert_eq!(left.stroke, right.stroke);
                        let bx = left.x1 as i32;
                        for y in hy0..hy0 + stroke {
                            for &px in &[bx - 1, bx] {
                                let alpha = pixel_alpha(&verts, px, y);
                                assert!(
                                    alpha >= 1.0 - 1e-5,
                                    "horizontal seam gap for columns {c}-{} row {r} at \
                                     scale {scale}, cell {wh:?}, pixel ({px},{y}): alpha {alpha}",
                                    c + 1
                                );
                            }
                        }
                    }
                }

                // Vertical borders: every seam between corner/straight cells is
                // solid across the exact shared stroke columns.
                for c in [0usize, 4] {
                    let m = cell_metrics(c, 1);
                    let stroke = m.stroke as i32;
                    let vx0 = m.vx0 as i32;
                    for r in 0..2 {
                        let top = cell_metrics(c, r);
                        let bottom = cell_metrics(c, r + 1);
                        assert_eq!(
                            top.y1, bottom.y0,
                            "adjacent cells must share a snapped horizontal edge"
                        );
                        assert_eq!(top.vx0, bottom.vx0);
                        assert_eq!(top.stroke, bottom.stroke);
                        let by = top.y1 as i32;
                        for x in vx0..vx0 + stroke {
                            for &py in &[by - 1, by] {
                                let alpha = pixel_alpha(&verts, x, py);
                                assert!(
                                    alpha >= 1.0 - 1e-5,
                                    "vertical seam gap for rows {r}-{} column {c} at \
                                     scale {scale}, cell {wh:?}, pixel ({x},{py}): alpha {alpha}",
                                    r + 1
                                );
                            }
                        }

                        // The rows on both sides of a vertical seam contain
                        // only the shared vertical stem: same width and center.
                        for &py in &[by - 1, by] {
                            for x in top.x0 as i32..top.x1 as i32 {
                                let alpha = pixel_alpha(&verts, x, py);
                                let expected_in_stroke = x >= vx0 && x < vx0 + stroke;
                                if expected_in_stroke {
                                    assert!(
                                        alpha >= 1.0 - 1e-5,
                                        "vertical stem missing at ({x},{py}), scale {scale}, {wh:?}"
                                    );
                                } else {
                                    assert!(
                                        alpha <= 1e-5,
                                        "vertical stem bleeds to ({x},{py}), scale {scale}, {wh:?}"
                                    );
                                }
                            }
                        }
                    }
                }

                // Pure straight cells must have the exact shared stroke band
                // and nothing outside it.
                let hmid = cell_metrics(2, 0);
                let hy0 = hmid.hy0 as i32;
                let hs1 = (hmid.hy0 + hmid.stroke) as i32;
                for x in hmid.x0 as i32..hmid.x1 as i32 {
                    for y in hmid.y0 as i32..hmid.y1 as i32 {
                        let alpha = pixel_alpha(&verts, x, y);
                        if (hy0..hs1).contains(&y) {
                            assert_eq!(alpha, 1.0, "horizontal straight missing at ({x},{y})");
                        } else {
                            assert_eq!(alpha, 0.0, "horizontal straight bleeds to ({x},{y})");
                        }
                    }
                }
                let vmid = cell_metrics(0, 1);
                let vx0 = vmid.vx0 as i32;
                let vs1 = (vmid.vx0 + vmid.stroke) as i32;
                for x in vmid.x0 as i32..vmid.x1 as i32 {
                    for y in vmid.y0 as i32..vmid.y1 as i32 {
                        let alpha = pixel_alpha(&verts, x, y);
                        if (vx0..vs1).contains(&x) {
                            assert_eq!(alpha, 1.0, "vertical straight missing at ({x},{y})");
                        } else {
                            assert_eq!(alpha, 0.0, "vertical straight bleeds to ({x},{y})");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn box_drawing_grid_stays_bounded_next_to_block_elements() {
        let fg = [1.0; 4];
        let bg = [0.1, 0.1, 0.1, 1.0];
        let rows = ["╭──╮█▀", "│  │▄█", "╰──╯▀▄"];

        for scale in [1.0f32, 2.0, 3.0] {
            let wh = ((9.0 * scale).round(), (18.0 * scale).round());
            let origin = (5.25, 11.5);
            for (r, row) in rows.iter().enumerate() {
                for (c, ch) in row.chars().enumerate() {
                    if ch == ' ' {
                        continue;
                    }
                    let cell_x = origin.0 + c as f32 * wh.0;
                    let row_y = origin.1 + r as f32 * wh.1;
                    let bounds = blocks::cell_bounds(cell_x, row_y, wh);
                    let mut verts = Vec::new();
                    let drawn = if matches!(ch, '█' | '▀' | '▄') {
                        TermShaper::draw_block_char(ch, cell_x, row_y, wh, fg, bg, &mut verts)
                    } else {
                        TermShaper::draw_box_char(ch, cell_x, row_y, wh, scale, fg, &mut verts)
                    };
                    assert!(drawn, "'{ch}' must draw at scale {scale}");
                    assert!(
                        !verts.is_empty(),
                        "'{ch}' must emit at least one quad at scale {scale}"
                    );
                    for v in &verts {
                        assert!(
                            v.origin[0] >= bounds.x0 as f32
                                && v.origin[1] >= bounds.y0 as f32
                                && v.origin[0] + v.size[0] <= bounds.x1 as f32 + 1e-4
                                && v.origin[1] + v.size[1] <= bounds.y1 as f32 + 1e-4,
                            "'{ch}' escapes its cell at scale {scale}: {:?}",
                            (v.origin, v.size)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn shade_blocks_composite_fg_over_cell_bg_without_darkening() {
        use crate::gui::render::components::term::blocks::blend_shade;

        let fg: [f32; 4] = Color::new(200, 100, 50, 1.0).into();
        let bg: [f32; 4] = Color::new(40, 44, 52, 1.0).into();
        let mut verts = Vec::new();
        assert!(TermShaper::draw_block_char(
            '▒',
            0.0,
            0.0,
            (10.0, 20.0),
            fg,
            bg,
            &mut verts
        ));
        assert_eq!(verts.len(), 1);
        assert_eq!(verts[0].origin, [0.0, 0.0]);
        assert_eq!(verts[0].size, [10.0, 20.0]);
        assert_eq!(verts[0].color, blend_shade(fg, bg, 0.5));
        assert_eq!(verts[0].color[3], 1.0);
    }

    #[test]
    fn gemini_style_half_block_logo_tiles_flush_with_zero_gaps() {
        use crate::gui::render::components::term::blocks::cell_bounds;

        let blue: [f32; 4] = Color::new(0x5a, 0x9c, 0xf5, 1.0).into();
        let light_blue: [f32; 4] = Color::new(0x8a, 0xc8, 0xfa, 1.0).into();
        let green: [f32; 4] = Color::new(0x76, 0xd8, 0xa0, 1.0).into();
        let green2: [f32; 4] = Color::new(0x6c, 0xc8, 0x92, 1.0).into();
        let dark: [f32; 4] = Color::new(0x1e, 0x1e, 0x1e, 1.0).into();

        // Two rows of a Gemini-style half-block logo with different fg/bg
        // colors per cell, mirroring what shape_row_range emits.
        let rows: [[(char, [f32; 4]); 3]; 2] = [
            [('▀', blue), ('▄', light_blue), ('█', green)],
            [('▄', light_blue), ('▀', green2), ('█', blue)],
        ];

        for scale in [1.0f32, 2.0, 3.0] {
            let cw = (9.0 * scale).round();
            let ch = (18.0 * scale).round();
            let pane_x = 11.3 * scale;
            let pane_y = 21.7 * scale;
            let origin = cell_bounds(pane_x, pane_y, (0.0, 0.0));
            let (ox, oy) = (origin.x0, origin.y0);
            let (w, h) = (3 * cw as i32, 2 * ch as i32);

            let mut verts = Vec::new();
            for (r, row) in rows.iter().enumerate() {
                let row_y = pane_y + r as f32 * ch;
                for (c, &(glyph, fg)) in row.iter().enumerate() {
                    let cell_x = pane_x + c as f32 * cw;
                    let b = cell_bounds(cell_x, row_y, (cw, ch));
                    // Cell background quad (source-over opaque).
                    verts.push(BgVertex {
                        origin: [b.x0 as f32, b.y0 as f32],
                        size: [(b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32],
                        color: dark,
                    });
                    assert!(TermShaper::draw_block_char(
                        glyph,
                        cell_x,
                        row_y,
                        (cw, ch),
                        fg,
                        dark,
                        &mut verts
                    ));
                }
            }

            // Rasterize emitted opaque quads in emission order (matches
            // PREMULTIPLIED_ALPHA_BLENDING over an opaque background).
            let mut pixels = vec![None; (w * h) as usize];
            for v in &verts {
                let x0 = v.origin[0].round() as i32 - ox;
                let y0 = v.origin[1].round() as i32 - oy;
                let x1 = x0 + v.size[0].round() as i32;
                let y1 = y0 + v.size[1].round() as i32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        if x >= 0 && x < w && y >= 0 && y < h {
                            pixels[(y * w + x) as usize] = Some(v.color);
                        }
                    }
                }
            }

            let split = (ch as i32 + 1) / 2;
            for y in 0..h {
                let row = (y / ch as i32) as usize;
                let half = if y % (ch as i32) < split { 0 } else { 1 };
                for x in 0..w {
                    let col = (x / cw as i32) as usize;
                    let (glyph, fg) = rows[row][col];
                    let expected = match glyph {
                        '▀' if half == 0 => fg,
                        '▄' if half == 1 => fg,
                        '█' => fg,
                        _ => dark,
                    };
                    let actual = pixels[(y * w + x) as usize];
                    assert_eq!(
                        actual,
                        Some(expected),
                        "seam/bleed at scale {scale} row {row} col {col} y={y} x={x}"
                    );
                }
            }
        }
    }

    #[test]
    fn sgr2_dim_foreground_attenuates_default_indexed_and_truecolor_cells() {
        let theme = Theme::default_dark();
        let cases = [
            ("default", 0u32),
            ("indexed", scrollback::encode_palette(1)),
            ("truecolor", scrollback::encode_rgb(0x8a, 0xc8, 0xfa)),
        ];
        for (name, fg_code) in cases {
            let normal = Cell {
                ch: 'A',
                fg: fg_code,
                bg: 0,
                flags: 0,
                extra_index: 0,
            };
            let dim = Cell {
                flags: FLAG_DIM,
                ..normal
            };
            let (normal_fg, normal_bg) = TermShaper::resolve_cell_colors(&theme, &normal);
            let (dim_fg, dim_bg) = TermShaper::resolve_cell_colors(&theme, &dim);
            assert_eq!(dim_bg, normal_bg, "{name}: dim must not alter background");
            assert_eq!(
                &dim_fg[..3],
                &normal_fg[..3],
                "{name}: dim attenuation must be carried by alpha, not RGB"
            );
            assert_eq!(normal_fg[3], 1.0, "{name}: normal fg must stay opaque");
            assert_eq!(dim_fg[3], 0.5, "{name}: SGR 2 must attenuate fg alpha");
        }
    }

    #[test]
    fn glyph_shader_premultiplies_normal_text_alpha() {
        let src = include_str!("../../../shaders/term/glyph.wgsl");
        let normal_rgb = src
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("let normal_rgb"))
            .expect("glyph shader must define normal_rgb");
        assert!(
            normal_rgb.contains("sampled.a") && normal_rgb.contains("in.color.a"),
            "normal glyph RGB must be premultiplied by coverage and vertex alpha: {normal_rgb}"
        );
    }

    #[test]
    fn block_element_colors_resolve_inverse_and_dim() {
        let theme = Theme::default_dark();
        let rgb = scrollback::encode_rgb(0x8a, 0xc8, 0xfa);
        let expected: [f32; 4] = Color::new(0x8a, 0xc8, 0xfa, 1.0).into();
        let normal = Cell {
            ch: '▀',
            fg: rgb,
            bg: 0,
            flags: 0,
            extra_index: 0,
        };
        let expected_bg: [f32; 4] = (&theme.surface.primary.background).into();
        let (fg, bg) = TermShaper::resolve_cell_colors(&theme, &normal);
        assert_eq!(fg, expected);
        assert_eq!(bg, expected_bg);

        let inverted = Cell {
            flags: FLAG_INVERSE,
            ..normal
        };
        let (ifg, ibg) = TermShaper::resolve_cell_colors(&theme, &inverted);
        assert_eq!(ifg, expected_bg);
        assert_eq!(ibg, expected);

        let dim = Cell {
            flags: FLAG_DIM,
            ..normal
        };
        let (dfg, _) = TermShaper::resolve_cell_colors(&theme, &dim);
        assert_eq!(dfg[3], 0.5);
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

    #[test]
    fn braille_spinner_frame_alignment_regression() {
        let frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏', '⣿'];
        let glyph_wh = (10.0, 20.0);
        let scale_factor = 2.0;
        let fg_color = [1.0, 1.0, 1.0, 1.0];

        // ⣿ (U+28FF) contains all 8 dots. We use it to establish the baseline for dot positions.
        let mut ref_out = Vec::new();
        assert!(TermShaper::draw_braille_char(
            '⣿',
            0.0,
            0.0,
            glyph_wh,
            scale_factor,
            fg_color,
            &mut ref_out
        ));
        assert_eq!(ref_out.len(), 8);

        // Sort by y, then x so we can predictably index dots:
        // 0: top-left, 1: top-right, 2: mid-left, 3: mid-right, 4: bot-left, 5: bot-right, 6:
        // bot2-left, 7: bot2-right
        ref_out.sort_by(|a, b| {
            a.origin[1]
                .partial_cmp(&b.origin[1])
                .unwrap()
                .then(a.origin[0].partial_cmp(&b.origin[0]).unwrap())
        });

        for &ch in &frames {
            let mut out = Vec::new();
            assert!(TermShaper::draw_braille_char(
                ch,
                0.0,
                0.0,
                glyph_wh,
                scale_factor,
                fg_color,
                &mut out
            ));

            let bits = ch as u32 - 0x2800;
            let mut expected_dots = 0;

            for row in 0..4 {
                for col in 0..2 {
                    let bit = if col == 0 {
                        [0, 1, 2, 6][row]
                    } else {
                        [3, 4, 5, 7][row]
                    };

                    if (bits >> bit) & 1 != 0 {
                        // The reference array has them sorted by row then col.
                        let ref_idx = row * 2 + col;
                        let expected_vertex = ref_out[ref_idx];

                        // Check if the output contains a dot at EXACTLY this position.
                        let found = out.iter().any(|v| {
                            v.origin == expected_vertex.origin && v.size == expected_vertex.size
                        });
                        assert!(
                            found,
                            "Missing dot {row},{col} (bit {bit}) for character {ch} at expected position {:?}",
                            expected_vertex.origin
                        );
                        expected_dots += 1;
                    }
                }
            }
            assert_eq!(
                out.len(),
                expected_dots,
                "Character {ch} rendered with wrong number of dots"
            );
        }
    }

    // TEMPORARY diagnostic probe: measures frame-to-frame stability of the
    // braille spinner through the real shaping + rasterization + quad math.
    #[test]
    fn probe_braille_spinner_frame_stability() {
        use cosmic_text::{Attrs, Buffer, FontSystem, PhysicalGlyph};
        use swash::{
            scale::{Render, ScaleContext, Source},
            zeno::{Format, Vector},
        };

        use crate::gui::fonts::FONT_UI;

        let mut fs = FontSystem::new();
        {
            let db = fs.db_mut();
            db.load_system_fonts();
            db.load_font_data(
                include_bytes!("../../../../../fonts/noto-sans-arabic/NotoSansArabic-Regular.ttf")
                    .into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/noto-sans-arabic/NotoSansArabic-Bold.ttf")
                    .into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/jetbrain-mono/JetBrainsMono-Regular.ttf")
                    .into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/jetbrain-mono/JetBrainsMono-Bold.ttf").into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/jetbrain-mono/JetBrainsMono-Italic.ttf")
                    .into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/jetbrain-mono/JetBrainsMono-BoldItalic.ttf")
                    .into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/inter/Inter_18pt-Regular.ttf").into(),
            );
            db.load_font_data(
                include_bytes!("../../../../../fonts/inter/Inter_18pt-Medium.ttf").into(),
            );
        }

        let frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let mut scale_ctx = ScaleContext::new();

        /// Rasterized glyph bitmap captured from swash (test-local so the
        /// private `swash::scale::Image` type never appears in signatures).
        struct Rast {
            data: Vec<u8>,
            w: u32,
            h: u32,
            left: i32,
            top: i32,
            adv: f32,
            font_name: String,
            glyph_id: u16,
        }

        /// Rasterizes `ch` exactly like `Atlas::insert` does for its cache key.
        fn raster(
            fs: &mut FontSystem,
            scale_ctx: &mut ScaleContext,
            ch: char,
            attrs: &Attrs<'_>,
            metrics: Metrics,
            hint: bool,
        ) -> Option<Rast> {
            let mut buf = Buffer::new(fs, metrics);
            let text = ch.to_string();
            buf.set_text(&text, attrs, Shaping::Advanced, None);
            buf.shape_until_scroll(fs, false);
            let run = buf.layout_runs().next()?;
            let g = run.glyphs.first()?;
            let phys = g.physical((0.0, 0.0), 1.0);
            let key = phys.cache_key;
            let font_name = fs
                .db()
                .faces()
                .find(|f| f.id == key.font_id)
                .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
                .unwrap_or_default();
            let font = fs.get_font(key.font_id, key.font_weight)?;
            let sw = font.as_swash();
            let mut scaler = scale_ctx
                .builder(sw)
                .size(f32::from_bits(key.font_size_bits))
                .hint(hint)
                .build();
            let img = Render::new(&[Source::Outline])
                .format(Format::Alpha)
                .offset(Vector::new(key.x_bin.as_float(), key.y_bin.as_float()))
                .render(&mut scaler, key.glyph_id)?;
            Some(Rast {
                data: img.data,
                w: img.placement.width,
                h: img.placement.height,
                left: img.placement.left,
                top: img.placement.top,
                adv: g.w,
                font_name,
                glyph_id: key.glyph_id,
            })
        }

        // ---- Section A: terminal path dot-level stability sweep ----
        // Production inputs: hint=true (Atlas::insert always hints —
        // DISABLE_HINTING is never set), the primary JetBrains Mono baseline
        // (prewarm 'M' line_y), fractional pane/row origins. Sweeps every
        // plausible rendered size — integer points at 1x..2x DPI scales — and
        // checks each braille dot lands on identical absolute pixels (mass +
        // centroid) in every spinner frame whose Unicode bit pattern contains
        // that dot. Dot cells are derived from ⠿'s absolute INK bbox (not its
        // quad) so the capture grid straddles the gaps between the regularly
        // spaced braille dots.
        {
            let mut sizes: Vec<f32> = Vec::new();
            for scale in [1.0f32, 1.25, 1.5, 2.0] {
                for pt in 8..=20 {
                    sizes.push(pt as f32 * scale);
                }
            }
            sizes.sort_by(|a, b| a.partial_cmp(b).unwrap());
            sizes.dedup_by(|a, b| (*a - *b).abs() < 0.01);

            let attrs = Attrs::new().family(Family::Name("JetBrains Mono"));
            let hint = true; // production rasterization
            let cell_x = 50.3f32; // fractional pane origin
            let row_y = 100.6f32; // fractional row origin
            let mut unstable_sizes: Vec<String> = Vec::new();
            for &size in &sizes {
                let metrics = Metrics::new(size, size * 1.2);
                let glyph_wh = (size * 0.6, size * 1.2);

                // Production baseline: JetBrains Mono's line_y (set by
                // prewarm_ascii from 'M'), NOT Apple Braille's.
                let mut mbuf = Buffer::new(&mut fs, metrics);
                mbuf.set_text("M", &attrs, Shaping::Advanced, None);
                mbuf.shape_until_scroll(&mut fs, false);
                let primary_baseline = mbuf.layout_runs().next().unwrap().line_y;

                // Reference ⠿ (all 8 dots) defines the absolute dot grid.
                let img_ref = raster(&mut fs, &mut scale_ctx, '⠿', &attrs, metrics, hint)
                    .expect("⠿ must rasterize");
                let meta_ref = Glyph::for_test(
                    [0.0; 4],
                    [img_ref.left, img_ref.top],
                    [img_ref.w, img_ref.h],
                    false,
                );
                let mut out = Vec::new();
                TermShaper::emit_glyph_quad(
                    meta_ref,
                    primary_baseline,
                    cell_x,
                    row_y,
                    glyph_wh,
                    false,
                    None,
                    [1.0; 4],
                    &mut out,
                );
                let (gx0, gy0) = (out[0].origin[0], out[0].origin[1]);
                let (mut ix0, mut iy0, mut ix1, mut iy1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                let (ref_w, ref_h) = (img_ref.w as usize, img_ref.h as usize);
                for y in 0..ref_h {
                    for x in 0..ref_w {
                        if img_ref.data[y * ref_w + x] > 0 {
                            ix0 = ix0.min(gx0 + x as f32);
                            iy0 = iy0.min(gy0 + y as f32);
                            ix1 = ix1.max(gx0 + x as f32 + 1.0);
                            iy1 = iy1.max(gy0 + y as f32 + 1.0);
                        }
                    }
                }
                if ix0 >= ix1 || iy0 >= iy1 {
                    println!("A size={size:>5.1} SKIP (no reference ink)");
                    continue;
                }
                let (bw, bh) = (ix1 - ix0, iy1 - iy0);

                // Braille Unicode bit for dot (row, col): rows of
                // 1 4 / 2 5 / 3 6 / 7 8 -> bits 0 3 / 1 4 / 2 5 / 6 7.
                let dot_bit = |row: usize, col: usize| -> u32 {
                    if col == 0 {
                        [0, 1, 2, 6][row]
                    } else {
                        [3, 4, 5, 7][row]
                    }
                };

                // dot cell -> observations (mass, centroid) across frames
                // whose char bit pattern contains that dot.
                let mut dot_obs: Vec<Vec<(u32, f32, f32)>> = vec![Vec::new(); 8];
                let mut clamped = false;
                for &ch in &frames {
                    let bits = (ch as u32).wrapping_sub(0x2800);
                    let Some(img) = raster(&mut fs, &mut scale_ctx, ch, &attrs, metrics, hint)
                    else {
                        continue;
                    };
                    let meta =
                        Glyph::for_test([0.0; 4], [img.left, img.top], [img.w, img.h], false);
                    let mut q = Vec::new();
                    TermShaper::emit_glyph_quad(
                        meta,
                        primary_baseline,
                        cell_x,
                        row_y,
                        glyph_wh,
                        false,
                        None,
                        [1.0; 4],
                        &mut q,
                    );
                    let (gx, gy) = (q[0].origin[0], q[0].origin[1]);
                    let raw_gy = (row_y + primary_baseline - img.top as f32).round();
                    if (raw_gy - gy).abs() > 0.01 {
                        clamped = true;
                    }
                    for row in 0..4 {
                        for col in 0..2 {
                            if (bits >> dot_bit(row, col)) & 1 == 0 {
                                continue;
                            }
                            let (cx0, cy0) =
                                (ix0 + col as f32 * bw * 0.5, iy0 + row as f32 * bh * 0.25);
                            let (cx1, cy1) = (cx0 + bw * 0.5, cy0 + bh * 0.25);
                            let (mut m, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32);
                            let w = img.w as usize;
                            let h = img.h as usize;
                            for y in 0..h {
                                for x in 0..w {
                                    let ax = gx + x as f32 + 0.5;
                                    let ay = gy + y as f32 + 0.5;
                                    if ax >= cx0 && ax < cx1 && ay >= cy0 && ay < cy1 {
                                        let a = img.data[y * w + x] as f32;
                                        if a > 0.0 {
                                            m += a;
                                            sx += ax * a;
                                            sy += ay * a;
                                        }
                                    }
                                }
                            }
                            if m > 5.0 {
                                dot_obs[row * 2 + col].push((m as u32, sx / m, sy / m));
                            }
                        }
                    }
                }

                // A dot must land on the exact same absolute pixels (same mass
                // and centroid) in every frame that contains it.
                let mut varying: Vec<String> = Vec::new();
                for (i, obs) in dot_obs.iter().enumerate() {
                    if obs.len() < 2 {
                        continue;
                    }
                    let (m0, cx0, cy0) = obs[0];
                    let unstable = obs.iter().any(|&(m, cx, cy)| {
                        m.abs_diff(m0) > 1 || (cx - cx0).abs() > 0.02 || (cy - cy0).abs() > 0.02
                    });
                    if unstable {
                        let detail: Vec<String> = obs
                            .iter()
                            .map(|&(m, cx, cy)| format!("m={m}@({cx:.2},{cy:.2})"))
                            .collect();
                        varying.push(format!("[dot{i} {}]", detail.join(" ")));
                    }
                }
                if !varying.is_empty() || clamped {
                    let status = if varying.is_empty() {
                        "quad-clamped".to_string()
                    } else {
                        varying.join(" ")
                    };
                    unstable_sizes.push(format!(
                        "size={size:.1}{} {status}",
                        if clamped { " CLAMP" } else { "" }
                    ));

                    // Diagnostic: per-frame connected components (centroid,
                    // mass) distinguish real dot movement from capture-cell
                    // bleed between neighbouring dots at tiny sizes.
                    println!("   -- size={size:.1} components per frame --");
                    // Raw bitmap dump of the all-dots reference and the
                    // anomalous frame char for grid verification (both hint
                    // modes to isolate hinting corruption).
                    for hint_dump in [true, false] {
                        for &dump_ch in &['⠿', '⠧'] {
                            if let Some(dimg) =
                                raster(&mut fs, &mut scale_ctx, dump_ch, &attrs, metrics, hint_dump)
                            {
                                println!(
                                    "      dump {dump_ch} U+{:04X} hint={hint_dump} {}x{} top={} left={}",
                                    dump_ch as u32, dimg.w, dimg.h, dimg.top, dimg.left
                                );
                                for y in 0..dimg.h as usize {
                                    let mut line = String::new();
                                    for x in 0..dimg.w as usize {
                                        let a = dimg.data[y * dimg.w as usize + x];
                                        line.push(if a == 0 {
                                            '.'
                                        } else if a < 64 {
                                            '-'
                                        } else if a < 160 {
                                            '+'
                                        } else {
                                            '#'
                                        });
                                    }
                                    println!("         {line}");
                                }
                            }
                        }
                    }
                    // Font/glyph resolution per spinner frame: different
                    // fonts or mismatched glyph ids across frames would make
                    // each frame render from a different outline.
                    for &ch in frames.iter().chain(iter::once(&'⠿')) {
                        if let Some(img) =
                            raster(&mut fs, &mut scale_ctx, ch, &attrs, metrics, hint)
                        {
                            println!(
                                "      resolve {ch} U+{:04X} font={} gid={} adv={:.2} bmp={}x{}",
                                ch as u32, img.font_name, img.glyph_id, img.adv, img.w, img.h
                            );
                        }
                    }
                    for &ch in &frames {
                        let Some(img) = raster(&mut fs, &mut scale_ctx, ch, &attrs, metrics, hint)
                        else {
                            continue;
                        };
                        let meta =
                            Glyph::for_test([0.0; 4], [img.left, img.top], [img.w, img.h], false);
                        let mut q = Vec::new();
                        TermShaper::emit_glyph_quad(
                            meta,
                            primary_baseline,
                            cell_x,
                            row_y,
                            glyph_wh,
                            false,
                            None,
                            [1.0; 4],
                            &mut q,
                        );
                        let (gx, gy) = (q[0].origin[0], q[0].origin[1]);
                        let (w, h) = (img.w as usize, img.h as usize);
                        let mut seen = vec![false; w * h];
                        let mut comps = Vec::new();
                        for start in 0..w * h {
                            if seen[start] || img.data[start] == 0 {
                                continue;
                            }
                            let mut stack = vec![start];
                            seen[start] = true;
                            let (mut sx, mut sy, mut sm) = (0.0f32, 0.0f32, 0.0f32);
                            while let Some(i) = stack.pop() {
                                let a = img.data[i] as f32;
                                let (px, py) = (i % w, i / w);
                                sx += (px as f32 + 0.5) * a;
                                sy += (py as f32 + 0.5) * a;
                                sm += a;
                                let (x, y) = (px, py);
                                let neighbors = [
                                    (x + 1, y),
                                    (x.wrapping_sub(1), y),
                                    (x, y + 1),
                                    (x, y.wrapping_sub(1)),
                                ];
                                for (nx, ny) in neighbors {
                                    if nx < w && ny < h {
                                        let j = ny * w + nx;
                                        if !seen[j] && img.data[j] > 0 {
                                            seen[j] = true;
                                            stack.push(j);
                                        }
                                    }
                                }
                            }
                            comps.push((gx + sx / sm, gy + sy / sm, sm as u32));
                        }
                        comps.sort_by(|a, b| {
                            a.1.partial_cmp(&b.1)
                                .unwrap_or(Ordering::Equal)
                                .then(a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal))
                        });
                        let rendered: Vec<String> = comps
                            .iter()
                            .map(|&(cx, cy, m)| format!("@({cx:.2},{cy:.2})m{m}"))
                            .collect();
                        println!("      {ch} gy={gy} {}", rendered.join(" "));
                    }
                }
            }
            if unstable_sizes.is_empty() {
                println!(
                    "A STABLE: {} sizes (8-20pt @1x/1.25x/1.5x/2x), hint=true, production baseline",
                    sizes.len()
                );
            } else {
                println!("A VARYING at {} sizes:", unstable_sizes.len());
                for line in &unstable_sizes {
                    println!("   {line}");
                }
            }
        }

        // ---- Section B: advances in the title string ----
        {
            let font_size = 24.0f32; // TAB_FONT_SIZE 12.0 @2x
            let metrics = Metrics::new(font_size, font_size * 1.2);
            println!("=== B: title string advances (Inter {font_size}) ===");
            for &ch in &frames {
                let title = format!("{ch} debug-navix");
                let mut buf = Buffer::new(&mut fs, metrics);
                buf.set_text(&title, &FONT_UI, Shaping::Advanced, None);
                buf.shape_until_scroll(&mut fs, false);
                let run = buf.layout_runs().next().unwrap();
                let ws: Vec<String> = run
                    .glyphs
                    .iter()
                    .take(4)
                    .map(|g| format!("{:.2}", g.w))
                    .collect();
                let pens: Vec<String> = run
                    .glyphs
                    .iter()
                    .take(4)
                    .map(|g| format!("{:.2}", g.x))
                    .collect();
                println!(
                    "{ch} line_w={:.2} w=[{}] pen_x=[{}]",
                    run.line_w,
                    ws.join(","),
                    pens.join(",")
                );
            }
        }

        // ---- Section C: title path (TextVertex math) dot-level stability ----
        {
            let hint = true;
            let font_size = 24.0f32; // TAB_FONT_SIZE 12.0 @ 2x
            let metrics = Metrics::new(font_size, font_size * 1.2);
            let origin = (61.3f32, 37.7f32); // fractional title origin

            // Shape + rasterize the first glyph of `title` like TextVertex/Atlas.
            let first_glyph = |fs: &mut FontSystem,
                               scale_ctx: &mut ScaleContext,
                               title: &str|
             -> Option<(Rast, PhysicalGlyph, Vec<f32>)> {
                let mut buf = Buffer::new(fs, metrics);
                buf.set_text(title, &FONT_UI, Shaping::Advanced, None);
                buf.shape_until_scroll(fs, false);
                let run = buf.layout_runs().next()?;
                let g = run.glyphs.first()?;
                let phys = g.physical(origin, 1.0);
                let key = phys.cache_key;
                let font = fs.get_font(key.font_id, key.font_weight)?;
                let sw = font.as_swash();
                let mut scaler = scale_ctx
                    .builder(sw)
                    .size(f32::from_bits(key.font_size_bits))
                    .hint(hint)
                    .build();
                let img = Render::new(&[Source::Outline])
                    .format(Format::Alpha)
                    .offset(Vector::new(key.x_bin.as_float(), key.y_bin.as_float()))
                    .render(&mut scaler, key.glyph_id)?;
                let rast = Rast {
                    data: img.data,
                    w: img.placement.width,
                    h: img.placement.height,
                    left: img.placement.left,
                    top: img.placement.top,
                    adv: g.w,
                    font_name: String::new(),
                    glyph_id: key.glyph_id,
                };
                let pens: Vec<f32> = run.glyphs.iter().take(3).map(|g| g.x).collect();
                Some((rast, phys, pens))
            };

            // Reference: full braille box ⠿ defines the 8 dot cells.
            let (img_ref, phys_ref, _) =
                first_glyph(&mut fs, &mut scale_ctx, "⠿").expect("⠿ must rasterize");
            let (rx0, ry0) = (
                phys_ref.x as f32 + img_ref.left as f32,
                phys_ref.y as f32 - img_ref.top as f32,
            );
            let (rw, rh) = (img_ref.w as f32, img_ref.h as f32);
            println!(
                "=== C: title path (Inter {font_size} @ origin {origin:?}) ref box=({rx0},{ry0}) {rw}x{rh} ==="
            );

            for &ch in &frames {
                let title = format!("{ch} debug-navix");
                let Some((img, phys, pens)) = first_glyph(&mut fs, &mut scale_ctx, &title) else {
                    continue;
                };
                let gx = phys.x as f32 + img.left as f32;
                let gy = phys.y as f32 - img.top as f32;
                let mut cells = String::new();
                for row in 0..4 {
                    for col in 0..2 {
                        let (cx0, cy0) =
                            (rx0 + col as f32 * rw * 0.5, ry0 + row as f32 * rh * 0.25);
                        let (cx1, cy1) = (cx0 + rw * 0.5, cy0 + rh * 0.25);
                        let (mut m, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32);
                        let w = img.w as usize;
                        let h = img.h as usize;
                        for y in 0..h {
                            for x in 0..w {
                                let ax = gx + x as f32 + 0.5;
                                let ay = gy + y as f32 + 0.5;
                                if ax >= cx0 && ax < cx1 && ay >= cy0 && ay < cy1 {
                                    let a = img.data[y * w + x] as f32;
                                    if a > 0.0 {
                                        m += a;
                                        sx += ax * a;
                                        sy += ay * a;
                                    }
                                }
                            }
                        }
                        if m > 10.0 {
                            cells.push_str(&format!(
                                " [{row}{col} m={m:.0} @({:.1},{:.1})]",
                                sx / m,
                                sy / m
                            ));
                        } else {
                            cells.push_str(&format!(" [{row}{col} -]"));
                        }
                    }
                }
                println!(
                    "{ch} quad=({gx},{gy}) {}x{} adv={:.2} pens=[{:.2},{:.2},{:.2}]{cells}",
                    img.w,
                    img.h,
                    img.adv,
                    pens.first().copied().unwrap_or(0.0),
                    pens.get(1).copied().unwrap_or(0.0),
                    pens.get(2).copied().unwrap_or(0.0),
                );
            }
        }
    }

    fn minimal_primary_font_system() -> FontSystem {
        let mut db = fontdb::Database::new();
        db.load_font_data(
            include_bytes!("../../../../../fonts/jetbrain-mono/JetBrainsMono-Regular.ttf").to_vec(),
        );
        FontSystem::new_with_locale_and_db("en-US".to_string(), db)
    }

    #[test]
    fn os_fallback_shapes_missing_cell_instead_of_primary_notdef() {
        let mut font_system = minimal_primary_font_system();
        let mut shaper = TermShaper::default();
        let attrs = Attrs::new().family(Family::Name("JetBrains Mono"));
        let metrics = Metrics::new(15.0, 18.0);
        let ch = 'ꦏ';

        let shaped = shaper
            .shape_cell(&mut font_system, metrics, ch, 0, &attrs)
            .expect("shape_cell must return a cell");
        if shaped.cache_key.glyph_id == 0 {
            // Host has no OS fallback font for this script; skip.
            return;
        }
        assert_ne!(
            shaped.cache_key.glyph_id, 0,
            "OS fallback must replace the primary .notdef"
        );
        let face = font_system
            .db()
            .face(shaped.cache_key.font_id)
            .expect("fallback face must exist in fontdb");
        assert_ne!(face.post_script_name, "JetBrainsMono-Regular");
        assert!(
            face.families
                .iter()
                .any(|(name, _)| name.to_ascii_lowercase().contains("javanese")),
            "expected a Javanese-capable OS face, got {:?}",
            face.families
        );

        let face_count = font_system.db().faces().count();
        let cached = shaper
            .shape_cell(&mut font_system, metrics, ch, 0, &attrs)
            .expect("cached fallback shape");
        assert_eq!(cached.cache_key, shaped.cache_key);
        assert_eq!(
            font_system.db().faces().count(),
            face_count,
            "cached fallback must not reload the font file or duplicate faces"
        );
    }

    #[test]
    fn os_fallback_replaces_duplicate_missing_cluster_glyphs_once() {
        let mut font_system = minimal_primary_font_system();
        let mut shaper = TermShaper::default();
        let attrs = Attrs::new().family(Family::Name("JetBrains Mono"));
        let metrics = Metrics::new(15.0, 18.0);
        let cluster = "\u{a9b2}\u{a9ba}";

        let mut buf = Buffer::new(&mut font_system, metrics);
        buf.set_text(cluster, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut font_system, false);
        let mut raw_glyphs = Vec::new();
        for run in buf.layout_runs() {
            for glyph in run.glyphs.iter() {
                TermShaper::collect_layout_glyph(&mut raw_glyphs, cluster, 0, glyph);
            }
        }
        assert!(
            raw_glyphs.len() >= 2 && raw_glyphs.iter().all(|glyph| glyph.glyph_id == 0),
            "primary font should produce duplicate .notdef glyphs for one cluster"
        );

        let Some(face_id) = shaper.os_fallback.resolve(&mut font_system, cluster) else {
            return;
        };
        let expected = TermShaper::shape_with_face(&mut font_system, face_id, metrics, cluster, 0)
            .expect("resolved OS face should shape the cluster");

        let mut byte_to_logical = FxHashMap::default();
        let mut byte = 0;
        for ch in cluster.chars() {
            byte_to_logical.insert(byte, 0usize);
            byte += ch.len_utf8();
        }
        let cells = [Cell {
            ch: '\u{a9b2}',
            ..Cell::BLANK
        }];
        let glyphs = shaper.resolve_raw_glyphs(
            &mut font_system,
            metrics,
            &raw_glyphs,
            cluster,
            &byte_to_logical,
            &cells,
            &FontFamily::default(),
        );
        assert_eq!(
            glyphs.len(),
            expected.len(),
            "one missing cluster must be replaced once, not once per duplicate .notdef"
        );
        assert!(glyphs.iter().all(|glyph| {
            glyph.cache_key.glyph_id != 0
                && glyph.cache_key.font_id == face_id
                && glyph.constrain_width
        }));
    }

    #[test]
    fn wide_fallback_cluster_fits_grid_width_without_overlapping_neighbors() {
        let fg = [1.0; 4];
        let cell_w = 18.0_f32;
        let cell_h = 36.0_f32;
        let x = 20.0_f32;
        let meta = Glyph::for_test([0.0; 4], [-20, 24], [54, 30], false);
        let base = Cell {
            ch: '\u{a9b2}',
            ..Cell::BLANK
        };
        let cont = Cell {
            ch: WIDE_CONT,
            ..Cell::BLANK
        };

        for (cells, grid_w, is_wide) in [
            (vec![base], 1usize, false),
            (vec![base, cont], 2usize, true),
        ] {
            assert_eq!(TermShaper::cluster_grid_width(&cells, 0), grid_w);
            let limit = TermShaper::narrow_width_limit(&cells, 0, cell_w, grid_w, true);
            assert_eq!(limit, Some(cell_w * grid_w as f32));
            let mut out = Vec::new();
            TermShaper::emit_glyph_quad(
                meta,
                28.0,
                x,
                0.0,
                (cell_w, cell_h),
                is_wide,
                limit,
                fg,
                &mut out,
            );
            assert_eq!(out.len(), 1);
            let quad = out[0];
            assert!(quad.origin[0] >= x, "glyph leaked left of its cluster box");
            assert!(
                quad.origin[0] + quad.size[0] <= x + cell_w * grid_w as f32 + 0.01,
                "glyph width {} overflowed {} grid cells (is_wide={is_wide})",
                quad.size[0],
                grid_w
            );
        }
    }

    #[test]
    fn configured_fonts_keep_ligature_overflow_but_fallback_glyphs_constrain() {
        let source_code = Cell {
            ch: '-',
            ..Cell::BLANK
        };
        let javanese = Cell {
            ch: '\u{a9b2}',
            ..Cell::BLANK
        };
        let cell_w = 18.0_f32;
        let cells = [source_code, javanese];
        assert_eq!(
            TermShaper::narrow_width_limit(&cells, 0, cell_w, 1, false),
            None,
            "primary-font ligatures may keep their natural multi-cell width"
        );
        assert_eq!(
            TermShaper::narrow_width_limit(&cells, 1, cell_w, 1, true),
            Some(cell_w),
            "fallback glyphs must be constrained to their cluster cell"
        );
    }

    fn test_font_id() -> FontId {
        static ID: std::sync::OnceLock<FontId> = std::sync::OnceLock::new();
        *ID.get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_font_data(
                include_bytes!("../../../../../fonts/jetbrain-mono/JetBrainsMono-Regular.ttf")
                    .to_vec(),
            );
            db.faces().next().expect("bundled font face").id
        })
    }

    fn test_cached_glyph(
        logical_col: usize,
        layout_x: f32,
        advance: f32,
        phys_x: i32,
        phys_y: i32,
        level: unicode_bidi::Level,
    ) -> CachedRowGlyph {
        let (cache_key, _, _) = CacheKey::new(
            test_font_id(),
            0,
            12.0,
            (0.0, 0.0),
            Weight::NORMAL,
            CacheKeyFlags::empty(),
        );
        CachedRowGlyph {
            logical_col,
            logical_end_col: logical_col + 1,
            cache_key,
            is_color: false,
            constrain_width: false,
            layout_x,
            advance,
            phys_x,
            phys_y,
            level,
        }
    }

    fn row_cells(text: &str, cols: usize) -> Vec<Cell> {
        let mut cells = vec![Cell::BLANK; cols];
        for (i, ch) in text.chars().take(cols).enumerate() {
            cells[i].ch = ch;
        }
        cells
    }

    #[test]
    fn rtl_run_placement_keeps_cursive_joins_continuous_across_cells() {
        let text = "به نویکس";
        let cols = 12;
        let cells = row_cells(text, cols);
        let bidi = bidi::map_row(&cells);
        let cell_w = 16.8_f32;
        let row_y = 40.0_f32;
        let baseline_y = 26.88_f32;
        let advances = [15.0_f32, 9.0, 15.0, 15.0, 17.0, 36.0, 14.0, 8.0];
        let mut layout_x = 0.0f32;
        let mut glyphs = Vec::new();
        // cosmic-text with the LRM-forced LTR base emits an RTL run in
        // left-to-right visual order (increasing x, decreasing logical col).
        for (visual, advance) in advances.iter().copied().enumerate() {
            let logical = bidi.visual_to_logical_col(visual);
            glyphs.push(test_cached_glyph(
                logical,
                layout_x,
                advance,
                layout_x as i32,
                0,
                unicode_bidi::Level::rtl(),
            ));
            layout_x += advance;
        }
        let placements =
            TermShaper::complex_run_placements(&glyphs, &cells, &bidi, 10.0, (cell_w, 33.6));
        let expected_width = text.chars().count() as f32 * cell_w;
        let expected_scale = expected_width / layout_x;
        let first = placements[0].expect("first glyph placed");
        assert!(first.shaped, "Persian run must use shaped placement");
        assert!((first.alloc_x - 10.0).abs() < 0.01);
        assert!(
            (first.scale_x - expected_scale).abs() < 1e-4,
            "scale {} != {}",
            first.scale_x,
            expected_scale
        );
        assert!(
            placements.iter().all(|p| {
                p.is_some_and(|p| {
                    p.shaped
                        && (p.alloc_x - first.alloc_x).abs() < 0.01
                        && (p.scale_x - first.scale_x).abs() < 1e-5
                })
            }),
            "all connected glyphs must stay in one shaped run"
        );

        // Emit quads with synthetic glyph boxes equal to advances: respecting
        // shaper advances * scaled, every consecutive connected glyph must be
        // flush (no cell-snapped gaps).
        let mut prev_right: Option<f32> = None;
        for (glyph, placement) in glyphs.iter().zip(placements.iter()) {
            let placement = placement.unwrap();
            let advance = glyph.advance;
            let meta = Glyph::for_test([0.0; 4], [0, 0], [advance.round() as u32, 12], false);
            let mut out = Vec::new();
            TermShaper::emit_positioned_glyph_quad(
                meta, placement, glyph, baseline_y, row_y, [1.0; 4], &mut out,
            );
            assert_eq!(out.len(), 1);
            let quad = out[0];
            if let Some(prev) = prev_right {
                assert!(
                    (quad.origin[0] - prev).abs() < 0.05,
                    "gap/overlap between connected glyphs: next={} prev_right={}",
                    quad.origin[0],
                    prev
                );
            }
            prev_right = Some(quad.origin[0] + quad.size[0]);
            // The first glyph starts at the allocated left edge and the last
            // glyph's right edge lands exactly on the allocated right edge.
        }
        let last = placements.last().unwrap().unwrap();
        let last_glyph = glyphs.last().unwrap();
        let last_meta = Glyph::for_test(
            [0.0; 4],
            [0, 0],
            [last_glyph.advance.round() as u32, 12],
            false,
        );
        let mut last_out = Vec::new();
        TermShaper::emit_positioned_glyph_quad(
            last_meta,
            last,
            last_glyph,
            baseline_y,
            row_y,
            [1.0; 4],
            &mut last_out,
        );
        let right = last_out[0].origin[0] + last_out[0].size[0];
        assert!(
            (right - (10.0 + expected_width)).abs() < 0.1,
            "run must fill its allocated cell span: right={right}"
        );
        // Leave row_y used explicitly to mirror live emission coordinates.
        assert!(last_out[0].origin[1] >= 0.0 && row_y > 0.0);
    }

    #[test]
    fn shaped_glyph_keeps_offsets_and_does_not_clamp_diacritics_to_row() {
        let placement = RunPlacement {
            alloc_x: 100.0,
            scale_x: 1.1,
            natural_min: 10.0,
            shaped: true,
        };
        // A mark glyph with HarfBuzz x/y offsets baked into phys position and
        // raster placement, sitting above the row box (like tanween on ا).
        let glyph = test_cached_glyph(0, 10.0, 0.0, 10 + 19, -8, unicode_bidi::Level::rtl());
        let meta = Glyph::for_test([0.0; 4], [1, 24], [7, 8], false);
        let row_y = 50.0_f32;
        let baseline_y = 26.88_f32;
        let mut out = Vec::new();
        TermShaper::emit_positioned_glyph_quad(
            meta, placement, &glyph, baseline_y, row_y, [1.0; 4], &mut out,
        );
        assert_eq!(out.len(), 1);
        let quad = out[0];
        // x includes x_offset (+19) relative to natural_min, scaled by run scale.
        assert!((quad.origin[0] - (100.0 + (29.0 + 1.0 - 10.0) * 1.1)).abs() < 0.01);
        // y includes y_offset (phys_y=-8) and placement.top=24 without being
        // shifted/clamped down into the row box (it legitimately starts above
        // row_y) and without vertical shrinking.
        let expected_y = row_y + baseline_y - 8.0 - 24.0;
        assert!((quad.origin[1] - expected_y).abs() < 0.01);
        assert!(quad.origin[1] < row_y, "diacritic was clamped into its row");
        assert_eq!(quad.size[1], 8.0);
        assert!((quad.size[0] - 7.0 * 1.1).abs() < 0.01);
    }

    #[test]
    fn arabic_ligature_cluster_reserves_all_logical_cells() {
        let text = "لا";
        let cols = 4;
        let cells = row_cells(text, cols);
        let bidi = bidi::map_row(&cells);
        let cell_w = 16.8_f32;
        let pane_x = 10.0_f32;
        let mut glyph = test_cached_glyph(0, 0.0, 30.0, 0, 0, unicode_bidi::Level::rtl());
        glyph.logical_end_col = 2;

        let placements =
            TermShaper::complex_run_placements(&[glyph], &cells, &bidi, pane_x, (cell_w, 33.6));
        let placement = placements[0].expect("ligature must be placed");
        assert!(placement.shaped);
        assert!((placement.alloc_x - pane_x).abs() < 0.01);
        assert!((placement.scale_x - (2.0 * cell_w / 30.0)).abs() < 1e-4);
    }

    #[test]
    fn logical_span_for_bytes_includes_all_cells_in_ligature_cluster() {
        let global_text = "\u{200e}لاx";
        let mut map = FxHashMap::default();
        map.insert(3, 0);
        map.insert(5, 1);
        map.insert(7, 2);
        let (start_col, end_col) = TermShaper::logical_span_for_bytes(global_text, &map, 3, 7, 0);
        assert_eq!((start_col, end_col), (0, 2));
    }

    #[test]
    fn mixed_latin_rtl_runs_preserve_latin_grid_and_fit_rtl_span() {
        let text = "Hello به نویکس world";
        let cols = 30;
        let cells = row_cells(text, cols);
        let bidi = bidi::map_row(&cells);
        let cell_w = 16.8_f32;
        let pane_x = 20.0_f32;
        let mut glyphs = Vec::new();
        // Build glyphs in visual order matching cosmic-text + LRM output.
        let mut visual = 0usize;
        let mut rtl_cursor = 6.0 * cell_w;
        while visual < 20 {
            let logical = bidi.visual_to_logical_col(visual);
            let ch = cells[logical].ch;
            let (level, advance, layout_x) = if (6..14).contains(&visual) {
                let adv = match ch {
                    'س' => 35.5,
                    'ک' => 14.2,
                    'ی' => 8.4,
                    'و' => 13.2,
                    'ن' => 7.5,
                    ' ' => 16.8,
                    'ه' => 13.6,
                    _ => 7.5,
                };
                let x = rtl_cursor;
                rtl_cursor += adv;
                (unicode_bidi::Level::rtl(), adv, x)
            } else {
                (unicode_bidi::Level::ltr(), cell_w, visual as f32 * cell_w)
            };
            glyphs.push(test_cached_glyph(
                logical,
                layout_x,
                advance,
                layout_x as i32,
                0,
                level,
            ));
            visual += 1;
        }
        let placements =
            TermShaper::complex_run_placements(&glyphs, &cells, &bidi, pane_x, (cell_w, 33.6));
        let rtl: Vec<_> = glyphs
            .iter()
            .zip(placements.iter())
            .filter(|(g, _)| g.level.is_rtl())
            .collect();
        assert_eq!(
            rtl.len(),
            8,
            "RTL phrase including internal space is one run"
        );
        let first = placements
            .iter()
            .enumerate()
            .find(|(i, _)| glyphs[*i].level.is_rtl())
            .and_then(|(_, p)| *p)
            .unwrap();
        assert!(first.shaped);
        assert!((first.alloc_x - (pane_x + 6.0 * cell_w)).abs() < 0.01);
        let natural_w: f32 = rtl.iter().map(|(g, _)| g.advance).sum();
        let expected_scale = 8.0 * cell_w / natural_w;
        assert!((first.scale_x - expected_scale).abs() < 1e-4);
        // Latin glyphs stay on the legacy cell path (scale_x == 1, not shaped).
        for (glyph, placement) in glyphs.iter().zip(placements.iter()) {
            if !glyph.level.is_rtl() {
                let p = placement.unwrap();
                assert!(!p.shaped, "Latin cells must keep monospace alignment");
                assert_eq!(p.scale_x, 1.0);
            }
        }
    }
}
