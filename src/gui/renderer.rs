use crate::{
    gui::{Chrome, Context, Screen, text::TextRenderer},
    manifest::Theme,
};
use wgpu::{
    Adapter, BackendOptions, Backends, BindGroup, BindGroupDescriptor, BindGroupEntry,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType, BlendState, Buffer,
    BufferBindingType, BufferUsages, ColorTargetState, ColorWrites, CompositeAlphaMode, Device,
    ExperimentalFeatures, Features, FragmentState, Instance, InstanceDescriptor, Limits,
    MemoryBudgetThresholds, MemoryHints, PipelineLayoutDescriptor, PowerPreference, Queue,
    RenderPipeline, RenderPipelineDescriptor, RequestAdapterOptions, ShaderStages, Surface,
    TextureFormat, Trace, VertexState,
    rwh::{DisplayHandle, HandleError, HasDisplayHandle},
    util::{BufferInitDescriptor, DeviceExt},
    wgt::{DeviceDescriptor, SurfaceConfiguration},
};
use winit::event_loop::OwnedDisplayHandle;

pub struct Renderer {
    pub adapter: Adapter,
    pub bind_group: BindGroup,
    pub buffers: Buffers,
    pub chrome: Chrome,
    pub config: SurfaceConfiguration<Vec<TextureFormat>>,
    pub device: Device,
    pub queue: Queue,
    pub render_pipeline: RenderPipeline,
    pub surface: Surface<'static>,
    pub text: TextRenderer,
}

pub struct Buffers {
    pub buttons: Buffer,
    pub menu: Buffer,
    pub overflow: Buffer,
    pub state: Buffer,
    pub toolbar: Buffer,
}

impl Renderer {
    pub async fn new(ctx: &Context, display_handle: OwnedDisplayHandle) -> anyhow::Result<Self> {
        let backends = if cfg!(target_os = "macos") {
            Backends::METAL
        } else {
            Backends::VULKAN | Backends::GL
        };

        let instance = Instance::new(InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::default(),
            backend_options: BackendOptions::default(),
            memory_budget_thresholds: MemoryBudgetThresholds::default(),
            display: Some(Box::new(ThreadSafeDisplayHandle(display_handle))),
        });

        let surface = instance.create_surface(ctx.window.clone())?;

        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            })
            .await?;

        let caps = surface.get_capabilities(&adapter);

        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|&m| matches!(m, CompositeAlphaMode::PreMultiplied))
            .or_else(|| {
                caps.alpha_modes
                    .iter()
                    .copied()
                    .find(|&m| matches!(m, CompositeAlphaMode::PostMultiplied))
            })
            .unwrap_or(caps.alpha_modes[0]);

        let config = surface
            .get_default_config(&adapter, ctx.screen.width, ctx.screen.height)
            .map(|mut config| {
                config.alpha_mode = alpha_mode;
                config.format = surface_format;
                config
            })
            .unwrap_or_else(|| wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: surface_format,
                width: ctx.screen.width,
                height: ctx.screen.height,
                present_mode: caps.present_modes[0],
                alpha_mode,
                view_formats: vec![],
                desired_maximum_frame_latency: 1,
            });

        let (device, queue) = adapter
            .request_device(&DeviceDescriptor {
                label: Some("terminal_device"),
                required_features: Features::empty(),
                required_limits: Limits::defaults(),
                experimental_features: ExperimentalFeatures::disabled(),
                memory_hints: MemoryHints::Performance,
                trace: Trace::Off,
            })
            .await?;

        surface.configure(&device, &config);

        let chrome = Chrome::new(ctx);
        let buffers = Buffers::new(&device, &chrome);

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
                    resource: buffers.menu.as_entire_binding(),
                },
            ],
            label: None,
        });

        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/chrome.wgsl"));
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
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let mut text = TextRenderer::new(&device, config.format)?;
        text.configure(&queue, &ctx.screen);

        Ok(Self {
            surface,
            adapter,
            device,
            queue,
            config,
            bind_group,
            render_pipeline,
            chrome,
            buffers,
            text,
        })
    }

    // TODO it should be called when conf.theme changes.
    pub fn update_theme(&mut self, theme: &Theme) {
        self.chrome.update_theme(theme);
        self.update_state();
    }

    // TODO it should be called when conf.window.buttons or conf.window.decorations changes.
    pub fn update_visibility(&mut self, buttons: bool, decorations: bool) {
        self.chrome.update_visibility(buttons, decorations);
        self.update_state();
    }

    pub fn update_appearance(&mut self, is_dark: bool) {
        self.chrome.update_appearance(is_dark);
        self.update_buttons();
        self.update_toolbar();
        self.update_overflow();
        self.render_menu();
    }

    pub fn update_scale_factor(&mut self, screen: &Screen) {
        self.chrome.update_screen(screen);
        self.text.configure(&self.queue, screen);
        self.update_state();
    }

    pub fn update_mouse_position(&mut self, x: f32, y: f32) {
        self.chrome.update_mouse_position(x, y);
        self.update_state();
    }

    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.chrome.update_mouse_pressed(is_pressed);
        self.update_state();
    }

    fn update_state(&mut self) {
        self.queue.write_buffer(
            &self.buffers.state,
            0,
            bytemuck::cast_slice(&[self.chrome.state]),
        );
    }

    fn update_buttons(&mut self) {
        self.queue.write_buffer(
            &self.buffers.buttons,
            0,
            bytemuck::cast_slice(&[self.chrome.button]),
        );
    }

    fn update_toolbar(&mut self) {
        self.queue.write_buffer(
            &self.buffers.toolbar,
            0,
            bytemuck::cast_slice(&[self.chrome.toolbar]),
        );
    }

    fn update_overflow(&mut self) {
        self.queue.write_buffer(
            &self.buffers.overflow,
            0,
            bytemuck::cast_slice(&[self.chrome.overflow]),
        );
    }

    pub fn update_menu(&mut self) {
        self.queue.write_buffer(
            &self.buffers.menu,
            0,
            bytemuck::cast_slice(&[self.chrome.menu.uniform]),
        );
    }

    pub fn render_menu(&mut self) {
        self.update_menu();
        self.text.render_menu(
            &self.queue,
            &self.chrome.menu,
            self.chrome.state.scale_factor,
        );
    }

    pub fn configure(&mut self, screen: &Screen) {
        self.config.width = screen.width;
        self.config.height = screen.height;
        self.surface.configure(&self.device, &self.config);
        self.text.configure(&self.queue, screen);
    }
}

impl Buffers {
    pub fn new(device: &Device, chrome: &Chrome) -> Self {
        Self {
            state: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("state.buffer"),
                contents: bytemuck::cast_slice(&[chrome.state]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            buttons: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("buttons.buffer"),
                contents: bytemuck::cast_slice(&[chrome.button]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            toolbar: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("toolbar.buffer"),
                contents: bytemuck::cast_slice(&[chrome.toolbar]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            overflow: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("overflow.buffer"),
                contents: bytemuck::cast_slice(&[chrome.overflow]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
            menu: device.create_buffer_init(&BufferInitDescriptor {
                label: Some("menu.buffer"),
                contents: bytemuck::cast_slice(&[chrome.menu.uniform]),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }),
        }
    }
}

#[derive(Debug)]
struct ThreadSafeDisplayHandle(OwnedDisplayHandle);

impl HasDisplayHandle for ThreadSafeDisplayHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

unsafe impl Send for ThreadSafeDisplayHandle {}
unsafe impl Sync for ThreadSafeDisplayHandle {}
