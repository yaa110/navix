use wgpu::{
    BackendOptions, Backends, Device, ExperimentalFeatures, Features, Instance, InstanceDescriptor,
    Limits, MemoryBudgetThresholds, MemoryHints, PowerPreference, Queue, RequestAdapterOptions,
    Trace,
    rwh::{DisplayHandle, HandleError, HasDisplayHandle},
    wgt::DeviceDescriptor,
};
use winit::{event_loop::OwnedDisplayHandle, window::Window};

pub struct Renderer {
    pub device: Device,
    pub queue: Queue,
    pub screen: Screen,
}

pub struct Screen {
    pub scale_factor: f64,
    pub width: u32,
    pub height: u32,
}

impl Renderer {
    pub async fn new(
        display_handle: OwnedDisplayHandle,
        window: &Box<dyn Window>,
    ) -> anyhow::Result<Self> {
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
        let surface = instance.create_surface(window)?;
        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await?;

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

        Ok(Self {
            device,
            queue,
            screen: Screen {
                scale_factor: window.scale_factor(),
                width: window.surface_size().width.max(1),
                height: window.surface_size().height.max(1),
            },
        })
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
