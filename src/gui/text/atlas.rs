use core::f32;
#[cfg(test)]
use std::mem;
use std::{
    array,
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
    f32::consts::PI,
    sync::{OnceLock, atomic::Ordering as AtomicOrdering},
};

use cosmic_text::{CacheKey, CacheKeyFlags, FontSystem, SwashContent};
use etagere::{AllocId, AtlasAllocator, Size};
use rustc_hash::FxHashMap;
use swash::{
    scale::{Render, ScaleContext, Source, StrikeWith},
    zeno::{Format, Vector},
};
use wgpu::{
    Device, Extent3d, Origin3d, Queue, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture,
    TextureAspect, TextureDimension, TextureFormat, TextureUsages, wgt::TextureDescriptor,
};

use crate::color::SRGB_SUPPORTED;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LruEntry {
    key: CacheKey,
    last_used: u64,
}

impl LruEntry {
    fn new(key: CacheKey, last_used: u64) -> Self {
        Self { key, last_used }
    }
}

impl Ord for LruEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.last_used.cmp(&other.last_used)
    }
}

impl PartialOrd for LruEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Maps the requested glyph weight to the variable-font axis setting used by
/// the swash rasterizer. cosmic-text applies this axis while shaping, so the
/// rasterizer must request the same `wght` instance or variable fonts render
/// at their file-default instance (e.g. Adobe Source Code Pro defaults to 200).
fn variation_settings_for_weight(weight: cosmic_text::Weight) -> [(&'static str, f32); 1] {
    [("wght", f32::from(weight.0))]
}

/// Dynamic texture atlas for font glyphs.
pub struct Atlas {
    alloc: AtlasAllocator,
    scale_ctx: ScaleContext,
    cache: FxHashMap<CacheKey, Glyph>,
    lru_heap: BinaryHeap<Reverse<LruEntry>>,
    pub texture: Texture,
    size: u32,
    access_counter: u64,
    /// Incremented whenever an entry is evicted from the atlas so external
    /// fast-path caches (e.g. `TermShaper::ascii_cache`) can invalidate safely.
    generation: u64,
}

/// Metadata for a rasterized glyph in the atlas.
#[derive(Clone, Copy)]
pub struct Glyph {
    pub uv: [f32; 4],
    pub offset: [i32; 2],
    pub size: [u32; 2],
    pub is_color: bool,
    alloc_id: AllocId,
    last_used: u64,
}

#[cfg(test)]
impl Glyph {
    /// Constructs synthetic glyph metadata for geometry unit tests.
    pub fn for_test(uv: [f32; 4], offset: [i32; 2], size: [u32; 2], is_color: bool) -> Self {
        // `AllocId` only needs to be a distinct opaque token for tests; no
        // allocator is involved because this glyph is never inserted into Atlas.
        let alloc_id = unsafe { mem::zeroed() };
        Self {
            uv,
            offset,
            size,
            is_color,
            alloc_id,
            last_used: 0,
        }
    }
}

impl Atlas {
    /// Creates a new glyph atlas of the specified size.
    pub fn new(device: &Device, size: u32) -> Self {
        Self {
            alloc: AtlasAllocator::new(Size::new(size as _, size as _)),
            texture: device.create_texture(&TextureDescriptor {
                label: Some("glyph.atlas"),
                size: Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: if SRGB_SUPPORTED.load(AtomicOrdering::Acquire) {
                    TextureFormat::Rgba8UnormSrgb
                } else {
                    TextureFormat::Rgba8Unorm
                },
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }),
            size,
            scale_ctx: ScaleContext::new(),
            cache: FxHashMap::with_capacity_and_hasher(2048, Default::default()),
            lru_heap: BinaryHeap::new(),
            access_counter: 0,
            generation: 0,
        }
    }

    #[inline]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Retrieves a glyph from the atlas, rasterizing it if necessary.
    pub fn get(
        &mut self,
        queue: &Queue,
        font_system: &mut FontSystem,
        key: CacheKey,
    ) -> Option<Glyph> {
        self.access_counter += 1;
        let counter = self.access_counter;

        if let Some(glyph) = self.cache.get_mut(&key) {
            glyph.last_used = counter;
            return Some(*glyph);
        }

        self.insert(queue, font_system, key, counter)
    }

    fn insert(
        &mut self,
        queue: &Queue,
        font_system: &mut FontSystem,
        key: CacheKey,
        access_time: u64,
    ) -> Option<Glyph> {
        let font = font_system.get_font(key.font_id, key.font_weight)?;
        let swash_font = font.as_swash();
        let req_size = f32::from_bits(key.font_size_bits);
        let variations = variation_settings_for_weight(key.font_weight);

        // For color bitmap fonts (e.g. Apple Color Emoji `sbix`), request the
        // 160px master strike so we always downsample cleanly with linear
        // Lanczos-3 rather than upscaling a tiny 20px strike. Skip the 160px
        // scaler completely for outline fonts without color bitmap strikes.
        let (rasterized, from_hi_bitmap) = if swash_font.color_strikes().next().is_some() {
            let mut hi_scaler = self
                .scale_ctx
                .builder(swash_font)
                .size(160.0)
                .variations(variations)
                .build();
            Render::new(&[Source::ColorBitmap(StrikeWith::BestFit)])
                .format(Format::Alpha)
                .render(&mut hi_scaler, key.glyph_id)
                .map(|img| (img, true))
        } else {
            None
        }
        .or_else(|| {
            let mut scaler = self
                .scale_ctx
                .builder(swash_font)
                .size(req_size)
                .hint(!key.flags.contains(CacheKeyFlags::DISABLE_HINTING))
                .variations(variations)
                .build();
            Render::new(&[Source::ColorOutline(0), Source::Outline])
                .format(Format::Alpha)
                .offset(Vector::new(key.x_bin.as_float(), key.y_bin.as_float()))
                .render(&mut scaler, key.glyph_id)
                .map(|img| (img, false))
        })?;

        let width = rasterized.placement.width;
        let height = rasterized.placement.height;
        if width == 0 || height == 0 {
            return None;
        }

        let is_color = matches!(rasterized.content, SwashContent::Color);
        let mut glyph_left = rasterized.placement.left;
        let mut glyph_top = rasterized.placement.top;
        let (width, height, data) = match rasterized.content {
            SwashContent::Mask => {
                let mut rgba = Vec::with_capacity(rasterized.data.len() * 4);
                for alpha in rasterized.data {
                    rgba.extend_from_slice(&[255, 255, 255, alpha]);
                }
                (width, height, rgba)
            },
            SwashContent::SubpixelMask => {
                let mut rgba = Vec::with_capacity((rasterized.data.len() / 3) * 4);
                for chunk in rasterized.data.as_chunks::<3>().0 {
                    let alpha = ((chunk[0] as u16 + chunk[1] as u16 + chunk[2] as u16) / 3) as u8;
                    rgba.extend_from_slice(&[255, 255, 255, alpha]);
                }
                (width, height, rgba)
            },
            SwashContent::Color => {
                let target_px = (f32::from_bits(key.font_size_bits) * 0.94)
                    .round()
                    .clamp(12.0, 256.0) as u32;
                // Only trim + pad + Lanczos-3 downsample oversized bitmap
                // strikes (e.g. 160px Apple Color Emoji). COLR/CPAL color
                // outlines already rasterize at `req_size` and must not be
                // shrunk by an oversized padding apron.
                if from_hi_bitmap || width > target_px || height > target_px {
                    let (tw, th, trimmed, trim) =
                        trim_and_pad_rgba(&rasterized.data, width, height);
                    let scale = (target_px as f32 / tw as f32).min(target_px as f32 / th as f32);
                    let dst_w = ((tw as f32 * scale).round() as u32).max(1);
                    let dst_h = ((th as f32 * scale).round() as u32).max(1);
                    [glyph_left, glyph_top] = color_glyph_offset(
                        rasterized.placement.left,
                        rasterized.placement.top,
                        trim,
                        (tw, th),
                        (dst_w, dst_h),
                    );
                    if dst_w != tw || dst_h != th {
                        let resized = resize_rgba_lanczos3(&trimmed, tw, th, dst_w, dst_h);
                        (dst_w, dst_h, resized)
                    } else {
                        (tw, th, trimmed)
                    }
                } else {
                    (width, height, rasterized.data)
                }
            },
        };

        let padded_w = width + 2;
        let padded_h = height + 2;
        let padded = Size::new(padded_w as _, padded_h as _);
        let alloc = loop {
            if let Some(a) = self.alloc.allocate(padded) {
                break a;
            }
            if !self.evict_lru() {
                return None;
            }
        };

        // Upload with a 1px transparent zero border so bilinear filtering never
        // bleeds stale pixels from neighboring or previously evicted glyphs.
        let mut bordered = vec![0u8; (padded_w * padded_h * 4) as usize];
        let src_row_bytes = (width * 4) as usize;
        let dst_row_bytes = (padded_w * 4) as usize;
        for row in 0..height as usize {
            let src_off = row * src_row_bytes;
            let dst_off = (row + 1) * dst_row_bytes + 4;
            bordered[dst_off..dst_off + src_row_bytes]
                .copy_from_slice(&data[src_off..src_off + src_row_bytes]);
        }

        let alloc_x = alloc.rectangle.min.x as u32;
        let alloc_y = alloc.rectangle.min.y as u32;
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: Origin3d {
                    x: alloc_x,
                    y: alloc_y,
                    z: 0,
                },
                aspect: TextureAspect::All,
            },
            &bordered,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_w * 4),
                rows_per_image: Some(padded_h),
            },
            Extent3d {
                width: padded_w,
                height: padded_h,
                depth_or_array_layers: 1,
            },
        );

        let x = alloc_x + 1;
        let y = alloc_y + 1;

        let glyph = Glyph {
            uv: [
                x as f32 / self.size as f32,
                y as f32 / self.size as f32,
                (x + width) as f32 / self.size as f32,
                (y + height) as f32 / self.size as f32,
            ],
            offset: [glyph_left, glyph_top],
            size: [width, height],
            is_color,
            alloc_id: alloc.id,
            last_used: access_time,
        };

        self.lru_heap.push(Reverse(LruEntry::new(key, access_time)));
        self.cache.insert(key, glyph);
        Some(glyph)
    }

    fn evict_lru(&mut self) -> bool {
        while let Some(Reverse(entry)) = self.lru_heap.pop() {
            if let Some(glyph) = self.cache.get(&entry.key) {
                if glyph.last_used == entry.last_used {
                    if let Some(removed) = self.cache.remove(&entry.key) {
                        self.alloc.deallocate(removed.alloc_id);
                        self.generation = self.generation.wrapping_add(1);
                        return true;
                    }
                } else {
                    self.lru_heap
                        .push(Reverse(LruEntry::new(entry.key, glyph.last_used)));
                }
            }
        }
        false
    }
}

