use std::mem;

use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, BlendState, Buffer, BufferBindingType, BufferDescriptor,
    BufferUsages, ColorTargetState, ColorWrites, Device, FragmentState, MultisampleState,
    PipelineLayoutDescriptor, PrimitiveState, RenderPipeline, RenderPipelineDescriptor,
    ShaderStages, TextureFormat, VertexState, include_wgsl,
    util::{BufferInitDescriptor, DeviceExt},
};

use crate::gui::{
    Context,
    render::components::pane::{PaneBindings, PaneVertex},
};

/// WGPU pipeline for pane rendering.
pub struct PanePipeline {
    pub render_pipeline: RenderPipeline,
    pub bind_group: BindGroup,
    pub bindings: PaneBindings,
    pub buffers: Buffers,
}

/// GPU buffers for pane uniforms and instance data.
pub struct Buffers {
    pub screen: Buffer,
    pub pane: Buffer,
    pub vertices: Buffer,
    pub vertices_capacity: u32,
}

impl Buffers {
    const MIN_BUFFER_SIZE: u64 = 64 * 1024;
    const MAX_BUFFER_SIZE: u64 = 16 * 1024 * 1024;

    /// Creates and initializes the pane buffers.
    pub fn new(device: &Device, bindings: &PaneBindings) -> Self {
        let initial_capacity = Self::MIN_BUFFER_SIZE;
        Self {
            screen: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("pane.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.screen]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            pane: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("pane.pane.buffer"),
                contents: bytemuck::cast_slice(&[bindings.pane]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            vertices: device.create_buffer(&BufferDescriptor {
                label: Some("pane.vertices.buffer"),
                size: initial_capacity,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            vertices_capacity: initial_capacity as u32,
        }
    }

    /// Dynamically resizes the instance buffer if the required capacity exceeds the current.
    pub fn ensure_capacity(&mut self, device: &Device, required: u32) {
        let vertex_size = mem::size_of::<PaneVertex>() as u64;
        let required_bytes = required as u64 * vertex_size;
        if required_bytes > self.vertices_capacity as u64 {
            let new_size = (required_bytes * 2)
                .next_power_of_two()
                .clamp(Self::MIN_BUFFER_SIZE, Self::MAX_BUFFER_SIZE);
            self.vertices = device.create_buffer(&BufferDescriptor {
                label: Some("pane.vertices.buffer"),
                size: new_size,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.vertices_capacity = new_size as u32;
        }
    }
}

impl PanePipeline {
    /// Creates a new pane pipeline.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(include_wgsl!("../../../shaders/pane.wgsl"));
        let bindings = PaneBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("pane.layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("pane.bind_group"),
            layout: &layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: buffers.screen.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.pane.as_entire_binding(),
                },
            ],
        });

        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("pane.render.pipeline"),
            layout: Some(&device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("pane.pipeline.layout"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            })),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(PaneVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            render_pipeline,
            bind_group,
            bindings,
            buffers,
        }
    }
}
