use std::sync::Arc;

use wgpu::{
    BackendOptions, Backends, CompositeAlphaMode, Device, ExperimentalFeatures, Features, Instance,
    InstanceDescriptor, MemoryBudgetThresholds, MemoryHints, PowerPreference, PresentMode, Queue,
    RequestAdapterOptions, Surface, TextureFormat, Trace,
    wgt::{DeviceDescriptor, SurfaceConfiguration},
};
use winit::event_loop::OwnedDisplayHandle;

use crate::{
    color::{Color, SRGB_SUPPORTED},
    gui::{
        Context,
        render::{EventListener, Renderer, ThreadSafeDisplayHandle, operators::PaneBorderDrag},
        widgets::{
            MENU_FONT_SIZE, MENU_HEADER_HEIGHT, MENU_PADDING, MENU_TEXT_PADDING_X, MENU_WIDTH,
            MenuCacheKey, MenuItem, TOAST_ACTION_LABEL, TOAST_RESTART_LABEL,
        },
    },
    term::pty::PtyHandle,
};

/// Last terminal multi-click record: `(pty_id, row, col, click_count, timestamp)`.
pub type PaneMultiClick = (u64, usize, usize, u8, std::time::Instant);

/// Keyboard shortcuts / command palette modal state.
#[derive(Debug, Clone, Default)]
pub struct ShortcutsState {
    /// Entries shown in the keyboard shortcuts browser.
    pub entries: Vec<crate::gui::handlers::ShortcutEntry>,
    /// Filtered targets matching the current query (in display order).
    pub filtered_targets: Vec<crate::gui::handlers::ShortcutTarget>,
    /// Currently highlighted index inside `filtered_targets`.
    pub selected: usize,
    pub input: crate::gui::widgets::TextInput,
}

/// Main rendering engine utilizing WGPU.
pub struct Engine {
    pub mode: crate::gui::AppMode,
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
    /// Last observed mouse position in logical coordinates, used to apply
    /// OSC 22 pointer-shape changes immediately on redraw without waiting for
    /// a pointer-move event.
    pub last_mouse_logical: Option<(f32, f32)>,
    pub shortcuts: ShortcutsState,
    /// Blink phase anchor for the search dialog input caret.
    pub search_cursor_epoch: std::time::Instant,
    /// Active in-place tab title rename session (started by double-clicking a tab).
    pub tab_rename: Option<TabRenameState>,
    /// Active auto-hiding bottom-bar notification (`None` when no toast shown).
    pub toast: Option<ToastState>,
    /// Pending close operation awaiting the busy-close confirmation dialog.
    pub close_confirm: Option<crate::gui::handlers::CloseConfirmState>,
    /// Double-click detector for tabs: `(last_tab_id, detector)`.
    pub tab_double_click: (
        Option<crate::gui::widgets::TabId>,
        crate::click::DoubleClick,
    ),
    /// Multi-click detector for terminal text selection.
    pub pane_multi_click: std::cell::Cell<Option<PaneMultiClick>>,
    /// Last observed config file mtime while the settings tab is open.
    /// `None` means "not yet sampled"; `Some(None)` means sampled when the
    /// file did not yet exist on disk.
    pub settings_config_mtime: Option<Option<std::time::SystemTime>>,
    /// Active tab backscroll persistence policy, synced from config reloads.
    pub tab_restore_history: crate::manifest::TabRestoreHistory,
    /// Last observed OSC 0/2 `title_gen` of the floating pane PTY.
    pub last_floating_title_gen: u64,
    /// Last title pushed to `ctx.window.set_title` to avoid redundant OS calls.
    pub last_window_title: String,
    /// Coalesces floating-pane PTY resize requests during drags.
    pub floating_resize_throttle: crate::gui::render::operators::FloatingResizeThrottle,
}

