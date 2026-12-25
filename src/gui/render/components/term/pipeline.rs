use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBindingType,
    BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites, Device, FilterMode,
    FragmentState, MultisampleState, PipelineLayoutDescriptor, PrimitiveState, RenderPipeline,
    RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor, ShaderStages, TextureFormat,
    TextureSampleType, TextureView, TextureViewDimension, VertexState,
    util::{BufferInitDescriptor, DeviceExt},
};

use crate::gui::{
    Context,
    render::components::term::{BgVertex, CompositeVertex, GlyphVertex, TermBindings},
    text::Atlas,
};

/// WGPU pipelines for terminal cell rendering.
pub struct TermPipeline {
    pub bg_pipeline: RenderPipeline,
    pub glyph_pipeline: RenderPipeline,
    pub composite_pipeline: RenderPipeline,
    pub image_pipeline: RenderPipeline,
    pub screen_bind_group: BindGroup,
    pub atlas_bind_group: BindGroup,
    pub composite_bind_group: BindGroup,
    pub bindings: TermBindings,
    pub buffers: Buffers,
}

/// GPU buffers for terminal uniforms and instance data.
pub struct Buffers {
    pub screen: Buffer,
    pub bg: Buffer,
    pub glyph: Buffer,
    pub composite: Buffer,
    pub cursor: Buffer,
    pub image: Buffer,
}

impl TermPipeline {
    pub fn new(
        ctx: &Context,
        device: &Device,
        accum_view: &TextureView,
        format: TextureFormat,
        atlas: &Atlas,
    ) -> Self {
        let bg_shader =
            device.create_shader_module(wgpu::include_wgsl!("../../../shaders/term/bg.wgsl"));
        let glyph_shader =
            device.create_shader_module(wgpu::include_wgsl!("../../../shaders/term/glyph.wgsl"));
        let composite_shader = device
            .create_shader_module(wgpu::include_wgsl!("../../../shaders/term/composite.wgsl"));

        let bindings = TermBindings::new(ctx);
        let buffers = Buffers::new(device, &bindings);

        let screen_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("term.screen.layout"),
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
            label: Some("term.screen.bind_group"),
            layout: &screen_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: buffers.screen.as_entire_binding(),
            }],
        });

        let atlas_view = atlas.texture.create_view(&Default::default());
        let atlas_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("term.atlas.sampler"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let atlas_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("term.atlas.layout"),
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
            label: Some("term.atlas.bind_group"),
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

        let bg_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("term.bg.layout"),
            bind_group_layouts: &[Some(&screen_layout)],
            immediate_size: 0,
        });
        let bg_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("term.bg.pipeline"),
            layout: Some(&bg_layout),
            vertex: VertexState {
                module: &bg_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(BgVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &bg_shader,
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

        let glyph_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("term.glyph.layout"),
            bind_group_layouts: &[Some(&screen_layout), Some(&atlas_layout)],
            immediate_size: 0,
        });
        let glyph_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("term.glyph.pipeline"),
            layout: Some(&glyph_layout),
            vertex: VertexState {
                module: &glyph_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(GlyphVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &glyph_shader,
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

        let accum_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("term.composite.accum.layout"),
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
        let composite_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("term.composite.layout"),
            bind_group_layouts: &[Some(&screen_layout), Some(&accum_layout)],
            immediate_size: 0,
        });
        let composite_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("term.composite.pipeline"),
            layout: Some(&composite_layout),
            vertex: VertexState {
                module: &composite_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(CompositeVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &composite_shader,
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

        let image_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("term.image.pipeline"),
            layout: Some(&composite_layout),
            vertex: VertexState {
                module: &composite_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(CompositeVertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &composite_shader,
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
            bg_pipeline,
            glyph_pipeline,
            composite_pipeline,
            image_pipeline,
            screen_bind_group,
            atlas_bind_group,
            bindings,
            buffers,
            composite_bind_group: Self::composite_bind_group(device, accum_view),
        }
    }

    /// Creates a linear-filtered bind group for a Kitty graphics RGBA texture.
    pub fn image_bind_group(device: &Device, image_view: &TextureView) -> BindGroup {
        let image_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("term.image.sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let image_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("term.image.tex.layout"),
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
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("term.image.bind_group"),
            layout: &image_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(image_view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&image_sampler),
                },
            ],
        })
    }

    pub fn composite_bind_group(device: &Device, accum_view: &TextureView) -> BindGroup {
        let accum_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("term.composite.sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Nearest,
            min_filter: FilterMode::Nearest,
            ..Default::default()
        });

        let accum_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("term.composite.accum.layout"),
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

        device.create_bind_group(&BindGroupDescriptor {
            label: Some("term.composite.bind_group"),
            layout: &accum_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(accum_view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&accum_sampler),
                },
            ],
        })
    }
}

