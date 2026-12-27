use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, BlendState, Buffer, BufferBindingType, BufferUsages,
    ColorTargetState, ColorWrites, Device, FragmentState, MultisampleState,
    PipelineLayoutDescriptor, RenderPipeline, RenderPipelineDescriptor, ShaderStages,
    TextureFormat, VertexState,
    util::{BufferInitDescriptor, DeviceExt},
    wgt::SurfaceConfiguration,
};

use crate::gui::{Context, render::components::chrome::ChromeBindings};

/// WGPU pipeline for chrome rendering.
pub struct ChromePipeline {
    pub render_pipeline: RenderPipeline,
    pub scrollbar_pipeline: RenderPipeline,
    pub edge_border_pipeline: RenderPipeline,
    pub bind_group: BindGroup,
    pub bindings: ChromeBindings,
    pub buffers: Buffers,
}

/// GPU buffers for chrome uniforms.
pub struct Buffers {
    pub buttons: Buffer,
    pub overflow: Buffer,
    pub new_tab: Buffer,
    pub tabs_scrollbar: Buffer,
    pub state: Buffer,
    pub toolbar: Buffer,
}

impl ChromePipeline {
    /// Creates a new chrome pipeline.
    pub fn new(
        ctx: &Context,
        device: &Device,
        config: &SurfaceConfiguration<Vec<TextureFormat>>,
    ) -> Self {
        let shader =
            device.create_shader_module(wgpu::include_wgsl!("../../../shaders/chrome.wgsl"));
        let bindings = ChromeBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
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
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 5,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
            label: None,
        });

        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            layout: &bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: buffers.state.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.buttons.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: buffers.toolbar.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: buffers.overflow.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: buffers.tabs_scrollbar.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: buffers.new_tab.as_entire_binding(),
                },
            ],
            label: None,
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            bind_group_layouts: &[Some(&bind_group_layout)],
            ..Default::default()
        });

        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format: config.format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let scrollbar_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("chrome.scrollbar.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_scrollbar"),
                targets: &[Some(ColorTargetState {
                    format: config.format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let edge_border_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("chrome.quick_border.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_quick_border"),
                targets: &[Some(ColorTargetState {
                    format: config.format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            render_pipeline,
            scrollbar_pipeline,
            edge_border_pipeline,
            bind_group,
            bindings,
            buffers,
        }
    }
}

impl Buffers {
    /// Creates and initializes the uniform buffers.
    pub fn new(device: &Device, bindings: &ChromeBindings) -> Self {
        Self {
            state: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("state.buffer"),
                contents: bytemuck::cast_slice(&[bindings.state]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            buttons: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("buttons.buffer"),
                contents: bytemuck::cast_slice(&[bindings.button]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            toolbar: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("toolbar.buffer"),
                contents: bytemuck::cast_slice(&[bindings.toolbar]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            overflow: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("overflow.buffer"),
                contents: bytemuck::cast_slice(&[bindings.overflow]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            new_tab: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("new_tab.buffer"),
                contents: bytemuck::cast_slice(&[bindings.new_tab]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            tabs_scrollbar: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("tabs.scrollbar.buffer"),
                contents: bytemuck::cast_slice(&[bindings.tabs_scrollbar.uniform]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        }
    }
}
