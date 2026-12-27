use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBindingType,
    BufferUsages, ColorTargetState, ColorWrites, Device, FilterMode, FragmentState,
    MultisampleState, PipelineLayoutDescriptor, PrimitiveState, RenderPipeline,
    RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor, ShaderStages, TextureFormat,
    TextureSampleType, TextureViewDimension, VertexState, include_wgsl,
    util::{BufferInitDescriptor, DeviceExt},
};

use crate::gui::text::{Atlas, TextBindings, TextVertex};

/// WGPU pipeline for text rendering.
pub struct TextPipeline {
    pub render_pipeline: RenderPipeline,
    pub screen_bind_group: BindGroup,
    pub atlas_bind_group: BindGroup,
    pub bindings: TextBindings,
    pub buffers: Buffers,
}

/// GPU buffers for text uniforms.
pub struct Buffers {
    pub screen: Buffer,
}

impl TextPipeline {
    /// Creates a new text rendering pipeline.
    pub fn new(device: &Device, format: TextureFormat, atlas: &Atlas, scale_factor: f32) -> Self {
        let shader = device.create_shader_module(include_wgsl!("../shaders/text.wgsl"));
        let bindings = TextBindings::new(device, scale_factor);
        let buffers = Buffers::new(device, &bindings);

        let screen_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("text.screen.layout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let screen_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("text.screen.bind_group"),
            layout: &screen_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: buffers.screen.as_entire_binding(),
            }],
        });

        let atlas_view = atlas.texture.create_view(&Default::default());
        let atlas_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("text.atlas.sampler"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let atlas_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("text.atlas.layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let atlas_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("text.atlas.bind_group"),
            layout: &atlas_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&atlas_view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("text.render.pipeline"),
            layout: Some(&device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&screen_layout), Some(&atlas_layout)],
                immediate_size: 0,
            })),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(TextVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::ALPHA_BLENDING),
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
            screen_bind_group,
            atlas_bind_group,
            buffers,
            bindings,
        }
    }
}

impl Buffers {
    /// Creates and initializes the text uniform buffers.
    pub fn new(device: &Device, bindings: &TextBindings) -> Self {
        Self {
            screen: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("text.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.screen]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        }
    }
}