impl Buffers {
    fn new(device: &Device, bindings: &TermBindings) -> Self {
        Self {
            screen: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("term.screen.buffer"),
                contents: bytemuck::cast_slice(&[bindings.screen]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            bg: device.create_buffer(&BufferDescriptor {
                label: Some("term.bg.buffer"),
                size: BgVertex::SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            glyph: device.create_buffer(&BufferDescriptor {
                label: Some("term.glyph.buffer"),
                size: GlyphVertex::SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            composite: device.create_buffer(&BufferDescriptor {
                label: Some("term.composite.buffer"),
                size: CompositeVertex::SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            cursor: device.create_buffer(&BufferDescriptor {
                label: Some("term.cursor.buffer"),
                size: BgVertex::SIZE,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            image: device.create_buffer(&BufferDescriptor {
                label: Some("term.image.buffer"),
                size: CompositeVertex::SIZE * 8,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }

    pub fn ensure_image_capacity(&mut self, device: &Device, count: usize) {
        let required = CompositeVertex::SIZE * count as u64;
        if required > self.image.size() {
            let size = required
                .max(self.image.size().saturating_mul(2))
                .max(CompositeVertex::SIZE * 8)
                .next_power_of_two();
            self.image = device.create_buffer(&BufferDescriptor {
                label: Some("term.image.buffer"),
                size,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
    }

    pub fn ensure_capacity(
        &mut self,
        device: &Device,
        bg_count: usize,
        glyph_count: usize,
        composite_count: usize,
        cursor_count: usize,
    ) {
        let grow = |current: u64, required: u64, min_bytes: u64| -> u64 {
            required
                .max(current.saturating_mul(2))
                .max(min_bytes)
                .next_power_of_two()
        };

        let bg_required = BgVertex::SIZE * bg_count as u64;
        if bg_required > self.bg.size() {
            self.bg = device.create_buffer(&BufferDescriptor {
                label: Some("term.bg.buffer"),
                size: grow(self.bg.size(), bg_required, BgVertex::SIZE * 256),
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        }

        let glyph_required = GlyphVertex::SIZE * glyph_count as u64;
        if glyph_required > self.glyph.size() {
            self.glyph = device.create_buffer(&BufferDescriptor {
                label: Some("term.glyph.buffer"),
                size: grow(self.glyph.size(), glyph_required, GlyphVertex::SIZE * 512),
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        let composite_required = CompositeVertex::SIZE * composite_count as u64;
        if composite_required > self.composite.size() {
            self.composite = device.create_buffer(&BufferDescriptor {
                label: Some("term.composite.buffer"),
                size: grow(
                    self.composite.size(),
                    composite_required,
                    CompositeVertex::SIZE * 8,
                ),
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        let cursor_required = BgVertex::SIZE * cursor_count as u64;
        if cursor_required > self.cursor.size() {
            self.cursor = device.create_buffer(&BufferDescriptor {
                label: Some("term.cursor.buffer"),
                size: grow(self.cursor.size(), cursor_required, BgVertex::SIZE * 8),
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
    }
}
