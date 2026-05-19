use bytemuck::{Pod, Zeroable};
use cosmic_text::{Buffer, FontSystem};
use navix_macros::Std140;
use std::mem;
use wgpu::{Queue, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

use crate::gui::text::Atlas;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct TextVertex {
    pub position: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

impl TextVertex {
    pub fn new(
        buffer: &Buffer,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        offset: (f32, f32),
        color: [f32; 4],
    ) -> Vec<Self> {
        let mut glyph_count = 0;
        for run in buffer.layout_runs() {
            glyph_count += run.glyphs.len();
        }

        let mut vertices = Vec::with_capacity(glyph_count * 6);

        for run in buffer.layout_runs() {
            for layout_glyph in run.glyphs.iter() {
                let physical_glyph = layout_glyph.physical(offset, 1.0);
                let Some(glyph) = atlas.get(queue, font_system, physical_glyph.cache_key) else {
                    continue;
                };

                let x = physical_glyph.x as f32 + glyph.offset[0] as f32;
                let y = physical_glyph.y as f32 - glyph.offset[1] as f32;
                let w = glyph.size[0] as f32;
                let h = glyph.size[1] as f32;

                let color = if glyph.is_color {
                    [1.0, 1.0, 1.0, color[3]]
                } else {
                    color
                };

                let [u_min, v_min, u_max, v_max] = glyph.uv;
                // Add two triangles
                vertices.extend_from_slice(&[
                    // Top-Left
                    Self {
                        position: [x, y],
                        uv: [u_min, v_min],
                        color,
                    },
                    // Bottom-Left
                    Self {
                        position: [x, y + h],
                        uv: [u_min, v_max],
                        color,
                    },
                    // Bottom-Right
                    Self {
                        position: [x + w, y + h],
                        uv: [u_max, v_max],
                        color,
                    },
                    // Top-Left
                    Self {
                        position: [x, y],
                        uv: [u_min, v_min],
                        color,
                    },
                    // Bottom-Right
                    Self {
                        position: [x + w, y + h],
                        uv: [u_max, v_max],
                        color,
                    },
                    // Top-Right
                    Self {
                        position: [x + w, y],
                        uv: [u_max, v_min],
                        color,
                    },
                ]);
            }
        }

        vertices
    }

    pub fn layout<'a>() -> VertexBufferLayout<'a> {
        VertexBufferLayout {
            array_stride: mem::size_of::<Self>() as _,
            step_mode: VertexStepMode::Vertex,
            attributes: &[
                VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: VertexFormat::Float32x2,
                }, // position
                VertexAttribute {
                    offset: 8,
                    shader_location: 1,
                    format: VertexFormat::Float32x2,
                }, // uv
                VertexAttribute {
                    offset: 16,
                    shader_location: 2,
                    format: VertexFormat::Float32x4,
                }, // color
            ],
        }
    }
}
