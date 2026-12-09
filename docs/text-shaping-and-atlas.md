# Text Shaping and Glyph Atlas Hot Path

Implementation: `src/gui/render/components/term/shaper.rs`, `src/gui/text/atlas.rs`

## ASCII Fast-Path Cache

Most terminal output is printable ASCII (`0x20..=0x7e`) with simple SGR flags (normal, bold, italic, dim). `TermShaper` pre-warms and caches a flat array `ascii_cache: [Option<CachedAscii>; 95 * 4]` indexed directly by `(ch - 0x20, style_bucket)`:

- When a row contains no RTL, CJK, combining marks, or emoji clusters, `shape_row_range` bypasses `cosmic-text` layout entirely and emits background and glyph quads directly from `ascii_cache` with zero allocations.

## Complex Script, Bidi, and Emoji Shaping

Rows with non-ASCII content fall through to row-level rich-text shaping (`cosmic-text` + HarfBuzz + `unicode-bidi`):

- **Row LRU cache**: Shaped glyph runs are cached by `(row_cells_hash, style_key)` in an `LruCache` so unchanged complex rows replay directly into vertex buffers.
- **Per-script Persian/Arabic routing**: Style spans containing Persian or Arabic codepoints (`U+0600..=U+06FF`, Supplement, Extended-A/B, Presentation Forms, plus adjacent ZWNJ/ZWJ) are split into script sub-runs so Arabic/Persian glyphs always shape with the configured `perso_arabic` font (`Vazir Code FD-WOL` by default), even inside predominantly Latin lines.
- **Wide characters and emoji**: 2-cell CJK and emoji clusters (`U+FE0F`, ZWJ sequences) are tracked with `WIDE_CONT` placeholder cells and positioned strictly on integer-snapped `2 * cell_width` grid boundaries.

## Dual-Layer Glyph Atlas

`GlyphAtlas` packs rasterized glyphs via `etagere::AtlasAllocator` into two GPU textures:

- **Alpha atlas (`R8Unorm`)**: Monochrome text glyphs rasterized via `swash`.
- **Color atlas (`Rgba8UnormSrgb`)**: Color emoji bitmaps scaled with Lanczos3 downsampling to preserve crispness inside 2-cell slots, padded to prevent UV bleed.

Glyph cell metrics (`glyph_size`) are snapped to physical pixel multiples in `Context::measure_glyph` so cell backgrounds, box-drawing stems, and GPU scroll blits align without sub-pixel seams.
