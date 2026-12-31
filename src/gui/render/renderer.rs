use wgpu::{Device, Queue, TextureFormat, wgt::SurfaceConfiguration};

use crate::{
    gui::{
        Context,
        render::{
            EventListener,
            components::{
                chrome::ChromeRenderer, floating_pane::FloatingPaneRenderer, menu::MenuRenderer,
                pane::PaneRenderer, tab::TabRenderer, term::TermRenderer,
            },
        },
        text::TextRenderer,
    },
    term::pty::PtyHandle,
};

type PaneChromeFingerprint = (u64, u64, Option<u64>, bool, usize, bool, [u32; 4]);

/// Aggregates all specialized UI component renderers.
pub struct Renderer {
    pub chrome: ChromeRenderer,
    pub floating_pane: FloatingPaneRenderer,
    pub menu: MenuRenderer,
    pub pane: PaneRenderer,
    pub tab: TabRenderer,
    pub text: TextRenderer,
    pub term: TermRenderer,
    /// Fingerprint of the last rendered pane chrome so `render_panes` skips
    /// redundant border/title vertex rebuilds and GPU uploads on every keypress.
    last_pane_chrome: Option<PaneChromeFingerprint>,
    /// Latest OSC 0/2 title published by the floating pane PTY.
    floating_title: Option<String>,
    /// Generation counter of `floating_title`; refreshed when the floating
    /// pane PTY publishes a new title.
    floating_title_gen: u64,
}

impl Renderer {
    /// Creates a new composite renderer.
    pub fn new(
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        config: &SurfaceConfiguration<Vec<TextureFormat>>,
    ) -> Self {
        let mut text = TextRenderer::new(device, config.format, ctx.screen.scale_factor);
        text.configure(queue, &ctx.screen);
        let term = TermRenderer::new(ctx, device, config.format);

        Self {
            chrome: ChromeRenderer::new(ctx, device, config),
            tab: TabRenderer::new(ctx, device, config.format),
            menu: MenuRenderer::new(ctx, device, config.format),
            pane: PaneRenderer::new(ctx, device, config.format),
            floating_pane: FloatingPaneRenderer::new(ctx, device, config.format),
            text,
            term,
            last_pane_chrome: None,
            floating_title: None,
            floating_title_gen: 0,
        }
    }

    /// Processes any PTY resizes that were deferred during a resize burst.
    /// Returns true when a resize is still pending.
    pub fn process_pending_resizes(&mut self) -> bool {
        self.chrome.process_pending_resizes()
    }

    /// Renders the menu and its associated text.
    pub fn render_menu(&mut self, ctx: &Context, queue: &Queue) {
        self.menu.update_menu(queue);
        self.text.render_menu(
            queue,
            &self.menu.pipeline.bindings.menu,
            ctx.screen.scale_factor,
        );
    }

    /// Renders the tab bar and its associated text.
    pub fn render_tabs(&mut self, ctx: &Context, queue: &Queue) {
        let scale_factor = ctx.screen.scale_factor;
        self.tab.render(
            queue,
            &mut self.chrome.pipeline.bindings.tab_bar,
            scale_factor,
            self.chrome
                .pipeline
                .bindings
                .tabs_scrollbar
                .uniform
                .is_visible,
        );
        self.text.render_tabs(
            ctx,
            queue,
            &self.chrome.pipeline.bindings.tab_bar,
            &self.tab.pipeline.bindings.tab,
            scale_factor,
        );
    }

    /// Updates pane chrome (borders/titles/floating pane text) and marks the
    /// terminal renderer dirty without consuming dirty flags or touching the
    /// offscreen accumulation texture. Used by event/operator handlers that do
    /// not run a GPU render pass; actual terminal rendering happens only in
    /// `RedrawRequestedHandler::handle` via `render_panes`.
    pub fn render_pane_chrome(&mut self, ctx: &Context, device: &Device, queue: &Queue) {
        let tab_bar = &self.chrome.pipeline.bindings.tab_bar;
        let selected = tab_bar.state.selected;
        let Some(pane_state) = tab_bar.panes.get(&selected) else {
            self.pane.instance_count = 0;
            self.text.pipeline.bindings.pane.count = 0;
            self.text.pipeline.bindings.helix.count = 0;
            self.text.pipeline.bindings.helix.fp_count = 0;
            self.last_pane_chrome = None;
            self.term.invalidate();
            return;
        };

        let fp = &self.floating_pane.pipeline.bindings.floating_pane;
        let chrome_fp = (
            selected,
            pane_state.focused,
            pane_state.zoomed,
            pane_state.broadcast,
            pane_state.total_panes(),
            fp.is_visible,
            [
                fp.x.to_bits(),
                fp.y.to_bits(),
                fp.width.to_bits(),
                fp.height.to_bits(),
            ],
        );
        let title_widths = self.text.measure_pane_title_widths(
            ctx.screen.scale_factor,
            pane_state,
            ctx.config.pane.border,
        );
        self.pane
            .render(ctx, device, queue, pane_state, &title_widths);
        self.text
            .render_panes(ctx, queue, pane_state, &self.pane.pipeline.bindings.pane);
        self.term.invalidate();
        self.render_floating_pane_text(ctx, queue);
        self.last_pane_chrome = Some(chrome_fp);
    }