#[inline]
fn srgb_u8_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        array::from_fn(|i| {
            let s = i as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

#[inline]
fn linear_to_srgb_u8(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let s = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Crop excess transparent outer rows/columns from an RGBA bitmap, then add a
/// small transparent apron (~4% of extent, min 2px) around the artwork so
/// Lanczos-3 resampling never clips anti-aliased silhouettes flat at the edge.
fn trim_and_pad_rgba(src: &[u8], w: u32, h: u32) -> (u32, u32, Vec<u8>, TrimInfo) {
    let uw = w as usize;
    let uh = h as usize;
    let mut min_x = uw;
    let mut min_y = uh;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    for y in 0..uh {
        let row = y * uw;
        for x in 0..uw {
            if src[(row + x) * 4 + 3] > 0 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x > max_x || min_y > max_y {
        return (w, h, src.to_vec(), TrimInfo::default());
    }
    let nw = max_x - min_x + 1;
    let nh = max_y - min_y + 1;
    let pad = ((nw.max(nh) as f32 * 0.08).ceil() as usize).clamp(6, 16);
    let pw = nw + pad * 2;
    let ph = nh + pad * 2;
    let mut out = vec![0u8; pw * ph * 4];
    for y in 0..nh {
        let src_start = ((min_y + y) * uw + min_x) * 4;
        let dst_start = ((y + pad) * pw + pad) * 4;
        out[dst_start..dst_start + nw * 4].copy_from_slice(&src[src_start..src_start + nw * 4]);
    }
    (
        pw as u32,
        ph as u32,
        out,
        TrimInfo {
            min_x: min_x as u32,
            min_y: min_y as u32,
            pad: pad as u32,
        },
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TrimInfo {
    min_x: u32,
    min_y: u32,
    pad: u32,
}

fn color_glyph_offset(
    placement_left: i32,
    placement_top: i32,
    trim: TrimInfo,
    src_size: (u32, u32),
    dst_size: (u32, u32),
) -> [i32; 2] {
    let sx = dst_size.0 as f32 / src_size.0.max(1) as f32;
    let sy = dst_size.1 as f32 / src_size.1.max(1) as f32;
    let left = ((placement_left + trim.min_x as i32 - trim.pad as i32) as f32 * sx).round() as i32;
    let top = ((placement_top - trim.min_y as i32 + trim.pad as i32) as f32 * sy).round() as i32;
    [left, top]
}

#[inline]
fn lanczos3_weight(x: f32) -> f32 {
    let ax = x.abs();
    if ax < 1e-6 {
        1.0
    } else if ax >= 3.0 {
        0.0
    } else {
        let pi_x = PI * ax;
        let pi_x_3 = pi_x / 3.0;
        (pi_x.sin() / pi_x) * (pi_x_3.sin() / pi_x_3)
    }
}

/// Separable Lanczos-3 resampler in linear premultiplied RGBA space for
/// highest-quality color emoji scaling at exact 1:1 physical pixel dimensions.
fn resize_rgba_lanczos3(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let srgb_lut = srgb_u8_to_linear_lut();

    // Pass 1: horizontal resample src (sw × sh) -> tmp (dw × sh) in linear premultiplied f32 RGBA.
    // Precompute normalized filter taps once per destination column instead of
    // re-evaluating `sin()` inside the `y` loop.
    let mut tmp = vec![0.0f32; dw * sh * 4];
    let x_scale = sw as f32 / dw as f32;
    let x_support = 3.0 * x_scale.max(1.0);
    let x_inv = 1.0 / x_scale.max(1.0);
    let mut weights: Vec<f32> = Vec::with_capacity((x_support.ceil() as usize * 2 + 4).max(8));

    for dx in 0..dw {
        let center = (dx as f32 + 0.5) * x_scale - 0.5;
        let left = (center - x_support).floor().max(0.0) as usize;
        let right = (center + x_support).ceil().min((sw - 1) as f32) as usize;

        weights.clear();
        let mut w_sum = 0.0f32;
        for sx in left..=right {
            let w = lanczos3_weight((sx as f32 - center) * x_inv);
            weights.push(w);
            w_sum += w;
        }
        if w_sum.abs() <= 1e-6 {
            continue;
        }
        let inv = 1.0 / w_sum;
        for w in &mut weights {
            *w *= inv;
        }

        for y in 0..sh {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            let row_base = y * sw;
            for (tap_idx, &w) in weights.iter().enumerate() {
                let off = (row_base + left + tap_idx) * 4;
                let sa = src[off + 3] as f32 * (1.0 / 255.0);
                if sa > 0.0 {
                    let aw = sa * w;
                    r += srgb_lut[src[off] as usize] * aw;
                    g += srgb_lut[src[off + 1] as usize] * aw;
                    b += srgb_lut[src[off + 2] as usize] * aw;
                    a += aw;
                }
            }
            let dst_off = (y * dw + dx) * 4;
            tmp[dst_off] = r;
            tmp[dst_off + 1] = g;
            tmp[dst_off + 2] = b;
            tmp[dst_off + 3] = a;
        }
    }

    // Pass 2: vertical resample tmp (dw × sh) -> dst (dw × dh), un-premultiply & encode sRGB.
    let mut dst = vec![0u8; dw * dh * 4];
    let y_scale = sh as f32 / dh as f32;
    let y_support = 3.0 * y_scale.max(1.0);
    let y_inv = 1.0 / y_scale.max(1.0);

    for dy in 0..dh {
        let center = (dy as f32 + 0.5) * y_scale - 0.5;
        let top = (center - y_support).floor().max(0.0) as usize;
        let bottom = (center + y_support).ceil().min((sh - 1) as f32) as usize;

        weights.clear();
        let mut w_sum = 0.0f32;
        for sy in top..=bottom {
            let w = lanczos3_weight((sy as f32 - center) * y_inv);
            weights.push(w);
            w_sum += w;
        }
        if w_sum.abs() <= 1e-6 {
            continue;
        }
        let inv = 1.0 / w_sum;
        for w in &mut weights {
            *w *= inv;
        }

        for dx in 0..dw {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            for (tap_idx, &w) in weights.iter().enumerate() {
                let off = ((top + tap_idx) * dw + dx) * 4;
                r += tmp[off] * w;
                g += tmp[off + 1] * w;
                b += tmp[off + 2] * w;
                a += tmp[off + 3] * w;
            }
            let out_off = (dy * dw + dx) * 4;
            let pa = a.clamp(0.0, 1.0);
            if pa > 1e-4 {
                dst[out_off] = linear_to_srgb_u8(r / pa);
                dst[out_off + 1] = linear_to_srgb_u8(g / pa);
                dst[out_off + 2] = linear_to_srgb_u8(b / pa);
                dst[out_off + 3] = (pa * 255.0).round() as u8;
            }
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_variations_request_metrics_weight_axis() {
        assert_eq!(
            variation_settings_for_weight(cosmic_text::Weight::NORMAL),
            [("wght", 400.0)]
        );
        assert_eq!(
            variation_settings_for_weight(cosmic_text::Weight::BOLD),
            [("wght", 700.0)]
        );
    }

    #[test]
    fn lanczos3_downsamples_uniform_color_without_drift() {
        let mut src = vec![0u8; 64 * 64 * 4];
        for px in src.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[200, 100, 50, 255]);
        }
        let dst = resize_rgba_lanczos3(&src, 64, 64, 16, 16);
        assert_eq!(dst.len(), 16 * 16 * 4);
        for px in dst.as_chunks::<4>().0 {
            assert!((px[0] as i32 - 200).abs() <= 1, "r={}", px[0]);
            assert!((px[1] as i32 - 100).abs() <= 1, "g={}", px[1]);
            assert!((px[2] as i32 - 50).abs() <= 1, "b={}", px[2]);
            assert_eq!(px[3], 255);
        }
    }
    #[test]
    fn medium_face_rasterizes_heavier_than_regular() {
        use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, fontdb};
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../../../fonts/inter/Inter_18pt-Regular.ttf").to_vec());
        db.load_font_data(include_bytes!("../../../fonts/inter/Inter_18pt-Medium.ttf").to_vec());
        let mut fs = FontSystem::new_with_locale_and_db("en-US".to_string(), db);
        let raster = |weight: Weight, fs: &mut FontSystem| -> (String, u64) {
            let mut buf = Buffer::new(fs, Metrics::new(24.0, 28.8));
            let attrs = Attrs::new()
                .family(Family::Name("Inter 18pt"))
                .weight(weight);
            buf.set_text("Hamburgefonstiv", &attrs, Shaping::Advanced, None);
            buf.shape_until_scroll(fs, false);
            let mut total = 0u64;
            let mut face = String::new();
            for run in buf.layout_runs() {
                for g in run.glyphs.iter() {
                    let key = g.physical((0.0, 0.0), 1.0).cache_key;
                    if face.is_empty() {
                        face = fs
                            .db()
                            .face(key.font_id)
                            .map(|f| f.post_script_name.clone())
                            .unwrap_or_default();
                    }
                    let font = fs.get_font(key.font_id, key.font_weight).unwrap();
                    let swash = font.as_swash();
                    let mut ctx = ScaleContext::new();
                    let mut scaler = ctx
                        .builder(swash)
                        .size(24.0)
                        .variations(variation_settings_for_weight(key.font_weight))
                        .build();
                    let img = Render::new(&[Source::Outline])
                        .format(Format::Alpha)
                        .render(&mut scaler, key.glyph_id)
                        .unwrap();
                    total += img.data.iter().map(|&a| u64::from(a)).sum::<u64>();
                }
            }
            (face, total)
        };
        let (regular_face, regular_ink) = raster(Weight::NORMAL, &mut fs);
        let (medium_face, medium_ink) = raster(Weight::MEDIUM, &mut fs);
        assert_eq!(regular_face, "Inter18pt-Regular");
        assert_eq!(medium_face, "Inter18pt-Medium");
        assert!(
            medium_ink > regular_ink,
            "medium {medium_ink} should be heavier than regular {regular_ink}"
        );
    }

    #[test]
    fn color_bitmap_offsets_are_scaled_and_cropped() {
        // Synthetic 160px Apple Color Emoji style placement.
        let trim = TrimInfo {
            min_x: 2,
            min_y: 4,
            pad: 13,
        };
        let offset = color_glyph_offset(0, 140, trim, (186, 186), (23, 23));
        assert_eq!(offset, [-1, 18]);
        assert!(
            offset[1] < 140,
            "top offset must be scaled to the target font size"
        );
    }
}