/// Active in-place tab rename state.
#[derive(Debug, Clone)]
pub struct TabRenameState {
    pub tab_id: crate::gui::widgets::TabId,
    pub buffer: String,
    pub original_title: String,
    /// Whole buffer is selected (set on begin via double-click): typing
    /// replaces it, Backspace clears it, any navigation key deselects.
    pub selected: bool,
    /// Reference point for the thin-block cursor blink phase.
    pub blink_epoch: std::time::Instant,
}

/// Display text for the rename editor: the buffer plus a thin `│` cursor
/// that blinks. While everything is selected no cursor is shown — typing
/// replaces the whole buffer.
pub(crate) fn rename_display(buffer: &str, _selected: bool, blink_on: bool) -> String {
    if blink_on {
        format!("{buffer}│")
    } else {
        buffer.to_owned()
    }
}

/// Whether the rename cursor is visible at `now` (600ms half-period, same as
/// the terminal cursor).
pub(crate) fn rename_blink_on(epoch: std::time::Instant, now: std::time::Instant) -> bool {
    now.duration_since(epoch).as_millis() % 1200 < 600
}

/// Types text into an in-progress rename, replacing a pending selection.
pub(crate) fn rename_type(state: &mut TabRenameState, text: &str) {
    if state.selected {
        state.buffer.clear();
        state.selected = false;
    }
    state.buffer.push_str(text);
}

/// Deletes from an in-progress rename; a pending selection is cleared whole.
pub(crate) fn rename_backspace(state: &mut TabRenameState, word: bool) {
    if state.selected {
        state.buffer.clear();
        state.selected = false;
        return;
    }
    if word {
        state.buffer.clear();
    } else {
        state.buffer.pop();
    }
}

/// Drops the pending select-all of an in-progress rename without touching the
/// buffer: a click inside the editor behaves like a click in a text field —
/// the caret stays, the selection goes.
pub(crate) fn rename_click(state: &mut TabRenameState) {
    state.selected = false;
}

/// Optional trailing action button on a toast notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastAction {
    /// Opens a saved file (e.g. screenshot) using the OS default handler.
    OpenPath(std::path::PathBuf),
    /// Saves the current session, spawns a fresh Navix instance, and exits.
    Restart,
}

impl ToastAction {
    /// Text rendered inside the toast's trailing accent button.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::OpenPath(_) => TOAST_ACTION_LABEL,
            Self::Restart => TOAST_RESTART_LABEL,
        }
    }

    /// Auto-dismiss duration for this toast action.
    pub const fn duration(&self) -> std::time::Duration {
        match self {
            Self::OpenPath(_) => TOAST_DURATION,
            Self::Restart => TOAST_RESTART_DURATION,
        }
    }
}

/// Auto-hiding bottom-bar notification (screenshot confirmations, restart prompts, ...).
///
/// Rendered through the menu overlay; `action` optionally attaches a trailing
/// accent pill button (e.g. "Open" for screenshots, "Restart" for settings
/// requiring an application restart).
pub struct ToastState {
    pub action: Option<ToastAction>,
    pub expires_at: std::time::Instant,
}

/// Bottom-right toast frame origin: right and bottom edges flush with the
/// viewport, only the top-left corner rounded (see `corner_radii_for`).
/// Clamped so the bar stays on-screen in tiny viewports.
pub(crate) fn toast_frame(screen_w: f32, screen_h: f32, width: f32, height: f32) -> (f32, f32) {
    ((screen_w - width).max(0.0), (screen_h - height).max(0.0))
}

/// Geometry of the toast's trailing action button in absolute logical
/// pixels: right-aligned with a 16px outer margin, vertically filling the
/// single text row.
pub(crate) fn toast_button_rect(menu_x: f32, menu_y: f32, menu_w: f32, label_w: f32) -> [f32; 4] {
    let w = label_w + TOAST_BUTTON_PAD_X * 2.0;
    [
        menu_x + menu_w - TOAST_BUTTON_OUTER_PAD - w,
        menu_y + MENU_PADDING,
        w,
        MENU_HEADER_HEIGHT,
    ]
}

