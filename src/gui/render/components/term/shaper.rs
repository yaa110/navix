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
    /// (visual_col, logical_col, rel_x, cache_key, is_color)
    glyphs: Vec<(usize, usize, f32, CacheKey, bool)>,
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
        let _bidi_map = bidi::map_row(cells);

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

            let base_bg = Self::resolve_color(theme, if is_inverse { anchor.fg } else { anchor.bg }, false);
            let sel_bg: [f32; 4] = (&theme.surface.selection.background).into();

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
            if span_is_rtl || any_selected {
                // Per-cell backgrounds: RTL needs visual alignment; selection needs
                // per-cell highlight without splitting shaped text.
                for visual_i in 0..span_cells {
                    let logical_i = if span_is_rtl {
                        span_cells.saturating_sub(1).saturating_sub(visual_i)
                    } else {
                        visual_i
                    };
                    let abs_col = span_start + logical_i;
                    let selected = selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
                    let bg_x = (pane_x + (span_start + visual_i) as f32 * glyph_wh.0).round();
                    let bg_w = ((pane_x + (span_start + visual_i + 1) as f32 * glyph_wh.0).round()
                        - bg_x)
                        .max(1.0);
                    bg_vertices.push(BgVertex {
                        origin: [bg_x, bg_y],
                        size: [bg_w, bg_h],
                        color: if selected { sel_bg } else { base_bg },
                    });
                }
            } else {
                let bg_x = (pane_x + span_start as f32 * glyph_wh.0).round();
                let bg_w =
                    ((pane_x + (span_start + span_cells) as f32 * glyph_wh.0).round() - bg_x)
                        .max(1.0);
                bg_vertices.push(BgVertex {
                    origin: [bg_x, bg_y],
                    size: [bg_w, bg_h],
                    color: base_bg,
                });
            }

            if is_hidden {
                continue;
            }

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

            // Map byte offsets to logical column indices within the span.
            // Visual placement is derived from the shaper's layout (`glyph.x`)
            // so BiDi reordering works for mixed LTR/RTL content.
            let mut byte_to_logical_col = FxHashMap::default();
            let mut current_byte = 0usize;
            for (i, c) in span_slice.iter().enumerate() {
                if c.ch != WIDE_CONT {
                    byte_to_logical_col.insert(current_byte, i);
                    current_byte += c.ch.len_utf8();
                    // Advance past any suffix bytes — they belong to the same column.
                    if c.extra_index != 0 {
                        let idx = c.extra_index as usize - 1;
                        if let Some(extra) = extra_table.get(idx) {
                            for &sc in &extra.suffix[..extra.suffix_len as usize] {
                                current_byte += sc.len_utf8();
                            }
                        }
                    }
                }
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

            let key = Self::hash_key(text.as_str(), anchor.flags, glyph_wh.1, span_is_rtl);
            if !self.cache.contains(&key) {
                let mut buf = Buffer::new(&mut font_system, metrics);
                buf.set_text(text.as_str(), &attrs, Shaping::Advanced, None);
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
                                text
                            );
                            continue;
                        }
                        let phys = glyph.physical((0.0, 0.0), 1.0);
                        let logical_col =
                            *byte_to_logical_col.get(&glyph.start).unwrap_or(&0);
                        // Snap to the fixed terminal grid. For predominantly RTL spans,
                        // use the mirrored logical column to stay consistent with
                        // per-cell background/decoration mirroring (avoids misalignment).
                        // `glyph.x`-based placement is better for complex mixed BiDi but
                        // requires a full visual map for backgrounds/decorations.
                        let visual_col = if span_is_rtl {
                            span_cells.saturating_sub(1).saturating_sub(logical_col)
                        } else if glyph_wh.0 > 0.0 {
                            (glyph.x / glyph_wh.0).round().max(0.0) as usize
                        } else {
                            logical_col
                        };
                        // Clamp to span to avoid drawing outside the row/stack.
                        let visual_col = visual_col.min(span_cells.saturating_sub(1));
                        glyphs.push((visual_col, logical_col, phys.x as f32, phys.cache_key, false));
                    }
                }
                for (_, _, _, key, is_color) in glyphs.iter_mut() {
                    if let Some(meta) = atlas.get(queue, &mut font_system, *key) {
                        *is_color = meta.is_color;
                    }
                }

                self.cache.put(key, CachedGlyphs { glyphs, baseline_y });
            }
            let cached = self.cache.get(&key).unwrap();

            let base_fg = {
                let mut c = Self::resolve_color(theme, if is_inverse { anchor.bg } else { anchor.fg }, true);
                if anchor.flags & FLAG_DIM != 0 {
                    c[3] = 0.5;
                }
                c
            };
            let sel_fg: [f32; 4] = (&theme.surface.selection.foreground).into();

            for (visual_col, logical_col, _rel_x, cache_key, is_color) in cached.glyphs.iter() {
                let Some(meta) = atlas.get(queue, &mut font_system, *cache_key) else {
                    continue;
                };
                let abs_col = span_start + *logical_col;
                let cell_selected = selection.is_some_and(|sel| Self::is_cell_selected(sel, logical_row, abs_col));
                let mut fg = if cell_selected { sel_fg } else { base_fg };
                if !cell_selected && anchor.flags & FLAG_DIM != 0 {
                    fg[3] = 0.5;
                }
                let cell_x = pane_x + (span_start + *visual_col) as f32 * glyph_wh.0;
                glyph_vertices.push(GlyphVertex {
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

            Self::decorations(
                &mut bg_vertices,
                &mut glyph_vertices,
                &cells[span_start..span_end],
                span_start,
                span_cells,
                span_is_rtl,
                (pane_x, row_y),
                glyph_wh,
                base_fg,
            );
        }

        (bg_vertices, glyph_vertices)
    }

    fn decorations(
        bg_vertices: &mut Vec<BgVertex>,
        glyph_vertices: &mut Vec<GlyphVertex>,
        cells: &[Cell],
        span_start: usize,
        span_cells: usize,
        span_is_rtl: bool,
        pos: (f32, f32),
        glyph_wh: (f32, f32),
        color: [f32; 4],
    ) {
        let (pane_x, row_y) = pos;
        let row_y_rounded = row_y.round();
        for (i, cell) in cells.iter().enumerate() {
            let flags = cell.flags;
            let visual_i = if span_is_rtl {
                span_cells.saturating_sub(1).saturating_sub(i)
            } else {
                i
            };
            let x = (pane_x + (span_start + visual_i) as f32 * glyph_wh.0).round();
            let w = ((pane_x + (span_start + visual_i + 1) as f32 * glyph_wh.0).round() - x).max(1.0);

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

    fn hash_key(text: &str, flags: u16, glyph_h: f32, rtl_family: bool) -> u64 {
        let mut h = FxHasher::default();
        text.hash(&mut h);
        flags.hash(&mut h);
        glyph_h.to_bits().hash(&mut h);
        rtl_family.hash(&mut h);
        h.finish()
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
