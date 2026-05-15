use crate::{
    gui::{Context, Screen, chrome::ChromeRenderer, tab::TabRenderer, text::TextRenderer},
    manifest::Theme,
};
use wgpu::{
    BackendOptions, Backends, CompositeAlphaMode, Device, ExperimentalFeatures, Features, Instance,
    InstanceDescriptor, Limits, MemoryBudgetThresholds, MemoryHints, PowerPreference, PresentMode,
    Queue, RequestAdapterOptions, Surface, TextureFormat, Trace,
    rwh::{DisplayHandle, HandleError, HasDisplayHandle},
    wgt::{DeviceDescriptor, SurfaceConfiguration},
};
use winit::event_loop::OwnedDisplayHandle;

pub struct Engine {
    config: SurfaceConfiguration<Vec<TextureFormat>>,
    pub device: Device,
    pub queue: Queue,
    pub surface: Surface<'static>,
    pub renderer: Renderer,
}

pub struct Renderer {
    pub chrome: ChromeRenderer,
    pub text: TextRenderer,
    pub tab: TabRenderer,
}

impl Engine {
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
                config.present_mode = PresentMode::AutoNoVsync;
                config.desired_maximum_frame_latency = 1;
                config
            })
            .unwrap_or_else(|| wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: surface_format,
                width: ctx.screen.width,
                height: ctx.screen.height,
                present_mode: PresentMode::AutoNoVsync,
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

        Ok(Self {
            renderer: Renderer::new(ctx, &device, &queue, &config),
            surface,
            device,
            queue,
            config,
        })
    }

    pub fn scale_factor(&self) -> f32 {
        self.renderer.chrome.scale_factor()
    }

    pub fn update_theme(&mut self, is_dark: bool, theme: &Theme) {
        self.renderer.chrome.update_theme(&self.queue, theme);
        self.renderer
            .chrome
            .update_appearance(&self.queue, is_dark, theme);
        self.renderer
            .tab
            .update_appearance(&self.queue, is_dark, theme);
        self.render_menu();
        self.render_tabs();
    }

    // TODO it should be called when conf.window.buttons or conf.window.toolbar changes.
    pub fn update_visibility(
        &mut self,
        native_decorations: bool,
        custom_buttons: bool,
        show_toolbar: bool,
    ) {
        self.renderer.chrome.update_visibility(
            &self.queue,
            native_decorations,
            custom_buttons,
            show_toolbar,
        );
        self.render_tabs();
    }

    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.renderer
            .chrome
            .update_appearance(&self.queue, is_dark, theme);
        self.renderer
            .tab
            .update_appearance(&self.queue, is_dark, theme);
        self.render_menu();
        self.render_tabs();
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.renderer.chrome.update_screen(&self.queue, screen);
        self.renderer.text.configure(&self.queue, screen);
        self.renderer.tab.update_screen(&self.queue, screen);
        self.render_tabs();
    }

    pub fn update_mouse_position(&mut self, x: f32, y: f32) -> bool {
        self.renderer
            .chrome
            .update_mouse_position(&self.queue, x, y)
    }

    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.renderer
            .chrome
            .update_mouse_pressed(&self.queue, is_pressed);
    }

    pub fn update_menu(&mut self) {
        self.renderer.chrome.update_menu(&self.queue);
    }

    pub fn render_menu(&mut self) {
        self.renderer.chrome.update_menu(&self.queue);
        self.renderer.text.render_menu(
            &self.queue,
            &self.renderer.chrome.pipeline.bindings.menu,
            self.scale_factor(),
        );
    }

    pub fn configure(&mut self, screen: &Screen) {
        self.config.width = screen.width;
        self.config.height = screen.height;
        self.surface.configure(&self.device, &self.config);
        self.renderer.chrome.update_screen(&self.queue, screen);
        self.renderer.text.configure(&self.queue, screen);
        self.renderer.tab.update_screen(&self.queue, screen);
        self.render_tabs();
    }

    pub fn new_tab(&mut self, title: &str) {
        self.renderer.chrome.pipeline.bindings.tab_bar.create(title);
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.render_tabs();
    }

    pub fn tabs_bounds_scissor(&self) -> Option<(u32, u32, u32, u32)> {
        if self.renderer.chrome.pipeline.bindings.state.show_toolbar < 0.5 {
            return None;
        }

        let tabs = &self.renderer.chrome.pipeline.bindings.tab_bar;
        let scale_factor = self.scale_factor();

        let x = ((tabs.bounds.x * scale_factor).round() as i32).max(0) as u32;
        let y = ((tabs.bounds.y * scale_factor).round() as i32).max(0) as u32;
        let w = ((tabs.bounds.width * scale_factor).round() as i32).max(0) as u32;
        let h = ((tabs.bounds.height * scale_factor).round() as i32).max(0) as u32;

        if w == 0 || h == 0 {
            return None;
        }

        let w = w.min(self.config.width.saturating_sub(x));
        let h = h.min(self.config.height.saturating_sub(y));
        if w == 0 || h == 0 {
            return None;
        }

        Some((x, y, w, h))
    }

    fn render_tabs(&mut self) {
        let scale_factor = self.scale_factor();
        self.renderer.tab.render(
            &self.queue,
            &mut self.renderer.chrome.pipeline.bindings.tab_bar,
            scale_factor,
        );
        self.renderer.text.render_tabs(
            &self.queue,
            &self.renderer.chrome.pipeline.bindings.tab_bar,
            &self.renderer.tab.pipeline.bindings.tab,
            scale_factor,
        );
    }
}

impl Renderer {
    pub fn new(
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        config: &SurfaceConfiguration<Vec<TextureFormat>>,
    ) -> Self {
        let mut text = TextRenderer::new(device, config.format, ctx.screen.scale_factor);
        text.configure(queue, &ctx.screen);

        Self {
            chrome: ChromeRenderer::new(ctx, device, config),
            tab: TabRenderer::new(ctx, device, config.format),
            text,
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
