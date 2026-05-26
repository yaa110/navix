use wgpu::rwh::{DisplayHandle, HandleError, HasDisplayHandle};
use winit::event_loop::OwnedDisplayHandle;

/// Wrapper to provide a thread-safe display handle for WGPU.
#[derive(Debug)]
pub struct ThreadSafeDisplayHandle(OwnedDisplayHandle);

impl From<OwnedDisplayHandle> for ThreadSafeDisplayHandle {
    fn from(inner: OwnedDisplayHandle) -> Self {
        Self(inner)
    }
}

impl HasDisplayHandle for ThreadSafeDisplayHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

unsafe impl Send for ThreadSafeDisplayHandle {}
unsafe impl Sync for ThreadSafeDisplayHandle {}
