use cosmic_text::{CacheKey, FontSystem};
use etagere::{AtlasAllocator, Size};
use std::collections::HashMap;
use swash::{
    scale::{Render, ScaleContext, Source, StrikeWith},
    zeno::Format,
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
    pub size: u32,
}

#[derive(Clone)]
pub struct Glyph {
    pub uv: [f32; 4], // u_min, v_min, u_max, v_max
    pub offset: [i32; 2],
    pub size: [u32; 2],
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
                format: TextureFormat::R8Unorm,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            }),
            size,
            scale_ctx: ScaleContext::new(),
            cache: HashMap::new(),
        }
    }

    pub fn get(
        &mut self,
        queue: &Queue,
        font_system: &mut FontSystem,
        key: CacheKey,
    ) -> Option<Glyph> {
        self.cache
            .get(&key)
            .cloned()
            .or_else(|| self.insert(queue, font_system, key))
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
            .size(key.font_size_bits as f32)
            .hint(true)
            .build();

        let rasterized = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha) // R8
        .render(&mut scaler, key.glyph_id)?;

        let width = rasterized.placement.width;
        let height = rasterized.placement.height;
        if width == 0 || height == 0 {
            return None;
        }

        let alloc = self.alloc.allocate(Size::new(width as _, height as _))?;

        // Upload rasterized bitmap to texture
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
            &rasterized.data,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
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
                alloc.rectangle.min.x as f32 / self.size as f32,
                alloc.rectangle.min.y as f32 / self.size as f32,
                alloc.rectangle.max.x as f32 / self.size as f32,
                alloc.rectangle.max.y as f32 / self.size as f32,
            ],
            offset: [rasterized.placement.left, rasterized.placement.top],
            size: [width, height],
        };

        self.cache.insert(key, glyph.clone());
        Some(glyph)
    }
}
