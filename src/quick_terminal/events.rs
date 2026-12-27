use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickEvent {
    ReloadConfig,
    Show,
    Hide,
    Toggle,
    Shutdown,
    ShutdownAndClean,
}

struct EventQueueInner {
    events: VecDeque<QuickEvent>,
    proxy: Option<EventLoopProxy>,
}

#[derive(Clone)]
pub struct QuickEventQueue {
    inner: Arc<Mutex<EventQueueInner>>,
    visible: Arc<AtomicBool>,
}

impl Default for QuickEventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickEventQueue {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(EventQueueInner {
                events: VecDeque::new(),
                proxy: None,
            })),
            visible: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Binds the helper event-loop proxy and wakes it for any already queued
    /// events.
    pub fn bind_proxy(&self, proxy: EventLoopProxy) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.proxy = Some(proxy.clone());
        }
        proxy.wake_up();
    }

    pub fn push(&self, event: QuickEvent) {
        let proxy = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.events.push_back(event);
            inner.proxy.clone()
        };
        if let Some(proxy) = proxy {
            proxy.wake_up();
        }
    }

    pub fn drain(&self) -> Vec<QuickEvent> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.events.drain(..).collect()
    }

    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::Release);
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }
}
