use std::sync::Arc;

use wgpu::{
    BackendOptions, Backends, CompositeAlphaMode, Device, ExperimentalFeatures, Features, Instance,
    InstanceDescriptor, MemoryBudgetThresholds, MemoryHints, PowerPreference, PresentMode, Queue,
    RequestAdapterOptions, Surface, TextureFormat, Trace,
    wgt::{DeviceDescriptor, SurfaceConfiguration},
};
use winit::event_loop::OwnedDisplayHandle;

use crate::{
    color::SRGB_SUPPORTED,
    gui::{
        Context,
        render::{EventListener, Renderer, ThreadSafeDisplayHandle, operators::PaneBorderDrag},
    },
    term::pty::PtyHandle,
};

/// Minimal search UI state (query + matches + viewport jump/highlight).
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub active: bool,
    pub query: String,
    pub matches: Vec<(usize, usize, usize)>, // (logical_row, start_col, end_col)
    pub current: usize,
}

/// Keyboard shortcuts browser state.
#[derive(Debug, Clone, Default)]
pub struct ShortcutsState {
    /// (category, label, shortcut)
    pub entries: Vec<(String, String, String)>,
    pub query: String,
}

/// Main rendering engine utilizing WGPU.
pub struct Engine {
    pub config: SurfaceConfiguration<Vec<TextureFormat>>,
    pub device: Device,
    pub queue: Queue,
    pub surface: Surface<'static>,
    pub renderer: Renderer,
    pub pane_border_drag: Option<PaneBorderDrag>,
    /// PTY for the floating pane. Created on first open, persisted across all
    /// tab switches and open/close cycles until the application exits.
    pub floating_pane_pty: Option<PtyHandle>,
    /// When set, the next presented frame is captured to this path (best-effort).
    pub pending_screenshot: Option<std::path::PathBuf>,
    /// Latest mouse position (logical) while a selection drag is in progress.
    /// Used to continue auto-scrolling when the pointer is held at the
    /// top/bottom edge without moving.
    pub selection_drag_pos: Option<(f32, f32)>,
    /// Timestamp of the last selection drag auto-scroll step, used to enforce
    /// a smooth, frame-rate-independent scroll speed regardless of mouse or
    /// display refresh rate.
    pub selection_autoscroll_last: std::cell::Cell<Option<std::time::Instant>>,
    /// Earliest scheduled wakeup deadline for timers (cursor blink, selection
    /// auto-scroll, throttled resize) driven via `ControlFlow::WaitUntil` with
    /// zero per-frame OS thread spawns.
    pub next_redraw_at: Option<std::time::Instant>,
    /// Cached window cursor icon so `window.set_cursor` is only invoked on
    /// actual icon transitions rather than every 120-1000Hz pointer move.
    pub last_cursor_icon: winit::cursor::CursorIcon,
    /// Active terminal scrollbar drag: `(tab_id, node_id)`.
    pub term_scrollbar_drag: Option<(u64, u64)>,
    pub shortcuts: ShortcutsState,
    pub search: SearchState,
    /// Last observed config file mtime while the settings tab is open.
    /// `None` means "not yet sampled".
    pub settings_config_mtime: Option<std::time::SystemTime>,
}