/// Horizontal padding inside the toast action button.
const TOAST_BUTTON_PAD_X: f32 = 12.0;
/// Outer margin between the toast button and the bar edge.
const TOAST_BUTTON_OUTER_PAD: f32 = 16.0;
/// Gap between the message text and the action button.
const TOAST_BUTTON_GAP: f32 = 16.0;

/// How long a standard toast stays visible without interaction.
///
/// Five seconds: the common actionable-toast middle ground (Material
/// snackbars run 4s without action, up to 10s with one) — long enough to
/// read a filename and click, short enough not to linger.
pub const TOAST_DURATION: std::time::Duration = std::time::Duration::from_secs(5);
/// Longer visibility window for restart prompts so users have time to click Restart.
pub const TOAST_RESTART_DURATION: std::time::Duration = std::time::Duration::from_secs(10);

impl ToastState {
    pub fn new(action: Option<ToastAction>, now: std::time::Instant) -> Self {
        let duration = action
            .as_ref()
            .map_or(TOAST_DURATION, ToastAction::duration);
        Self {
            action,
            expires_at: now + duration,
        }
    }

    pub fn is_expired(&self, now: std::time::Instant) -> bool {
        now >= self.expires_at
    }
}

/// Prompt shown when a config change (such as `window.decorations`) requires a restart.
pub fn toast_restart_message() -> String {
    "Window decorations changed — restart to apply".to_owned()
}

/// Success text naming the saved file (basename only — full Desktop paths
/// would blow out the bar). The trailing Open button carries the affordance.
pub fn toast_success_message(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    format!("Screenshot saved to {name}")
}

