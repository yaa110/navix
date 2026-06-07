use std::hash::{Hash, Hasher};

use cosmic_text::{Buffer, CacheKey, Metrics, Shaping};
use rustc_hash::{FxHashMap, FxHasher};
use wgpu::Queue;

use crate::{
    gui::{
        Context,
        render::components::term::{BgVertex, GlyphVertex},
        text::Atlas,
    },
    manifest::Theme,
    term::{
        self, Cell, FLAG_CURLY_UNDERLINE, FLAG_DASHED_UNDERLINE, FLAG_DOTTED_UNDERLINE,
        FLAG_DOUBLE_UNDERLINE, FLAG_FRAMED, FLAG_OVERLINED, FLAG_STRIKETHROUGH, FLAG_UNDERLINE,
        WIDE_CONT,
    },
};

pub struct Shaper<'a> {
    cache: FxHashMap<u64, CachedGlyphs>,
    queue: &'a Queue,
}

/// Cached shaped glyph data for one text run.
#[derive(Clone)]
struct CachedGlyphs {
    glyphs: Vec<(f32, CacheKey, bool)>,
}

impl<'a> Shaper<'a> {
    pub fn new(queue: &'a Queue) -> Self {
        Self {
            cache: FxHashMap::default(),
            queue,
        }
    }

    /// Shapes a single terminal row into bg and glyph vertices.
    ///
    /// All positions are in physical pixels relative to the pane's content origin.
    pub fn shape_row(
        &mut self,
        ctx: &mut Context,
        atlas: &mut Atlas,
        cells: &[Cell],
        row_y: f32,
        glyph_wh: (f32, f32),
        visible_cols: usize,
        pane_x: f32,
    ) -> (Vec<BgVertex>, Vec<GlyphVertex>) {
        let mut bg_vertices = Vec::new();
        let mut glyph_vertices = Vec::new();

        let font = ctx.config.terminal.font_family.attrs();
        let theme = ctx.config.theme(ctx.is_dark);
        let mut font_system = ctx.config.terminal.font_family.font_system().borrow_mut();

        let metrics = Metrics::new(glyph_wh.1, glyph_wh.1);
        let total_cols = cells.len();
        let end = visible_cols.min(total_cols);

        let mut col = 0;
        while col < end {
            if col < total_cols && cells[col].ch == WIDE_CONT {
                col += 1;
                continue;
            }

            let span_start = col;
            let anchor = &cells[col.min(total_cols.saturating_sub(1))];
            while col < end && col < total_cols {
                let c = &cells[col];
                if c.ch == WIDE_CONT {
                    col += 1;
                    continue;
                }
                if c.fg != anchor.fg || c.bg != anchor.bg || c.flags != anchor.flags {
                    break;
                }
                col += 1;
            }
            let span_end = col.min(total_cols);
            let span_cells = span_end - span_start;

            let text = cells[span_start..span_end]
                .iter()
                .filter(|c| c.ch != WIDE_CONT)
                .map(|c| c.ch)
                .collect::<String>();
            if text.is_empty() {
                continue;
            }

            bg_vertices.push(BgVertex {
                origin: [pane_x + span_start as f32 * glyph_wh.0, row_y],
                size: [span_cells as f32 * glyph_wh.0, glyph_wh.1],
                color: Self::resolve_color(theme, anchor.bg, false),
            });

            let key = Self::hash_key(text.as_str(), anchor.flags, glyph_wh.1);
            let cached = self.cache.entry(key).or_insert_with(|| {
                let mut buf = Buffer::new(&mut *font_system, metrics);
                buf.set_text(text.as_str(), &font, Shaping::Advanced, None);
                buf.shape_until_scroll(&mut *font_system, false);

                let mut glyphs = Vec::new();
                for run in buf.layout_runs() {
                    for glyph in run.glyphs.iter() {
                        let phys = glyph.physical((0.0, 0.0), 1.0);
                        glyphs.push((phys.x as f32, phys.cache_key, false));
                    }
                }
                for (_, key, is_color) in glyphs.iter_mut() {
                    if let Some(meta) = atlas.get(self.queue, &mut *font_system, *key) {
                        *is_color = meta.is_color;
                    }
                }

                CachedGlyphs { glyphs }
            });

            let fg_color = Self::resolve_color(theme, anchor.fg, true);
            let span_x = pane_x + span_start as f32 * glyph_wh.0;
            for (rel_x, cache_key, is_color) in cached.glyphs.iter() {
                let Some(meta) = atlas.get(self.queue, &mut *font_system, *cache_key) else {
                    continue;
                };
                glyph_vertices.push(GlyphVertex {
                    origin: [
                        span_x + rel_x + meta.offset[0] as f32,
                        row_y - meta.offset[1] as f32,
                    ],
                    size: [meta.size[0] as f32, meta.size[1] as f32],
                    uv: meta.uv,
                    color: if *is_color {
                        [1.0, 1.0, 1.0, fg_color[3]]
                    } else {
                        fg_color
                    },
                    flags: [if *is_color { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
                });
            }

            Self::decorations(
                &mut bg_vertices,
                &mut glyph_vertices,
                cells,
                span_start,
                span_end,
                pane_x,
                row_y,
                glyph_wh,
                fg_color,
            );
        }

        (bg_vertices, glyph_vertices)
    }

    fn decorations(
        bg_vertices: &mut Vec<BgVertex>,
        glyph_vertices: &mut Vec<GlyphVertex>,
        cells: &[Cell],
        start: usize,
        end: usize,
        pane_x: f32,
        row_y: f32,
        glyph_wh: (f32, f32),
        color: [f32; 4],
    ) {
        for i in start..end.min(cells.len()) {
            let flags = cells[i].flags;
            let x = pane_x + i as f32 * glyph_wh.0;

            if flags & FLAG_UNDERLINE != 0 {
                let t = (glyph_wh.1 * 0.08).max(1.0);
                bg_vertices.push(BgVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.85],
                    size: [glyph_wh.0, t],
                    color,
                });
            }

            if flags & FLAG_STRIKETHROUGH != 0 {
                let t = (glyph_wh.1 * 0.08).max(1.0);
                bg_vertices.push(BgVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.45],
                    size: [glyph_wh.0, t],
                    color,
                });
            }