impl Engine {
    /// Asynchronously initializes the WGPU engine and creates the rendering surface.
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
            display: Some(Box::new(ThreadSafeDisplayHandle::from(display_handle))),
        });

        let surface = instance.create_surface(Arc::clone(&ctx.window))?;

        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            })
            .await?;

        let caps = surface.get_capabilities(&adapter);

        let surface_format = if cfg!(target_os = "macos") {
            caps.formats
                .iter()
                .copied()
                .find(|f| f.is_srgb())
                .unwrap_or(caps.formats[0])
        } else {
            caps.formats
                .iter()
                .copied()
                .find(|f| !f.is_srgb())
                .unwrap_or(caps.formats[0])
        };

        // Configure color conversion based on whether the surface actually uses sRGB.
        SRGB_SUPPORTED.store(
            surface_format.is_srgb(),
            std::sync::atomic::Ordering::Release,
        );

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

        let present_mode = if caps.present_modes.contains(&PresentMode::Mailbox) {
            PresentMode::Mailbox
        } else {
            PresentMode::AutoVsync
        };

        let config = surface
            .get_default_config(&adapter, ctx.screen.width, ctx.screen.height)
            .map(|mut config| {
                config.alpha_mode = alpha_mode;
                config.format = surface_format;
                config.present_mode = present_mode;
                // Keep at most 1 frame in flight on Metal/Vulkan for minimum
                // input-to-photon latency (matching Ghostty & Alacritty).
                config.desired_maximum_frame_latency = 1;
                if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
                    config.usage |= wgpu::TextureUsages::COPY_SRC;
                }
                config
            })
            .unwrap_or_else(|| {
                let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
                if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
                    usage |= wgpu::TextureUsages::COPY_SRC;
                }
                wgpu::SurfaceConfiguration {
                    usage,
                    format: surface_format,
                    width: ctx.screen.width,
                    height: ctx.screen.height,
                    present_mode,
                    alpha_mode,
                    view_formats: vec![],
                    desired_maximum_frame_latency: 2,
                }
            });

        let (device, queue) = adapter
            .request_device(&DeviceDescriptor {
                label: Some("terminal_device"),
                required_features: Features::empty(),
                required_limits: adapter.limits(),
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
            pane_border_drag: None,
            floating_pane_pty: None,
            pending_screenshot: None,
            selection_drag_pos: None,
            selection_autoscroll_last: std::cell::Cell::new(None),
            next_redraw_at: None,
            last_cursor_icon: winit::cursor::CursorIcon::Default,
            term_scrollbar_drag: None,
            shortcuts: ShortcutsState::default(),
            search: SearchState::default(),
            settings_config_mtime: None,
        })
    }

    /// Updates the window cursor icon only when it changes, avoiding redundant
    /// AppKit/OS cursor IPC calls on every pointer-move event.
    #[inline]
    pub fn set_cursor_icon(&mut self, ctx: &Context, icon: winit::cursor::CursorIcon) {
        if self.last_cursor_icon != icon {
            self.last_cursor_icon = icon;
            ctx.window.set_cursor(winit::cursor::Cursor::Icon(icon));
        }
    }

    /// Schedules a future redraw deadline driven by `ControlFlow::WaitUntil`
    /// in `App::about_to_wait` (zero thread spawns).
    #[inline]
    pub fn schedule_redraw_at(&mut self, deadline: std::time::Instant) {
        self.next_redraw_at = Some(match self.next_redraw_at {
            Some(existing) => existing.min(deadline),
            None => deadline,
        });
    }

    /// Notifies the renderer of a configuration update.
    pub fn update_config(&mut self, ctx: &Context) {
        self.renderer.on_config(ctx, &self.device, &self.queue);
    }

    /// Notifies the renderer of an appearance (theme) change.
    pub fn update_appearance(&mut self, ctx: &Context) {
        self.renderer.on_appearance(ctx, &self.device, &self.queue);
    }

    /// Notifies the renderer of a screen dimension or scale change.
    pub fn update_screen(&mut self, ctx: &Context) {
        self.renderer.on_screen(ctx, &self.device, &self.queue);
    }

    /// Updates the cached mouse position in the renderer.
    pub fn update_mouse_position(&mut self, ctx: &Context, x: f32, y: f32) -> bool {
        self.renderer
            .on_cursor_move(ctx, &self.device, &self.queue, x, y)
    }

    /// Updates the cached mouse button state in the renderer.
    pub fn update_mouse_pressed(&mut self, ctx: &Context, is_pressed: bool) {
        self.renderer
            .on_mouse_press(ctx, &self.device, &self.queue, is_pressed);
    }

    /// Reconfigures the rendering surface.
    pub fn configure(&mut self, ctx: &Context) {
        self.config.width = ctx.screen.width;
        self.config.height = ctx.screen.height;
        self.surface.configure(&self.device, &self.config);
        self.renderer.on_screen(ctx, &self.device, &self.queue);
    }

    /// Dispatches an escape command to the renderer components.
    pub fn escape(&mut self, ctx: &Context) -> bool {
        let mut dirty = false;
        if self.search.active {
            self.search.active = false;
            self.search.query.clear();
            self.search.matches.clear();
            self.search.current = 0;
            dirty = true;
        }
        dirty | self.renderer.on_escape(ctx, &self.device, &self.queue)
    }

    /// Processes any PTY resizes that were deferred during a resize burst.
    /// Returns true when a resize is still pending.
    pub fn process_pending_resizes(&mut self) -> bool {
        self.renderer.process_pending_resizes()
    }
}