/// Failure text; details stay in the tracing logs. Click only dismisses.
pub fn toast_error_message() -> String {
    "Failed to save screenshot — click to dismiss".to_owned()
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
                apply_limit_buckets: false,
            })
            .await?;

        let caps = surface.get_capabilities(&adapter);

        let surface_format = if cfg!(target_os = "macos") {
            caps.formats
                .iter()
                .copied()
                .find(|f| f.has_srgb_suffix())
                .unwrap_or(caps.formats[0])
        } else {
            caps.formats
                .iter()
                .copied()
                .find(|f| !f.has_srgb_suffix())
                .unwrap_or(caps.formats[0])
        };

        // Configure color conversion based on whether the surface actually uses sRGB.
        SRGB_SUPPORTED.store(
            surface_format.has_srgb_suffix(),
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
                    desired_maximum_frame_latency: 1,
                    color_space: wgpu::SurfaceColorSpace::Auto,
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
                default_queue: wgpu::QueueDescriptor::default(),
            })
            .await?;

        surface.configure(&device, &config);

        Ok(Self {
            mode: ctx.mode,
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
            last_mouse_logical: None,
            shortcuts: ShortcutsState::default(),
            search_cursor_epoch: std::time::Instant::now(),
            tab_rename: None,
            toast: None,
            close_confirm: None,
            tab_double_click: (None, crate::click::DoubleClick::new()),
            pane_multi_click: std::cell::Cell::new(None),
            settings_config_mtime: None,
            tab_restore_history: ctx.config.tab.restore_history,
            last_floating_title_gen: u64::MAX,
            last_window_title: env!("CARGO_PKG_NAME").to_owned(),
            floating_resize_throttle: Default::default(),
        })
    }

    /// Starts in-place renaming on `tab_id` (no-op for the Settings tab).
    pub fn tab_rename_begin(&mut self, ctx: &Context, tab_id: crate::gui::widgets::TabId) -> bool {
        if self.tab_rename.as_ref().is_some_and(|r| r.tab_id == tab_id) {
            return false;
        }
        self.tab_rename_cancel(ctx);
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        let Some(tab) = tab_bar.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return false;
        };
        if tab.is_settings {
            return false;
        }
        let original = tab
            .history_loading
            .as_ref()
            .map(|(orig, _)| orig.clone())
            .unwrap_or_else(|| tab.title.clone());
        let buffer = original.clone();
        let selected = !buffer.is_empty();
        tab.title = rename_display(&buffer, selected, true);
        tab_bar.rename_selected = selected.then_some(tab_id);
        tab_bar.dirty = true;
        self.tab_rename = Some(TabRenameState {
            tab_id,
            buffer,
            original_title: original,
            selected,
            blink_epoch: std::time::Instant::now(),
        });
        self.renderer.render_tabs(ctx, &self.queue);
        true
    }

    /// Drops the pending select-all of an in-progress rename (a click while
    /// editing), keeping the editor open with a caret. Returns true when a
    /// selection was actually cleared.
    pub fn tab_rename_clear_selection(&mut self, ctx: &Context) -> bool {
        let Some(rename) = self.tab_rename.as_mut() else {
            return false;
        };
        if !rename.selected {
            return false;
        }
        rename_click(rename);
        self.tab_rename_sync_display(ctx);
        true
    }

    /// Updates the displayed in-place rename buffer in the tab bar.
    pub fn tab_rename_sync_display(&mut self, ctx: &Context) {
        if let Some(ref rename) = self.tab_rename {
            let display = rename_display(
                &rename.buffer,
                rename.selected,
                rename_blink_on(rename.blink_epoch, std::time::Instant::now()),
            );
            let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
            tab_bar.rename_selected =
                (rename.selected && !rename.buffer.is_empty()).then_some(rename.tab_id);
            if let Some(tab) = tab_bar.tabs.iter_mut().find(|t| t.id == rename.tab_id) {
                tab.title = display;
                tab_bar.dirty = true;
            }
            self.renderer.render_tabs(ctx, &self.queue);
        }
    }

    /// Advances the rename cursor blink; re-renders tabs when the visible
    /// phase flips. Call once per frame while a rename is active.
    pub fn tab_rename_tick(&mut self, ctx: &Context) {
        let now = std::time::Instant::now();
        let changed = if let Some(ref rename) = self.tab_rename {
            let display = rename_display(
                &rename.buffer,
                rename.selected,
                rename_blink_on(rename.blink_epoch, now),
            );
            let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
            tab_bar.rename_selected =
                (rename.selected && !rename.buffer.is_empty()).then_some(rename.tab_id);
            if let Some(tab) = tab_bar.tabs.iter_mut().find(|t| t.id == rename.tab_id) {
                if tab.title != display {
                    tab.title = display;
                    tab_bar.dirty = true;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            self.renderer.render_tabs(ctx, &self.queue);
        }
        self.schedule_redraw_at(now + std::time::Duration::from_millis(600));
    }

    /// Commits the in-place rename. A non-empty title sets `custom_title = true`
    /// (locking the title against shell OSC updates); clearing the title resets
    /// `custom_title = false` and restores live shell title updates.
    pub fn tab_rename_commit(&mut self, ctx: &Context) -> bool {
        let Some(rename) = self.tab_rename.take() else {
            return false;
        };
        let trimmed = rename.buffer.trim();
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        tab_bar.rename_selected = None;
        let fallback_shell = if trimmed.is_empty() {
            tab_bar.current_shell_title(rename.tab_id)
        } else {
            None
        };
        if let Some(tab) = tab_bar.tabs.iter_mut().find(|t| t.id == rename.tab_id) {
            if trimmed.is_empty() {
                tab.custom_title = false;
                tab.last_shell_title_key = (0, 0);
                tab.title = fallback_shell.unwrap_or_else(|| env!("CARGO_PKG_NAME").to_owned());
            } else {
                tab.custom_title = true;
                tab.title = trimmed.to_owned();
            }
            tab_bar.dirty = true;
        }
        self.renderer.render_tabs(ctx, &self.queue);
        crate::gui::session::save_session_async(self);
        true
    }

    /// Cancels in-place renaming and restores the tab's previous title.
    pub fn tab_rename_cancel(&mut self, ctx: &Context) -> bool {
        let Some(rename) = self.tab_rename.take() else {
            return false;
        };
        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        tab_bar.rename_selected = None;
        if let Some(tab) = tab_bar.tabs.iter_mut().find(|t| t.id == rename.tab_id) {
            tab.title = rename.original_title;
            tab_bar.dirty = true;
        }
        self.renderer.render_tabs(ctx, &self.queue);
        true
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
        self.tab_restore_history = ctx.config.tab.restore_history;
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
        if self.toast.take().is_some() || self.close_confirm.take().is_some() {
            // Toasts and dialogs render through the menu overlay, hidden below.
            dirty = true;
        }
        dirty | self.renderer.on_escape(ctx, &self.device, &self.queue)
    }

    /// Shows an auto-hiding bottom-bar toast anchored inside the content area.
    /// When `action` is `Some`, renders a trailing accent button with the action's label.
    pub fn show_toast(&mut self, ctx: &Context, message: String, action: Option<ToastAction>) {
        let now = std::time::Instant::now();
        let scale = ctx.screen.scale_factor;
        let mut measure = |text: &str| {
            self.renderer
                .text
                .measure_text(text, MENU_FONT_SIZE * scale)
                / scale.max(f32::EPSILON)
        };
        let decorations = ctx.config.window.decorations_state();
        let content_left =
            crate::gui::widgets::PaneState::left(decorations.toolbar, ctx.config.tab.position);
        let content_right = ctx.screen.logical_width()
            - crate::gui::widgets::PaneState::right_inset(
                decorations.toolbar,
                ctx.config.tab.position,
            );
        let content_bottom = ctx.screen.logical_height()
            - crate::gui::widgets::PaneState::bottom_inset(
                decorations.toolbar,
                ctx.config.tab.position,
            );
        let content_w = (content_right - content_left).max(0.0);
        let button_label = action.as_ref().map(ToastAction::label);
        let button_label_w = button_label.map(&mut measure);
        let button_w = button_label_w.map(|w| w + TOAST_BUTTON_PAD_X * 2.0);
        let width = (measure(&message)
            + MENU_TEXT_PADDING_X
            + button_w.map_or(0.0, |bw| TOAST_BUTTON_GAP + bw)
            + MENU_TEXT_PADDING_X)
            .clamp(MENU_WIDTH.min(content_w), content_w.max(MENU_WIDTH));
        let menu = &mut self.renderer.menu.pipeline.bindings.menu;
        menu.set_items(
            MenuCacheKey::Toast,
            vec![MenuItem::Header { text: message }],
        );
        menu.set_width(width);
        // Single Header row: padding above and below the text.
        let height = MENU_PADDING * 2.0 + MENU_HEADER_HEIGHT;
        let (x, y) = toast_frame(content_right, content_bottom, width, height);
        let x = x.max(content_left);
        if let (Some(label_w), Some(label)) = (button_label_w, button_label) {
            let [bx, by, bw, bh] = toast_button_rect(x, y, width, label_w);
            menu.toast_action_label = label;
            menu.uniform.button_bounds = [bx, by, bw, bh];
            menu.uniform.button_rgba = Color::new(74, 222, 128, 1.0).into();
        } else {
            menu.uniform.button_bounds = [0.0; 4];
            menu.uniform.button_rgba = [0.0; 4];
        }
        menu.show(ctx, x, y);
        self.renderer.render_menu(ctx, &self.queue);
        let toast = ToastState::new(action, now);
        let expires_at = toast.expires_at;
        self.toast = Some(toast);
        self.schedule_redraw_at(expires_at);
        ctx.window.request_redraw();
    }

    /// Hides the toast bar immediately. No-op when no toast is shown.
    pub fn hide_toast(&mut self, ctx: &Context) {
        if self.toast.take().is_none() {
            return;
        }
        self.renderer.menu.pipeline.bindings.menu.hide();
        self.renderer.render_menu(ctx, &self.queue);
        ctx.window.request_redraw();
    }

    /// Hides an expired toast. Returns true when something was hidden.
    /// If another overlay took over the menu in the meantime, the toast
    /// state is dropped without touching that menu.
    pub fn tick_toast(&mut self, ctx: &Context) -> bool {
        let expired = self
            .toast
            .as_ref()
            .is_some_and(|t| t.is_expired(std::time::Instant::now()));
        if !expired {
            return false;
        }
        let still_toast = matches!(
            self.renderer.menu.pipeline.bindings.menu.cache_key,
            crate::gui::widgets::MenuCacheKey::Toast
        );
        self.toast = None;
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close = None;
        if still_toast {
            self.renderer.menu.pipeline.bindings.menu.hide();
            self.renderer.render_menu(ctx, &self.queue);
            ctx.window.request_redraw();
        }
        true
    }

    /// Processes any PTY resizes that were deferred during a resize burst.
    /// Returns true when a resize is still pending.
    pub fn process_pending_resizes(&mut self) -> bool {
        self.renderer.process_pending_resizes()
    }
}

#[cfg(test)]
mod tab_rename_tests {
    use std::time::{Duration, Instant};

    use super::{
        TabRenameState, rename_backspace, rename_blink_on, rename_click, rename_display,
        rename_type,
    };

    fn state() -> TabRenameState {
        TabRenameState {
            tab_id: 1,
            buffer: "shell".to_owned(),
            original_title: "shell".to_owned(),
            selected: true,
            blink_epoch: Instant::now(),
        }
    }

    #[test]
    fn test_typing_replaces_selection_once() {
        let mut s = state();
        rename_type(&mut s, "x");
        assert_eq!(s.buffer, "x");
        assert!(!s.selected);
        rename_type(&mut s, "y");
        assert_eq!(s.buffer, "xy");
    }

    #[test]
    fn test_backspace_clears_selection() {
        let mut s = state();
        rename_backspace(&mut s, false);
        assert!(s.buffer.is_empty());
        assert!(!s.selected);
    }

    #[test]
    fn test_backspace_word_clears() {
        let mut s = state();
        s.selected = false;
        rename_backspace(&mut s, true);
        assert!(s.buffer.is_empty());
    }

    #[test]
    fn test_click_clears_selection_and_keeps_buffer() {
        // A click inside the editor behaves like a text field: caret only.
        let mut s = state();
        rename_click(&mut s);
        assert!(!s.selected, "a click must drop the select-all");
        assert_eq!(s.buffer, "shell", "the buffer must survive the click");
    }

    #[test]
    fn test_click_on_unselected_rename_is_a_noop() {
        let mut s = state();
        s.selected = false;
        s.buffer = "sh".to_owned();
        rename_click(&mut s);
        assert!(!s.selected);
        assert_eq!(s.buffer, "sh");
    }

    #[test]
    fn test_display_cursor_blink() {
        assert_eq!(rename_display("ab", false, true), "ab│");
        assert_eq!(rename_display("ab", false, false), "ab");
        assert_eq!(rename_display("ab", true, false), "ab");
        assert_eq!(rename_display("ab", true, true), "ab│");
    }

    #[test]
    fn test_blink_phase_toggles() {
        let epoch = Instant::now();
        assert!(rename_blink_on(epoch, epoch));
        assert!(!rename_blink_on(epoch, epoch + Duration::from_millis(600)));
        assert!(rename_blink_on(epoch, epoch + Duration::from_millis(1200)));
    }
}

#[cfg(test)]
mod toast_tests {
    use std::time::{Duration, Instant};

    use super::{
        TOAST_DURATION, TOAST_RESTART_DURATION, ToastAction, ToastState, toast_button_rect,
        toast_error_message, toast_restart_message, toast_success_message,
    };

    #[test]
    fn test_toast_expires_after_duration() {
        let now = Instant::now();
        let toast = ToastState::new(None, now);
        assert!(!toast.is_expired(now));
        assert!(!toast.is_expired(now + TOAST_DURATION - Duration::from_millis(1)));
        assert!(toast.is_expired(now + TOAST_DURATION));
        assert!(toast.is_expired(now + TOAST_DURATION * 2));
    }

    #[test]
    fn test_restart_toast_uses_longer_duration_and_restart_label() {
        let now = Instant::now();
        let toast = ToastState::new(Some(ToastAction::Restart), now);
        assert_eq!(ToastAction::Restart.label(), "Restart");
        assert!(!toast.is_expired(now + TOAST_DURATION));
        assert!(toast.is_expired(now + TOAST_RESTART_DURATION));
        assert!(toast_restart_message().to_lowercase().contains("restart"));
    }

    #[test]
    fn test_success_message_shows_basename_without_click_hint() {
        // The Open button carries the affordance now; the text stays clean.
        let msg = toast_success_message(std::path::Path::new("/tmp/Desktop/navix-shot.png"));
        assert!(msg.contains("navix-shot.png"), "{msg}");
        assert!(!msg.contains("/tmp/Desktop"), "{msg}");
        assert!(!msg.to_lowercase().contains("click"), "{msg}");
    }

    #[test]
    fn test_success_message_falls_back_to_full_path() {
        // A path without a file name (e.g. "/") still yields a message.
        let msg = toast_success_message(std::path::Path::new("/"));
        assert!(!msg.is_empty(), "message must never be empty");
    }

    #[test]
    fn test_error_message_is_dismiss_only() {
        let msg = toast_error_message();
        assert!(msg.to_lowercase().contains("fail"), "{msg}");
        assert!(msg.to_lowercase().contains("click"), "{msg}");
    }

    #[test]
    fn test_toast_button_rect_aligns_to_right_edge() {
        let [bx, by, bw, bh] = toast_button_rect(500.0, 700.0, 300.0, 36.0);
        assert!(bx > 500.0 && bx + bw < 800.0);
        assert!(by > 700.0 && bh > 0.0);
    }
}

#[cfg(test)]
mod toast_placement_tests {
    use super::toast_frame;

    #[test]
    fn test_toast_flush_with_right_and_bottom_edges() {
        // 800x600 viewport, 300x36 bar: right and bottom edges meet the viewport.
        let (x, y) = toast_frame(800.0, 600.0, 300.0, 36.0);
        assert_eq!((x, y), (500.0, 564.0));
        assert_eq!(x + 300.0, 800.0);
        assert_eq!(y + 36.0, 600.0);
    }

    #[test]
    fn test_toast_clamps_to_tiny_viewports() {
        let (x, y) = toast_frame(100.0, 50.0, 300.0, 36.0);
        assert!(x >= 0.0 && y >= 0.0);
    }
}

#[cfg(test)]
mod toast_button_tests {
    use super::toast_button_rect;

    #[test]
    fn test_button_docks_to_bar_end() {
        // 300px-wide bar at x=500: 16px outer pad, 150px label, right edge flush.
        let r = toast_button_rect(500.0, 564.0, 300.0, 150.0);
        assert_eq!(r[0] + r[2], 500.0 + 300.0 - 16.0);
        assert!(r[2] > 0.0 && r[3] > 0.0);
    }

    #[test]
    fn test_button_vertically_centered_in_row() {
        // Row starts after the top padding and is MENU_HEADER_HEIGHT tall.
        let r = toast_button_rect(0.0, 100.0, 400.0, 200.0);
        let row_top = 100.0 + super::MENU_PADDING;
        assert!((r[1] - (row_top + (20.0 - r[3]) / 2.0)).abs() < 1e-4);
    }
}
