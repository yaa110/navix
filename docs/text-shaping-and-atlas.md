# Text Shaping and Glyph Atlas Hot Path

Implementation: `src/gui/render/components/term/shaper.rs`, `src/gui/render/components/term/blocks.rs`, `src/gui/text/atlas.rs`

## ASCII & Direct CMAP Fast-Path Caches

Simple LTR rows (no RTL, combining marks, or adjacent ligature operators) bypass full HarfRust row shaping via a three-tier cache:

- **ASCII flat array (`ascii_cache`)**: Pre-warmed `[Option<CachedAscii>; 96 * 4]` indexed directly by `(ch - 0x20, style_bucket)` for printable ASCII (`0x20..=0x7e`) with zero hashing or `FontSystem` borrows.
- **L1 `cell_cache` & L2 `glyph_key_cache` (`FxBuildHasher` LRU)**: Single standalone non-ASCII codepoints resolve through `cell_cache` (16,384 entries, caching both hits and misses). When atlas eviction bumps `atlas.generation()`, L1 is cleared while L2 `glyph_key_cache` (65,536 entries) survives so evicted glyphs re-rasterize directly from their `CacheKey` without re-running font fallback.
- **L3 direct `swash` CMAP lookup (`fallback_fonts`)**: Per-style-bucket discovered fonts (primary at index 0, color emoji fonts next, then monochrome fallbacks) resolve new codepoints via `font.as_swash().charmap().map(ch)` in ~20 ns, invoking `cosmic-text` / HarfRust only once per newly discovered fallback font.

## Complex Script, Bidi, and Emoji Shaping

Rows with non-ASCII content fall through to row-level rich-text shaping (`cosmic-text` + HarfBuzz + `unicode-bidi`):

- **Row LRU cache**: Shaped glyph runs are cached by `(row_cells_hash, style_key)` in an `LruCache` so unchanged complex rows replay directly into vertex buffers.
- **Per-script Persian/Arabic routing**: Style spans containing Persian or Arabic codepoints (`U+0600..=U+06FF`, Supplement, Extended-A/B, Presentation Forms, plus adjacent ZWNJ/ZWJ) are split into script sub-runs so Arabic/Persian glyphs always shape with the configured `perso_arabic` font (`Noto Sans Arabic` by default), even inside predominantly Latin lines.
- **Wide characters and emoji**: 2-cell CJK and emoji clusters (`U+FE0F`, ZWJ sequences) are tracked with `WIDE_CONT` placeholder cells and positioned strictly on integer-snapped `2 * cell_width` grid boundaries.

## Dual-Layer Glyph Atlas

`GlyphAtlas` packs rasterized glyphs via `etagere::AtlasAllocator` into two GPU textures:

- **Alpha atlas (`R8Unorm`)**: Monochrome text glyphs rasterized via `swash`.
- **Color atlas (`Rgba8UnormSrgb`)**: Color emoji bitmaps scaled with Lanczos3 downsampling to preserve crispness inside 2-cell slots, padded to prevent UV bleed.

Glyph cell metrics (`glyph_size`) are snapped to physical pixel multiples in `Context::measure_glyph` so cell backgrounds, box-drawing stems, and GPU scroll blits align without sub-pixel seams.

## Geometric Box & Block Elements

Box drawing (`U+2500..=U+257F`) and block elements (`U+2580..=U+259F`) bypass font shaping and the glyph atlas entirely. Both use `cell_bounds` to snap cell edges to exact integer physical pixels; block halves, eighths, and quadrants share deterministic round-half-up split lines so adjacent rows and half-blocks tile with zero hairline seams or antialiased corner fringes. Shade characters (`░`, `▒`, `▓`) composite the resolved foreground over the cell background in linear light, preserving opaque alpha.

Monospace/fallback glyph quads are scaled and clamped to their own row so tall glyphs never leave slivers in the row below, while shaped RTL runs keep their true vertical metrics and may overhang neighboring row bands; the dirty tracker expands damage to those adjacent rows so the overhang is cleared and repainted cleanly. `clip_pane_vertices` clips both backgrounds and glyphs—with proportional UV adjustment—to integer-snapped physical pane bounds on full and incremental redraws.
