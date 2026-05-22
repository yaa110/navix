use crate::gui::{Context, pane::PaneBindings};
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, BlendState, Buffer, BufferBindingType, BufferUsages,
    ColorTargetState, ColorWrites, Device, FragmentState, PipelineLayoutDescriptor, PrimitiveState,
    RenderPipeline, RenderPipelineDescriptor, ShaderStages, TextureFormat, VertexState,
    util::{BufferInitDescriptor, DeviceExt},
};

pub struct PanePipeline {
    pub render_pipeline: RenderPipeline,
    pub bind_group: BindGroup,
    pub bindings: PaneBindings,
    pub buffers: Buffers,
}

pub struct Buffers {
    pub pane: Buffer,
}

impl PanePipeline {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/pane.wgsl"));
        let bindings = PaneBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("pane.layout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("pane.bind_group"),
            layout: &layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: buffers.pane.as_entire_binding(),
            }],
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
            multisample: wgpu::MultisampleState::default(),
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
    pub fn new(device: &Device, bindings: &PaneBindings) -> Self {
        Self {
            pane: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("menu.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.uniform]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        }
    }
}
