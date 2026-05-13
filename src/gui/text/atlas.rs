use core::f32;
use cosmic_text::{CacheKey, CacheKeyFlags, FontSystem, SwashContent};
use etagere::{AllocId, AtlasAllocator, Size};
use std::collections::HashMap;
use swash::{
    scale::{Render, ScaleContext, Source, StrikeWith},
    zeno::{Format, Vector},
};
use wgpu::{
    Device, Extent3d, Origin3d, Queue, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture,
    TextureAspect, TextureDimension, TextureFormat, TextureUsages, wgt::TextureDescriptor,
};

pub struct Atlas {
    alloc: AtlasAllocator,
    scale_ctx: ScaleContext,
    cache: HashMap<CacheKey, Glyph>,
    pub texture: Texture,
    size: u32,
    access_counter: u64,
}

#[derive(Clone)]
pub struct Glyph {
    pub uv: [f32; 4], // u_min, v_min, u_max, v_max
    pub offset: [i32; 2],
    pub size: [u32; 2],
    pub is_color: bool,
    alloc_id: AllocId,
    last_used: u64,
}

impl Atlas {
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
                format: TextureFormat::Rgba8UnormSrgb,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            }),
            size,
            scale_ctx: ScaleContext::new(),
            cache: HashMap::new(),
            access_counter: 0,
        }
    }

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
            return Some(glyph.clone());
        }

        self.insert(queue, font_system, key)
    }

    fn insert(
        &mut self,
        queue: &Queue,
        font_system: &mut FontSystem,
        key: CacheKey,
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
            }
            SwashContent::SubpixelMask => {
                let mut rgba = Vec::with_capacity((rasterized.data.len() / 3) * 4);
                for chunk in rasterized.data.chunks_exact(3) {
                    let alpha = ((chunk[0] as u16 + chunk[1] as u16 + chunk[2] as u16) / 3) as u8;
                    rgba.extend_from_slice(&[255, 255, 255, alpha]);
                }
                rgba
            }
            SwashContent::Color => rasterized.data,
        };

        // Allocate with 1-pixel padding on each side so neighboring glyphs
        // don't bleed under linear filtering. Evict LRU entries if the atlas
        // is full, retrying until space is found or the cache is exhausted.
        let padded = Size::new((width + 2) as _, (height + 2) as _);
        let alloc = loop {
            if let Some(a) = self.alloc.allocate(padded) {
                break a;
            }
            if !self.evict_lru() {
                return None;
            }
        };

        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: Origin3d {
                    x: alloc.rectangle.min.x as _,
                    y: alloc.rectangle.min.y as _,
                    z: 0,
                },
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

        // UVs map to the bitmap region only, not the padded allocation.
        let glyph = Glyph {
            uv: [
                alloc.rectangle.min.x as f32 / self.size as f32,
                alloc.rectangle.min.y as f32 / self.size as f32,
                (alloc.rectangle.min.x as u32 + width) as f32 / self.size as f32,
                (alloc.rectangle.min.y as u32 + height) as f32 / self.size as f32,
            ],
            offset: [rasterized.placement.left, rasterized.placement.top],
            size: [width, height],
            is_color,
            alloc_id: alloc.id,
            last_used: self.access_counter,
        };

        self.cache.insert(key, glyph.clone());
        Some(glyph)
    }

    fn evict_lru(&mut self) -> bool {
        let Some((&key, _)) = self.cache.iter().min_by_key(|(_, g)| g.last_used) else {
            return false;
        };
        let glyph = self.cache.remove(&key).unwrap();
        self.alloc.deallocate(glyph.alloc_id);
        true
    }
}