    /// Renders the panes and their associated text.
    // Optional floating_pty: (pty, body_x, body_y, body_w, body_h) in logical coords.
    pub fn render_panes(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
    ) {
        let tab_bar = &self.chrome.pipeline.bindings.tab_bar;
        let selected = tab_bar.state.selected;
        let Some(pane_state) = tab_bar.panes.get(&selected) else {
            self.pane.instance_count = 0;
            self.text.pipeline.bindings.pane.count = 0;
            self.text.pipeline.bindings.helix.count = 0;
            self.text.pipeline.bindings.helix.fp_count = 0;
            self.last_pane_chrome = None;
            return;
        };

        let fp = &self.floating_pane.pipeline.bindings.floating_pane;
        let chrome_fp = (
            selected,
            pane_state.focused,
            pane_state.zoomed,
            pane_state.broadcast,
            pane_state.total_panes(),
            fp.is_visible,
            [
                fp.x.to_bits(),
                fp.y.to_bits(),
                fp.width.to_bits(),
                fp.height.to_bits(),
            ],
        );
        let chrome_changed = self.last_pane_chrome != Some(chrome_fp);
        if chrome_changed {
            let title_widths = self.text.measure_pane_title_widths(
                ctx.screen.scale_factor,
                pane_state,
                ctx.config.pane.border,
            );
            self.pane
                .render(ctx, device, queue, pane_state, &title_widths);
            self.text
                .render_panes(ctx, queue, pane_state, &self.pane.pipeline.bindings.pane);
        }

        self.term
            .render(ctx, device, queue, pane_state, floating_pty, selected);
        self.text.render_helix(ctx, queue, pane_state, floating_pty);

        if chrome_changed {
            self.render_floating_pane_text(ctx, queue);
            self.last_pane_chrome = Some(chrome_fp);
        }
    }

    /// Updates the floating pane title and re-renders its title bar text.
    pub fn set_floating_pane_title(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        title: Option<String>,
        title_gen: u64,
    ) {
        self.floating_title = title;
        self.floating_title_gen = title_gen;
        self.render_floating_pane_text(ctx, queue);
    }

    /// Polls the floating pane PTY for OSC 0/2 title changes.
    ///
    /// Pass `None` when the floating pane is hidden or has no PTY so a
    /// freshly opened pane always publishes its (possibly empty) title.
    pub fn poll_floating_pane_title(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        pty: Option<&PtyHandle>,
    ) {
        use std::sync::atomic::Ordering;
        let Some(pty) = pty else {
            if self.floating_title.is_some() || self.floating_title_gen != 0 {
                self.floating_title = None;
                self.floating_title_gen = 0;
                self.render_floating_pane_text(ctx, queue);
            }
            return;
        };
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let gen_now = sb.title_gen.load(Ordering::Acquire);
        if gen_now == self.floating_title_gen {
            return;
        }
        let title = sb.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
        drop(sb);
        let title = if title.is_empty() { None } else { Some(title) };
        self.set_floating_pane_title(ctx, queue, title, gen_now);
    }

    /// Renders the text associated with the floating pane.
    pub fn render_floating_pane_text(&mut self, ctx: &Context, queue: &Queue) {
        let scale_factor = ctx.screen.scale_factor;
        self.text.render_floating_pane(
            queue,
            &mut self.floating_pane,
            self.floating_title.as_deref(),
            scale_factor,
        );
    }

    /// Finalizes tab dragging and re-renders tabs.
    pub fn tab_drag_end(&mut self, ctx: &Context, queue: &Queue) -> bool {
        let bindings = &mut self.chrome.pipeline.bindings;
        if !bindings.tab_bar.end_drag() {
            return false;
        }
        self.render_tabs(ctx, queue);
        true
    }

    /// Finalizes scrollbar dragging and updates its state.
    pub fn tabs_scrollbar_drag_end(&mut self, queue: &Queue) {
        let bindings = &mut self.chrome.pipeline.bindings;
        if !bindings.tabs_scrollbar.is_dragging() {
            return;
        }
        bindings.tabs_scrollbar.end_drag();
        bindings.update_tabs_scrollbar();
        self.chrome.update_tabs_scrollbar(queue);
    }
}

