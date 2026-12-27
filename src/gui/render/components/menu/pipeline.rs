use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, BlendState, Buffer, BufferBindingType, BufferUsages,
    ColorTargetState, ColorWrites, Device, FragmentState, MultisampleState,
    PipelineLayoutDescriptor, PrimitiveState, RenderPipeline, RenderPipelineDescriptor,
    ShaderStages, TextureFormat, VertexState, include_wgsl,
    util::{BufferInitDescriptor, DeviceExt},
};

use crate::gui::{Context, render::components::menu::MenuBindings};

/// WGPU pipeline for menu rendering.
pub struct MenuPipeline {
    pub render_pipeline: RenderPipeline,
    pub bind_group: BindGroup,
    pub bindings: MenuBindings,
    pub buffers: Buffers,
}

/// GPU buffers for menu uniforms.
pub struct Buffers {
    pub screen: Buffer,
    pub menu: Buffer,
}

impl MenuPipeline {
    /// Creates a new menu pipeline.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(include_wgsl!("../../../shaders/menu.wgsl"));
        let bindings = MenuBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("menu.layout"),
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
            label: Some("menu.bind_group"),
            layout: &layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: buffers.screen.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.menu.as_entire_binding(),
                },
            ],
        });

        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("menu.render.pipeline"),
            layout: Some(&device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("menu.pipeline.layout"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            })),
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

impl Buffers {
    /// Creates and initializes the menu uniform buffers.
    pub fn new(device: &Device, bindings: &MenuBindings) -> Self {
        Self {
            screen: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("menu.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.screen]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            menu: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("menu.menu.buffer"),
                contents: bytemuck::cast_slice(&[bindings.menu.uniform]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        }
    }
}
