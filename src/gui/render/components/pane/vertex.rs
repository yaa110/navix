use std::mem;

use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;
use wgpu::{VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

/// GPU instance data for a single pane or pane segment.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct PaneVertex {
    pub state: [f32; 4],
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub edges: [f32; 2],
    pub title_gap: [f32; 2],
    pub broadcast_icon: [f32; 2],
    pub _padding: [f32; 2],
}

impl PaneVertex {
    /// Returns the vertex buffer layout for instance data.
    pub fn layout<'a>() -> VertexBufferLayout<'a> {
        VertexBufferLayout {
            array_stride: mem::size_of::<Self>() as _,
            step_mode: VertexStepMode::Instance,
            attributes: &[
                VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: VertexFormat::Float32x4,
                },
                VertexAttribute {
                    offset: 16,
                    shader_location: 1,
                    format: VertexFormat::Float32x2,
                },
                VertexAttribute {
                    offset: 24,
                    shader_location: 2,
                    format: VertexFormat::Float32x2,
                },
                VertexAttribute {
                    offset: 32,
                    shader_location: 3,
                    format: VertexFormat::Float32x2,
                },
                VertexAttribute {
                    offset: 40,
                    shader_location: 4,
                    format: VertexFormat::Float32x2,
                },
                VertexAttribute {
                    offset: 48,
                    shader_location: 5,
                    format: VertexFormat::Float32x2,
                },
            ],
        }
    }
}