impl EventListener for Renderer {
    fn on_config(&mut self, ctx: &Context, device: &Device, queue: &Queue) {
        self.chrome.on_config(ctx, device, queue);
        self.floating_pane.on_config(ctx, device, queue);
        self.menu.on_config(ctx, device, queue);
        self.pane.on_config(ctx, device, queue);
        self.tab.on_config(ctx, device, queue);
        self.text.on_config(ctx, device, queue);
        self.term.on_config(ctx, device, queue);

        if !ctx.config.window.toolbar {
            self.tab_drag_end(ctx, queue);
            self.tabs_scrollbar_drag_end(queue);
        }

        self.render_menu(ctx, queue);
        self.render_tabs(ctx, queue);
        self.render_pane_chrome(ctx, device, queue);
    }

    fn on_appearance(&mut self, ctx: &Context, device: &Device, queue: &Queue) {
        self.chrome.on_appearance(ctx, device, queue);
        self.floating_pane.on_appearance(ctx, device, queue);
        self.menu.on_appearance(ctx, device, queue);
        self.pane.on_appearance(ctx, device, queue);
        self.tab.on_appearance(ctx, device, queue);
        self.text.on_appearance(ctx, device, queue);
        self.term.on_appearance(ctx, device, queue);

        self.render_menu(ctx, queue);
        self.render_tabs(ctx, queue);
        self.render_pane_chrome(ctx, device, queue);
    }

    fn on_screen(&mut self, ctx: &Context, device: &Device, queue: &Queue) {
        self.chrome.on_screen(ctx, device, queue);
        self.floating_pane.on_screen(ctx, device, queue);
        self.menu.on_screen(ctx, device, queue);
        self.pane.on_screen(ctx, device, queue);
        self.tab.on_screen(ctx, device, queue);
        self.text.on_screen(ctx, device, queue);
        self.term.on_screen(ctx, device, queue);

        self.render_tabs(ctx, queue);
        self.render_pane_chrome(ctx, device, queue);
    }

    fn on_cursor_move(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        physical_x: f32,
        physical_y: f32,
    ) -> bool {
        let mut dirty = false;
        dirty |= self
            .chrome
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);
        dirty |= self
            .floating_pane
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);
        dirty |= self
            .menu
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);
        dirty |= self
            .pane
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);
        dirty |= self
            .tab
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);
        dirty |= self
            .text
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);
        dirty |= self
            .term
            .on_cursor_move(ctx, device, queue, physical_x, physical_y);

        if dirty {
            self.render_tabs(ctx, queue);
        }
        dirty
    }

    fn on_mouse_press(&mut self, ctx: &Context, device: &Device, queue: &Queue, is_pressed: bool) {
        self.chrome.on_mouse_press(ctx, device, queue, is_pressed);
        self.floating_pane
            .on_mouse_press(ctx, device, queue, is_pressed);
        self.menu.on_mouse_press(ctx, device, queue, is_pressed);
        self.pane.on_mouse_press(ctx, device, queue, is_pressed);
        self.tab.on_mouse_press(ctx, device, queue, is_pressed);
        self.text.on_mouse_press(ctx, device, queue, is_pressed);
        self.term.on_mouse_press(ctx, device, queue, is_pressed);

        // Only rebuild tab bar geometry/text when the pointer is in the chrome
        // toolbar area or an active tab/scrollbar drag is in progress; clicks
        // inside the terminal body should not trigger tab text re-shaping.
        let mouse_y_logical = self.chrome.pipeline.bindings.state.mouse_position[1]
            / ctx.screen.scale_factor.max(1.0);
        let in_chrome = ctx.config.window.toolbar && mouse_y_logical <= 48.0;
        if in_chrome || self.chrome.is_tab_dragging() || self.chrome.is_scrollbar_dragging() {
            self.render_tabs(ctx, queue);
        }
    }

    fn on_escape(&mut self, ctx: &Context, device: &Device, queue: &Queue) -> bool {
        let mut dirty = self.chrome.on_escape(ctx, device, queue);
        dirty |= self.floating_pane.on_escape(ctx, device, queue);
        dirty |= self.menu.on_escape(ctx, device, queue);
        dirty |= self.pane.on_escape(ctx, device, queue);
        dirty |= self.tab.on_escape(ctx, device, queue);
        dirty |= self.text.on_escape(ctx, device, queue);
        dirty |= self.term.on_escape(ctx, device, queue);

        if dirty {
            self.render_menu(ctx, queue);
        }
        dirty
    }
}