            if flags & FLAG_DOUBLE_UNDERLINE != 0 {
                let t = (glyph_wh.1 * 0.06).max(1.0);
                bg_vertices.push(BgVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.88],
                    size: [glyph_wh.0, t],
                    color,
                });
                bg_vertices.push(BgVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.78],
                    size: [glyph_wh.0, t],
                    color,
                });
            }

            if flags & FLAG_CURLY_UNDERLINE != 0 {
                let h = glyph_wh.1 * 0.25;
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.65],
                    size: [glyph_wh.0, h],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 2.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DOTTED_UNDERLINE != 0 {
                let h = glyph_wh.1 * 0.12;
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.88],
                    size: [glyph_wh.0, h],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 3.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_DASHED_UNDERLINE != 0 {
                let h = glyph_wh.1 * 0.12;
                glyph_vertices.push(GlyphVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.88],
                    size: [glyph_wh.0, h],
                    uv: [0.0; 4],
                    color,
                    flags: [0.0, 4.0, 0.0, 0.0],
                });
            }

            if flags & FLAG_OVERLINED != 0 {
                let t = (glyph_wh.1 * 0.06).max(1.0);
                bg_vertices.push(BgVertex {
                    origin: [x, row_y + glyph_wh.1 * 0.05],
                    size: [glyph_wh.0, t],
                    color,
                });
            }

            if flags & FLAG_FRAMED != 0 {
                let t = (glyph_wh.1 * 0.06).max(1.0);
                bg_vertices.extend_from_slice(&[
                    BgVertex {
                        origin: [x, row_y],
                        size: [glyph_wh.0, t],
                        color,
                    },
                    BgVertex {
                        origin: [x, row_y + glyph_wh.1 - t],
                        size: [glyph_wh.0, t],
                        color,
                    },
                    BgVertex {
                        origin: [x, row_y],
                        size: [t, glyph_wh.1],
                        color,
                    },
                    BgVertex {
                        origin: [x + glyph_wh.0 - t, row_y],
                        size: [t, glyph_wh.1],
                        color,
                    },
                ]);
            }
        }
    }

    fn hash_key(text: &str, flags: u16, glyph_h: f32) -> u64 {
        let mut h = FxHasher::default();
        text.hash(&mut h);
        flags.hash(&mut h);
        glyph_h.to_bits().hash(&mut h);
        h.finish()
    }

    fn resolve_color(theme: &Theme, code: u32, is_fg: bool) -> [f32; 4] {
        if term::color_is_default(code) {
            return if is_fg {
                (&theme.surface.primary.foreground).into()
            } else {
                (&theme.surface.primary.background).into()
            };
        }

        if term::color_is_palette(code) {
            return theme
                .palettes
                .from_index(code - 1)
                .unwrap_or(&theme.surface.primary.foreground)
                .into();
        }

        [
            ((code >> 24) & 0xff) as f32 / 255.0,
            ((code >> 16) & 0xff) as f32 / 255.0,
            ((code >> 8) & 0xff) as f32 / 255.0,
            1.0,
        ]
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }
}
