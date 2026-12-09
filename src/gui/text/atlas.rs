use core::f32;
use std::{
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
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
                format: if SRGB_SUPPORTED.load(std::sync::atomic::Ordering::Acquire) {
                    TextureFormat::Rgba8UnormSrgb
                } else {
                    TextureFormat::Rgba8Unorm
                },
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            }),
            size,
            scale_ctx: ScaleContext::new(),
            cache: FxHashMap::with_capacity_and_hasher(512, Default::default()),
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
        let mut scaler = self
            .scale_ctx
            .builder(font.as_swash())
            .size(f32::from_bits(key.font_size_bits))
            .hint(!key.flags.contains(CacheKeyFlags::DISABLE_HINTING))
            .build();

        let rasterized = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(key.x_bin.as_float(), key.y_bin.as_float()))
        .render(&mut scaler, key.glyph_id)?;

        let width = rasterized.placement.width;
        let height = rasterized.placement.height;
        if width == 0 || height == 0 {
            return None;
        }

        let is_color = matches!(rasterized.content, SwashContent::Color);
        let data = match rasterized.content {
            SwashContent::Mask => {
                let mut rgba = Vec::with_capacity(rasterized.data.len() * 4);
                for alpha in rasterized.data {
                    rgba.extend_from_slice(&[255, 255, 255, alpha]);
                }
                rgba
            },
            SwashContent::SubpixelMask => {
                let mut rgba = Vec::with_capacity((rasterized.data.len() / 3) * 4);
                for chunk in rasterized.data.as_chunks::<3>().0 {
                    let alpha = ((chunk[0] as u16 + chunk[1] as u16 + chunk[2] as u16) / 3) as u8;
                    rgba.extend_from_slice(&[255, 255, 255, alpha]);
                }
                rgba
            },
            SwashContent::Color => rasterized.data,
        };

        let padded = Size::new((width + 2) as _, (height + 2) as _);
        let alloc = loop {
            if let Some(a) = self.alloc.allocate(padded) {
                break a;
            }
            if !self.evict_lru() {
                return None;
            }
        };

        let x = alloc.rectangle.min.x as u32 + 1;
        let y = alloc.rectangle.min.y as u32 + 1;
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: Origin3d { x, y, z: 0 },
                aspect: TextureAspect::All,
            },
            &data,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let glyph = Glyph {
            uv: [
                x as f32 / self.size as f32,
                y as f32 / self.size as f32,
                (x + width) as f32 / self.size as f32,
                (y + height) as f32 / self.size as f32,
            ],
            offset: [rasterized.placement.left, rasterized.placement.top],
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
