use crate::gui::render::components::floating_pane::FloatingPaneBindings;
use crate::gui::{Context, Screen};
use wgpu::MultisampleState;
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, BlendState, Buffer, BufferBindingType, BufferUsages,
    ColorTargetState, ColorWrites, Device, FragmentState, PipelineLayoutDescriptor, PrimitiveState,
    Queue, RenderPipeline, RenderPipelineDescriptor, ShaderStages, TextureFormat, VertexState,
    util::{BufferInitDescriptor, DeviceExt},
};

/// WGPU pipeline for floating pane rendering.
pub struct FloatingPanePipeline {
    pub render_pipeline: RenderPipeline,
    pub bind_group: BindGroup,
    pub bindings: FloatingPaneBindings,
    pub buffers: Buffers,
}

/// GPU buffers for floating pane uniforms.
pub struct Buffers {
    pub screen: Buffer,
    pub floating_pane: Buffer,
}

impl FloatingPanePipeline {
    /// Creates a new floating pane pipeline.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let shader =
            device.create_shader_module(wgpu::include_wgsl!("../../../shaders/floating_pane.wgsl"));
        let bindings = FloatingPaneBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("floating_pane.layout"),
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
            label: Some("floating_pane.bind_group"),
            layout: &layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: buffers.screen.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.floating_pane.as_entire_binding(),
                },
            ],
        });

        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("floating_pane.render.pipeline"),
            layout: Some(&device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("floating_pane.pipeline.layout"),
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

    /// Updates screen dimensions and re-syncs the buffer.
    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.bindings.update_screen(screen);
        queue.write_buffer(
            &self.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.bindings.screen]),
        );
    }
}

impl Buffers {
    /// Creates and initializes the floating pane uniform buffers.
    pub fn new(device: &Device, bindings: &FloatingPaneBindings) -> Self {
        Self {
            screen: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("floating_pane.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.screen]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            floating_pane: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("floating_pane.uniform.buffer"),
                contents: bytemuck::cast_slice(&[bindings.floating_pane.uniform]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        }
    }
}
