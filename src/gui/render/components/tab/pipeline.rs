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
    render::components::tab::{TabBindings, TabVertex},
};

/// WGPU pipeline for tab rendering, including specialized fade effects.
pub struct TabPipeline {
    pub render_pipeline: RenderPipeline,
    pub render_pipeline_fade: RenderPipeline,
    pub bind_group: BindGroup,
    pub bindings: TabBindings,
    pub buffers: Buffers,
}

/// GPU buffers for tab uniforms and instance data.
pub struct Buffers {
    pub screen: Buffer,
    pub tab: Buffer,
    pub vertices: Buffer,
    pub fade_vertices: Buffer,
}

impl TabPipeline {
    /// Creates a new tab pipeline.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(include_wgsl!("../../../shaders/tab.wgsl"));
        let bindings = TabBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("tab.layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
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
            label: Some("tab.bind_group"),
            layout: &layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: buffers.screen.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.tab.as_entire_binding(),
                },
            ],
        });

        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("tab.render.pipeline"),
            layout: Some(&device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("tab.pipeline.layout"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            })),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(TabVertex::layout())],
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

        let render_pipeline_fade = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("tab.fade.render.pipeline"),
            layout: Some(&device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("tab.fade.pipeline.layout"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            })),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_fade"),
                buffers: &[Some(TabVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_fade"),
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
            render_pipeline_fade,
            bind_group,
            bindings,
            buffers,
        }
    }
}

impl Buffers {
    /// Creates and initializes the tab buffers.
    pub fn new(device: &Device, bindings: &TabBindings) -> Self {
        Self {
            screen: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("tab.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.screen]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            tab: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("tab.tab.buffer"),
                contents: bytemuck::cast_slice(&[bindings.tab]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            vertices: device.create_buffer(&BufferDescriptor {
                label: Some("tab.vertices.buffer"),
                size: 64 * 1024,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            fade_vertices: device.create_buffer(&BufferDescriptor {
                label: Some("tab.fade.vertices.buffer"),
                size: 2 * mem::size_of::<TabVertex>() as u64,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }
}
