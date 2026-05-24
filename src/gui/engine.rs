use crate::{
    gui::{
        Context, Screen,
        chrome::ChromeRenderer,
        floating_pane::FloatingPaneRenderer,
        menu::MenuRenderer,
        pane::PaneRenderer,
        tab::TabRenderer,
        text::TextRenderer,
        widgets::{
            FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, PANE_BORDER_HIT_AREA,
            PaneCloseResult, PaneState, TAB_DRAG_AUTOSCROLL_MAX, TAB_DRAG_EDGE_AUTOSCROLL, TabId,
        },
    },
    manifest::{PaneEqualizeMode, TabPosition, Theme, Tint},
};
use navix_bsp_tree::{Direction, NodeId, Split};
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
    pane_border_drag: Option<PaneBorderDrag>,
    is_dark: bool,
}

#[derive(Debug, Clone)]
struct PaneBorderDrag {
    borders: Vec<(NodeId, Direction)>,
    last_x: f32,
    last_y: f32,
}

pub struct Renderer {
    pub chrome: ChromeRenderer,
    pub text: TextRenderer,
    pub tab: TabRenderer,
    pub menu: MenuRenderer,
    pub pane: PaneRenderer,
    pub floating_pane: FloatingPaneRenderer,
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
                config.present_mode = PresentMode::Fifo;
                config.desired_maximum_frame_latency = 2;
                config
            })
            .unwrap_or_else(|| wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: surface_format,
                width: ctx.screen.width,
                height: ctx.screen.height,
                present_mode: PresentMode::Fifo,
                alpha_mode,
                view_formats: vec![],
                desired_maximum_frame_latency: 2,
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
            pane_border_drag: None,
            is_dark: ctx.is_dark,
        })
    }

    pub fn scale_factor(&self) -> f32 {
        self.renderer.chrome.scale_factor()
    }

    pub fn update_theme(&mut self, ctx: &Context) {
        self.is_dark = ctx.is_dark;
        let theme = ctx.config.theme(ctx.is_dark);
        self.renderer.chrome.update_theme(&self.queue, theme);
        self.renderer
            .chrome
            .update_appearance(&self.queue, ctx.is_dark, theme);
        self.renderer
            .tab
            .update_appearance(&self.queue, ctx.is_dark, theme);
        self.renderer
            .menu
            .update_appearance(&self.queue, ctx.is_dark);
        self.renderer.pane.update_appearance(
            &self.queue,
            theme,
            &ctx.config.pane.focused_color,
            ctx.is_dark,
        );
        self.renderer
            .pane
            .update_border_style(&self.queue, ctx.config.pane.border);
        self.renderer
            .floating_pane
            .update_appearance(&self.queue, ctx.is_dark, theme);
        self.render_menu();
        self.render_tabs();
        self.render_panes();
        self.render_floating_pane_text();
    }

    pub fn update_visibility(
        &mut self,
        screen: &Screen,
        native_decorations: bool,
        custom_buttons: bool,
        show_toolbar: bool,
    ) {
        self.renderer.chrome.update_visibility(
            &self.queue,
            screen,
            native_decorations,
            custom_buttons,
            show_toolbar,
        );
        self.renderer.menu.update_menu(&self.queue);
        if !show_toolbar {
            self.tab_drag_end();
            self.tabs_scrollbar_drag_end();
            self.tabs_bar_drop();
        }
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.render_tabs();
        self.render_panes();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
    }

    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme, focused_color: &Tint) {
        self.is_dark = is_dark;
        self.renderer
            .chrome
            .update_appearance(&self.queue, is_dark, theme);
        self.renderer
            .tab
            .update_appearance(&self.queue, is_dark, theme);
        self.renderer.menu.update_appearance(&self.queue, is_dark);
        self.renderer
            .floating_pane
            .update_appearance(&self.queue, is_dark, theme);
        self.renderer
            .pane
            .update_appearance(&self.queue, theme, focused_color, is_dark);
        self.render_menu();
        self.render_tabs();
        self.render_panes();
        self.render_floating_pane_text();
    }

    pub fn update_screen(&mut self, screen: &Screen) {
        self.renderer.chrome.update_screen(&self.queue, screen);
        self.renderer.text.configure(&self.queue, screen);
        self.renderer.tab.update_screen(&self.queue, screen);
        self.renderer.pane.update_screen(&self.queue, screen);
        self.renderer.menu.update_screen(&self.queue, screen);
        self.renderer
            .floating_pane
            .update_screen(&self.queue, screen);
        // Clamp floating pane to new screen bounds
        {
            let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
            let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
            fp.set_window_radius(self.renderer.chrome.pipeline.bindings.state.window_radius);
            fp.clamp_to_screen(screen.logical_width(), screen.logical_height(), content_top);
            fp.sync_uniform();
        }
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
        self.render_floating_pane_text();
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.render_tabs();
        self.render_panes();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
    }

    pub fn update_mouse_position(&mut self, x: f32, y: f32) -> bool {
        let mut dirty = self
            .renderer
            .chrome
            .update_mouse_position(&self.queue, x, y);

        if dirty {
            self.render_tabs();
        }

        if self.is_scrollbar_dragging() || self.is_tab_dragging() {
            return dirty;
        }

        let scale_factor = self.scale_factor();
        if self.show_toolbar()
            && self
                .renderer
                .chrome
                .pipeline
                .bindings
                .tab_bar
                .update_hover(x / scale_factor, y / scale_factor)
        {
            self.render_tabs();
            dirty = true;
        }

        dirty
    }

    pub fn update_mouse_pressed(&mut self, is_pressed: bool) {
        self.renderer
            .chrome
            .update_mouse_pressed(&self.queue, is_pressed);
        self.render_tabs();
    }

    pub fn update_menu(&mut self) {
        self.renderer.menu.update_menu(&self.queue);
    }

    pub fn render_menu(&mut self) {
        self.renderer.menu.update_menu(&self.queue);
        self.renderer.text.render_menu(
            &self.queue,
            &self.renderer.menu.pipeline.bindings.menu,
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
        self.renderer.pane.update_screen(&self.queue, screen);
        self.renderer.menu.update_screen(&self.queue, screen);
        self.renderer
            .floating_pane
            .update_screen(&self.queue, screen);
        {
            let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
            let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
            fp.set_window_radius(self.renderer.chrome.pipeline.bindings.state.window_radius);
            fp.clamp_to_screen(screen.logical_width(), screen.logical_height(), content_top);
            fp.sync_uniform();
        }
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
        self.render_floating_pane_text();
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.render_tabs();
        self.render_panes();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
    }

    pub fn escape(&mut self) -> bool {
        self.hide_menu()
    }

    pub fn tab_reset_pending_close(&mut self) {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close = None;
    }

    pub fn selected_tab_id(&self) -> TabId {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .selected
    }

    pub fn tab_is_pinned(&self, id: TabId) -> bool {
        self.renderer.chrome.pipeline.bindings.tab_bar.is_pinned(id)
    }

    pub fn tab_pending_close_id(&self) -> Option<TabId> {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close
    }

    pub fn tab_set_pending_close(&mut self, id: TabId) {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .pinned_pending_close = Some(id);
    }

    pub fn tab_toggle_pin(&mut self, id: TabId) -> bool {
        if !self.show_toolbar() {
            return false;
        }

        let dirty = self.hide_menu();

        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if !tab_bar.toggle_pin(id) {
            return dirty;
        }

        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.renderer
            .chrome
            .pipeline
            .bindings
            .update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
        self.refresh_tab_hover();
        self.render_tabs();
        true
    }

    pub fn tabs_bar_drop(&mut self) {
        let bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if !bar.drop_tabs() {
            return;
        }
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.refresh_tab_hover();
        self.render_tabs();
        self.renderer
            .chrome
            .pipeline
            .bindings
            .update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
    }

    pub fn tab_create(&mut self, source_id: Option<TabId>, title: &str, position: TabPosition) {
        if !self.show_toolbar() {
            return;
        }

        self.hide_menu();

        let (scale_factor, resolution, native_decorations) = {
            let state = &self.renderer.chrome.pipeline.bindings.state;
            (
                state.scale_factor,
                state.resolution,
                state.native_decorations > 0.5,
            )
        };
        let show_toolbar = self.show_toolbar();
        let custom_buttons = self.show_custom_buttons();
        let pane = PaneState::new(
            &Screen {
                scale_factor,
                width: resolution[0] as u32,
                height: resolution[1] as u32,
            },
            show_toolbar,
            custom_buttons || native_decorations,
        );

        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let id = bindings.tab_bar.create(source_id, title, position, pane);

        bindings.update_tab_bar();
        if let Some(index) = bindings.tab_bar.position(id) {
            bindings.tab_bar.ensure_visible(index);
        }
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
        self.refresh_tab_hover();
        self.render_tabs();
        self.render_panes();
    }

    pub fn tab_create_new_button(&mut self) {
        self.tab_create(None, env!("CARGO_PKG_NAME"), TabPosition::Last);
    }

    pub fn pane_broadcast(&mut self) {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .broadcast_panes();
        self.render_panes();
        self.hide_menu();
    }

    pub fn pane_open_floating(&mut self) {
        let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
        let screen = self.screen();
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.set_window_radius(self.renderer.chrome.pipeline.bindings.state.window_radius);
        fp.toggle(&screen, content_top);
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
        self.render_floating_pane_text();
        self.hide_menu();
    }

    fn screen(&self) -> Screen {
        let state = &self.renderer.chrome.pipeline.bindings.state;
        Screen {
            scale_factor: state.scale_factor,
            width: state.resolution[0] as u32,
            height: state.resolution[1] as u32,
        }
    }

    pub fn floating_pane_is_dragging(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_dragging()
    }

    pub fn floating_pane_drag_begin(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .begin_drag(logical_mouse_x, logical_mouse_y);
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
    }

    pub fn floating_pane_drag_to(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        let screen = self.screen();
        let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.drag_to(logical_mouse_x, logical_mouse_y);
        fp.clamp_to_screen(screen.logical_width(), screen.logical_height(), content_top);
        fp.sync_uniform();
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
        self.render_floating_pane_text();
    }

    pub fn floating_pane_drag_end(&mut self) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .end_drag();
    }

    pub fn floating_pane_resize_begin(
        &mut self,
        _edge: u8,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .begin_resize(logical_mouse_x, logical_mouse_y);
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
    }

    pub fn floating_pane_resize_to(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        let screen = self.screen();
        let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.resize_to(logical_mouse_x, logical_mouse_y);
        fp.clamp_to_screen(screen.logical_width(), screen.logical_height(), content_top);
        fp.sync_uniform();
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
        self.render_floating_pane_text();
    }

    pub fn floating_pane_resize_end(&mut self) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .end_resize();
    }

    pub fn floating_pane_is_resizing(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_resizing()
    }

    pub fn floating_pane_is_visible(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_visible
    }

    pub fn floating_pane_move(&mut self, dx: f32, dy: f32) {
        let screen = self.screen();
        let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.move_by(
            dx,
            dy,
            screen.logical_width(),
            screen.logical_height(),
            content_top,
        );
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
    }

    pub fn floating_pane_resize(&mut self, dw: f32, dh: f32) {
        let screen = self.screen();
        let content_top = PaneState::top(self.show_toolbar(), self.show_custom_buttons());
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.resize_by(
            dw,
            dh,
            screen.logical_width(),
            screen.logical_height(),
            content_top,
        );
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
    }

    pub fn floating_pane_update_hover(&mut self, logical_x: f32, logical_y: f32) -> bool {
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        if !fp.is_visible {
            fp.close_hovered = false;
            return false;
        }
        let r = FLOATING_PANE_CLOSE_RADIUS;
        let m = FLOATING_PANE_CLOSE_MARGIN;
        let cx = fp.x + m + r;
        let cy = fp.y + m + r;
        let dx = logical_x - cx;
        let dy = logical_y - cy;
        let hovered = dx * dx + dy * dy <= r * r;
        if fp.close_hovered != hovered {
            fp.close_hovered = hovered;
            fp.sync_uniform();
            self.renderer
                .floating_pane
                .update_floating_pane(&self.queue);
            return true;
        }
        false
    }

    pub fn floating_pane_close_pressed(&mut self) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .close_pressed = true;
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
    }

    pub fn floating_pane_close_is_pressed(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .close_pressed
    }

    pub fn floating_pane_close(&mut self) {
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.close_pressed = false;
        fp.hide();
        self.renderer
            .floating_pane
            .update_floating_pane(&self.queue);
        self.render_floating_pane_text();
    }

    pub fn pane_stack_activate(&mut self, direction: Direction) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .pane_stack_activate(direction);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_equalize(&mut self, mode: PaneEqualizeMode) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .equalize_panes(mode);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_goto(&mut self, direction: Direction) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .goto_pane(direction);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_resize(&mut self, direction: Direction, step_size: usize) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .resize_pane(direction, step_size);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_swap(&mut self, direction: Direction) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .swap_pane(direction);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_zoom(&mut self, mouse_pos: Option<(usize, usize)>) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .zoom_pane(mouse_pos);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_focus(&mut self, id: NodeId) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .pane_focus(id);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_close(&mut self, mouse_pos: Option<(usize, usize)>) -> PaneCloseResult {
        self.hide_menu();
        let res = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_pane(mouse_pos);
        if matches!(res, PaneCloseResult::Merge) {
            self.render_panes();
        }
        res
    }

    pub fn pane_stack_close(&mut self, mouse_pos: Option<(usize, usize)>) -> PaneCloseResult {
        self.hide_menu();
        let res = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_pane_stack(mouse_pos);
        if matches!(res, PaneCloseResult::Merge) {
            self.render_panes();
        }
        res
    }

    pub fn pane_stack_add(&mut self, mouse_pos: Option<(usize, usize)>) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .pane_stack_add(mouse_pos);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_close_others(&mut self, mouse_pos: Option<(usize, usize)>) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_other_panes(mouse_pos);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_split(&mut self, mouse_pos: Option<(usize, usize)>, split: Split) -> bool {
        let dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .split(mouse_pos, split);
        if dirty {
            self.render_panes();
        }
        self.hide_menu() || dirty
    }

    pub fn pane_border_drag_begin(
        &mut self,
        split_id: NodeId,
        split: Split,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) {
        let tab_bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get(&tab_bar.state.selected) {
            // Prioritise the hit-tested border, then add any other borders from
            // the proximity search (e.g. at intersections).
            let mut borders = Vec::new();
            if let Some(info) = pane_state.border_drag_info(split_id, split) {
                borders.push(info);
            }

            let found =
                pane_state.find_borders(logical_mouse_x, logical_mouse_y, PANE_BORDER_HIT_AREA);

            for (id, s) in found {
                if id == split_id {
                    continue;
                }
                if let Some(info) = pane_state.border_drag_info(id, s) {
                    borders.push(info);
                }
            }

            if !borders.is_empty() {
                self.pane_border_drag = Some(PaneBorderDrag {
                    borders,
                    last_x: logical_mouse_x,
                    last_y: logical_mouse_y,
                });
            }
        }
    }

    pub fn pane_border_drag_to(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) -> bool {
        let Some(ref mut drag) = self.pane_border_drag else {
            return false;
        };
        let dx = logical_mouse_x - drag.last_x;
        let dy = logical_mouse_y - drag.last_y;
        if dx.abs() < 0.5 && dy.abs() < 0.5 {
            return false;
        }

        let tab_bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if let Some(pane_state) = tab_bar.panes.get_mut(&tab_bar.state.selected) {
            for &(leaf_id, direction) in &drag.borders {
                let delta = match direction {
                    Direction::Right | Direction::Left => dx,
                    Direction::Up | Direction::Down => dy,
                };
                pane_state.resize_delta(leaf_id, direction, delta);
            }
        }
        drag.last_x = logical_mouse_x;
        drag.last_y = logical_mouse_y;
        self.render_panes();
        true
    }

    pub fn pane_border_drag_end(&mut self) {
        self.pane_border_drag = None;
    }

    pub fn is_pane_border_dragging(&self) -> bool {
        self.pane_border_drag.is_some()
    }

    pub fn pane_border_drag_direction(&self) -> Option<Direction> {
        self.pane_border_drag
            .as_ref()
            .and_then(|drag| drag.borders.first())
            .map(|(_, dir)| *dir)
    }

    pub fn pane_border_drag_count(&self) -> usize {
        self.pane_border_drag
            .as_ref()
            .map(|drag| drag.borders.len())
            .unwrap_or(0)
    }

    pub fn tab_close(&mut self, id: TabId) {
        self.hide_menu();

        if !self.show_toolbar() {
            return;
        }

        let bar = &mut self.renderer.chrome.pipeline.bindings.tab_bar;
        if bar.position(id).is_none() {
            return;
        }
        bar.close(id);
        self.renderer.chrome.pipeline.bindings.update_tab_bar();
        self.refresh_tab_hover();
        self.render_tabs();
        self.render_panes();
        self.renderer
            .chrome
            .pipeline
            .bindings
            .update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.renderer.chrome.update_new_tab(&self.queue);
    }

    pub fn tab_close_others(&mut self, id: Option<TabId>) -> bool {
        let mut dirty = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .close_others(id);

        let menu_dirty = self.hide_menu();
        if let Some(id) = id {
            dirty |= self.tab_select(id);
        }

        if dirty {
            self.renderer.chrome.pipeline.bindings.update_tab_bar();
            self.refresh_tab_hover();
            self.render_tabs();
            self.renderer
                .chrome
                .pipeline
                .bindings
                .update_tabs_scrollbar();
            self.renderer.chrome.update_tabs_scrollbar(&self.queue);
            self.renderer.chrome.update_new_tab(&self.queue);
        }

        menu_dirty || dirty
    }

    pub fn tab_select(&mut self, id: TabId) -> bool {
        let dirty = self.hide_menu();
        if self.renderer.chrome.pipeline.bindings.tab_bar.select(id) {
            self.refresh_tab_select();
            return true;
        }
        dirty
    }

    pub fn tab_select_index(&mut self, index: usize) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        if bindings.state.show_toolbar < 0.5 {
            return false;
        }

        let dirty = if bindings.tab_bar.select_index(index) {
            self.refresh_tab_select();
            true
        } else {
            false
        };

        self.hide_menu() || dirty
    }

    pub fn tab_select_position(&mut self, position: TabPosition) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        if bindings.state.show_toolbar < 0.5 {
            return false;
        }

        let dirty = if bindings.tab_bar.select_position(position) {
            self.refresh_tab_select();
            true
        } else {
            false
        };

        self.hide_menu() || dirty
    }

    pub fn tabs_is_empty(&self) -> bool {
        self.renderer.chrome.pipeline.bindings.tab_bar.is_empty()
    }

    pub fn tabs_bounds_scissor(&self) -> Option<(u32, u32, u32, u32)> {
        if !self.show_toolbar() {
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

    // Scissor rect for the unpinned region only, when pinned tabs are sticky and would
    // otherwise have scrolling unpinned tabs draw under them. Returns None when no clipping
    // is required (no pinned tabs, scrolls-together mode, or empty bar).
    pub fn tabs_unpinned_scissor(&self) -> Option<(u32, u32, u32, u32)> {
        if !self.show_toolbar() {
            return None;
        }

        let tabs = &self.renderer.chrome.pipeline.bindings.tab_bar;
        if tabs.state.pinned_count == 0 || tabs.pinned_scrolls() {
            return None;
        }

        let base = self.tabs_bounds_scissor()?;
        let scale_factor = self.scale_factor();
        let pinned_w_px = (tabs.pinned_region_width() * scale_factor).round() as u32;
        let new_x = base.0.saturating_add(pinned_w_px);
        let new_w = base.2.saturating_sub(pinned_w_px);
        if new_w == 0 {
            return None;
        }
        Some((new_x, base.1, new_w, base.3))
    }

    pub fn is_tab_dragging(&self) -> bool {
        self.renderer.chrome.pipeline.bindings.tab_bar.is_dragging()
    }

    pub fn tab_drag_begin(&mut self, id: TabId, logical_mouse_x: f32) -> bool {
        let selected = self.tab_select(id);
        let started = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .begin_drag(id, logical_mouse_x);
        if started {
            self.render_tabs();
        }
        selected || started
    }

    pub fn tab_drag_to(&mut self, logical_mouse_x: f32) -> bool {
        if !self.is_tab_dragging() {
            return false;
        }

        let scroll_dirty = {
            let bindings = &mut self.renderer.chrome.pipeline.bindings;
            if bindings.tab_bar.has_overflow() {
                let bounds = &bindings.tab_bar.bounds;
                let left_edge = bounds.x + TAB_DRAG_EDGE_AUTOSCROLL;
                let right_edge = bounds.x + bounds.width - TAB_DRAG_EDGE_AUTOSCROLL;

                let into_left = (left_edge - logical_mouse_x).max(0.0);
                let into_right = (logical_mouse_x - right_edge).max(0.0);
                let dx = (into_right - into_left)
                    .clamp(-TAB_DRAG_AUTOSCROLL_MAX, TAB_DRAG_AUTOSCROLL_MAX);

                dx.abs() > f32::EPSILON && bindings.tab_bar.scroll_by(dx)
            } else {
                false
            }
        };
        if scroll_dirty {
            self.renderer
                .chrome
                .pipeline
                .bindings
                .update_tabs_scrollbar();
            self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        }

        let update = self
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .drag_to(logical_mouse_x);
        if !update.cursor_moved && !update.swapped && !scroll_dirty {
            return false;
        }
        self.render_tabs();
        true
    }

    pub fn tab_drag_end(&mut self) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        if !bindings.tab_bar.end_drag() {
            return false;
        }
        self.render_tabs();
        true
    }

    pub fn tab_bar_in_zone(&self, x_logical: f32, y_logical: f32) -> bool {
        let bounds = &self.renderer.chrome.pipeline.bindings.tab_bar.bounds;
        x_logical >= bounds.x
            && x_logical <= bounds.x + bounds.width
            && y_logical >= bounds.y
            && y_logical <= bounds.y + bounds.height
    }

    pub fn scroll_tab_bar(&mut self, dx_logical: f32) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;

        if !bindings.tab_bar.has_overflow() || !bindings.tab_bar.scroll_by(dx_logical) {
            return false;
        }

        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.refresh_tab_hover();
        self.render_tabs();
        true
    }

    pub fn is_scrollbar_dragging(&self) -> bool {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .tabs_scrollbar
            .is_dragging()
    }

    pub fn tabs_scrollbar_drag_begin(&mut self) {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        bindings
            .tabs_scrollbar
            .begin_drag(bindings.state.mouse_position[0] / bindings.state.scale_factor);
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
    }

    pub fn tabs_scrollbar_drag_to(&mut self, logical_mouse_x: f32) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let Some(t) = bindings.tabs_scrollbar.drag_to(logical_mouse_x) else {
            return false;
        };
        if !bindings
            .tab_bar
            .set_scroll_offset(t * bindings.tab_bar.max_scroll())
        {
            return false;
        }
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.render_tabs();
        true
    }

    pub fn tabs_scrollbar_drag_end(&mut self) {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        if !bindings.tabs_scrollbar.is_dragging() {
            return;
        }
        bindings.tabs_scrollbar.end_drag();
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
    }

    pub fn tabs_scrollbar_jump(&mut self, logical_mouse_x: f32) -> bool {
        let bindings = &mut self.renderer.chrome.pipeline.bindings;
        let Some(t) = bindings.tabs_scrollbar.jump_to(logical_mouse_x) else {
            return false;
        };
        let scrolled = bindings
            .tab_bar
            .set_scroll_offset(t * bindings.tab_bar.max_scroll());
        bindings.update_tabs_scrollbar();
        bindings.tabs_scrollbar.begin_drag(logical_mouse_x);
        bindings.update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        if scrolled {
            self.render_tabs();
        }
        scrolled
    }

    pub fn hide_menu(&mut self) -> bool {
        let menu = &mut self.renderer.menu.pipeline.bindings.menu;
        if menu.is_visible {
            menu.hide();
            self.render_menu();
            return true;
        }
        false
    }

    fn refresh_tab_select(&mut self) {
        self.renderer
            .chrome
            .pipeline
            .bindings
            .update_tabs_scrollbar();
        self.renderer.chrome.update_tabs_scrollbar(&self.queue);
        self.refresh_tab_hover();
        self.render_tabs();
        self.render_panes();
    }

    fn refresh_tab_hover(&mut self) {
        let mouse_position = self.renderer.chrome.pipeline.bindings.state.mouse_position;
        let scale_factor = self.scale_factor();
        self.renderer.chrome.pipeline.bindings.tab_bar.update_hover(
            mouse_position[0] / scale_factor,
            mouse_position[1] / scale_factor,
        );
    }

    fn render_tabs(&mut self) {
        let scale_factor = self.scale_factor();
        self.renderer.tab.render(
            &self.queue,
            &mut self.renderer.chrome.pipeline.bindings.tab_bar,
            scale_factor,
            self.renderer
                .chrome
                .pipeline
                .bindings
                .tabs_scrollbar
                .uniform
                .is_visible,
        );
        self.renderer.text.render_tabs(
            &self.queue,
            &self.renderer.chrome.pipeline.bindings.tab_bar,
            &self.renderer.tab.pipeline.bindings.tab,
            scale_factor,
        );
    }

    pub fn update_pane_style(&mut self, ctx: &Context) {
        self.renderer
            .pane
            .update_border_style(&self.queue, ctx.config.pane.border);
        self.renderer.pane.update_appearance(
            &self.queue,
            ctx.config.theme(ctx.is_dark),
            &ctx.config.pane.focused_color,
            ctx.is_dark,
        );
        self.render_panes();
    }

    fn show_toolbar(&self) -> bool {
        self.renderer.chrome.pipeline.bindings.state.show_toolbar > 0.5
    }

    fn show_custom_buttons(&self) -> bool {
        self.renderer.chrome.pipeline.bindings.state.custom_buttons > 0.5
    }

    fn render_panes(&mut self) {
        let scale_factor = self.scale_factor();
        let state = &self.renderer.chrome.pipeline.bindings.state;
        let screen = Screen {
            scale_factor: state.scale_factor,
            width: state.resolution[0] as u32,
            height: state.resolution[1] as u32,
        };
        let tab_bar = &self.renderer.chrome.pipeline.bindings.tab_bar;
        let selected = tab_bar.state.selected;
        let Some(pane_state) = tab_bar.panes.get(&selected) else {
            self.renderer.pane.instance_count = 0;
            self.renderer.text.pipeline.bindings.pane.count = 0;
            return;
        };
        let show_toolbar = self.show_toolbar();
        let custom_buttons = self.show_custom_buttons();
        let title_width = self.renderer.text.measure_pane_title_width(scale_factor);
        self.renderer.pane.render(
            &self.device,
            &self.queue,
            pane_state,
            scale_factor,
            &screen,
            show_toolbar,
            custom_buttons,
            title_width,
        );
        self.renderer.text.render_panes(
            &self.queue,
            pane_state,
            &self.renderer.pane.pipeline.bindings.pane,
            scale_factor,
            show_toolbar,
            custom_buttons || state.native_decorations > 0.5,
            screen.logical_height(),
        );
        self.render_floating_pane_text();
    }

    fn render_floating_pane_text(&mut self) {
        if let Some(ref theme) = self.renderer.floating_pane.pipeline.bindings.theme {
            let state = &self.renderer.chrome.pipeline.bindings.state;
            let scale = self.scale_factor();
            let screen_w = state.resolution[0] / scale;
            let screen_h = state.resolution[1] / scale;
            self.renderer.text.render_floating_pane(
                &self.queue,
                &self.renderer.floating_pane.pipeline.bindings.floating_pane,
                theme,
                scale,
                &mut self.renderer.floating_pane.text,
                screen_w,
                screen_h,
                self.is_dark,
            );
        }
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
            menu: MenuRenderer::new(ctx, device, config.format),
            pane: PaneRenderer::new(ctx, device, config.format),
            floating_pane: FloatingPaneRenderer::new(ctx, device, config.format),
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
