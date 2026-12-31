use cosmic_text::{Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use navix_bsp_tree::NodeId;
use rustc_hash::FxHashMap;
use wgpu::{Device, Queue, TextureFormat};

use crate::{
    gui::{
        Context, Screen,
        fonts::{FONT_ICON, FONT_UI},
        render::{EventListener, components::floating_pane::FloatingPaneRenderer},
        text::{Atlas, TextPipeline},
        uniforms::{PaneUniform, TabUniform},
        widgets::{Menu, PaneState, TabBar},
    },
    manifest::PaneBorderStyle,
};

/// High-level text renderer coordinating the atlas and text pipelines.
pub struct TextRenderer {
    pub pipeline: TextPipeline,
    atlas: Atlas,
    font_system: FontSystem,
}

impl TextRenderer {
    /// Creates a new text renderer and initializes fonts.
    pub fn new(device: &Device, format: TextureFormat, scale_factor: f32) -> Self {
        let mut font_system = FontSystem::new();

        let db = font_system.db_mut();
        // The UI always uses the embedded Inter faces, not same-family system
        // installations.
        let system_ids: Vec<_> = db
            .faces()
            .filter(|face| {
                face.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("Inter 18pt"))
            })
            .map(|face| face.id)
            .collect();
        for id in system_ids {
            db.remove_face(id);
        }
        db.load_font_data(include_bytes!("../../../fonts/inter/Inter_18pt-Regular.ttf").into());
        db.load_font_data(include_bytes!("../../../fonts/inter/Inter_18pt-Medium.ttf").into());
        db.load_font_data(include_bytes!("../../../fonts/lucide/lucide.ttf").into());

        // Warm the UI font match and shaper cache once at startup so the first
        // overlay/dialog with UI text does not pay the fallback scan on open.
        let mut prewarm = TextBuffer::new(&mut font_system, Metrics::new(13.0, 15.6));
        prewarm.set_text(" ", &FONT_UI, Shaping::Advanced, None);
        prewarm.shape_until_scroll(&mut font_system, false);
        let mut prewarm_icons = TextBuffer::new(&mut font_system, Metrics::new(15.0, 18.0));
        prewarm_icons.set_text(
            "\u{e167}\u{e16a}\u{e727}\u{e720}",
            &FONT_ICON,
            Shaping::Advanced,
            None,
        );
        prewarm_icons.shape_until_scroll(&mut font_system, false);

        let atlas_size = 2048.min(device.limits().max_texture_dimension_2d);
        let atlas = Atlas::new(device, atlas_size);

        Self {
            pipeline: TextPipeline::new(device, format, &atlas, scale_factor),
            atlas,
            font_system,
        }
    }

    /// Renders text for the given menu.
    pub fn render_menu(&mut self, queue: &Queue, menu: &Menu, scale_factor: f32) {
        self.pipeline.bindings.menu.render(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            menu,
            scale_factor,
        );
    }

    /// Renders text for the tab bar.
    pub fn render_tabs(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        tab_bar: &TabBar,
        uniform: &TabUniform,
        scale_factor: f32,
    ) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.pipeline.bindings.tab.render(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            tab_bar,
            uniform,
            scale_factor,
            theme,
        );
    }

    /// Renders text for terminal panes.
    pub fn render_panes(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        pane_state: &PaneState,
        uniform: &PaneUniform,
    ) {
        self.pipeline.bindings.pane.render(
            ctx,
            queue,
            &mut self.atlas,
            &mut self.font_system,
            pane_state,
            uniform,
        );
    }

    /// Renders Helix badges and jump labels for active panes.
    pub fn render_helix(
        &mut self,
        ctx: &Context,
        queue: &Queue,
        pane_state: &crate::gui::widgets::PaneState,
        floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
    ) {
        self.pipeline.bindings.helix.render(
            ctx,
            queue,
            &mut self.atlas,
            &mut self.font_system,
            pane_state,
            floating_pty,
        );
    }

    /// Renders title text for the floating pane.
    pub fn render_floating_pane(
        &mut self,
        queue: &Queue,
        fp: &mut FloatingPaneRenderer,
        title: Option<&str>,
        scale_factor: f32,
    ) {
        self.pipeline.bindings.pane.render_floating(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            &fp.pipeline.bindings.floating_pane,
            title,
            scale_factor,
        );
    }

    /// Measures the rendered width of one UI-font line (for sizing overlays
    /// like toasts to their text). Mirrors pane-title shaping.
    pub fn measure_text(&mut self, text: &str, font_size: f32) -> f32 {
        let mut buf = TextBuffer::new(
            &mut self.font_system,
            Metrics::new(font_size, font_size * 1.2),
        );
        buf.set_text(text, &FONT_UI, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        buf.layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| glyph.x + glyph.w)
            .fold(0.0f32, f32::max)
    }

    /// Measures the width of every pane title in `pane_state`.
    pub fn measure_pane_title_widths(
        &mut self,
        scale_factor: f32,
        pane_state: &PaneState,
        border_style: PaneBorderStyle,
    ) -> FxHashMap<(NodeId, usize), f32> {
        self.pipeline.bindings.pane.measure_widths(
            &mut self.font_system,
            scale_factor,
            pane_state,
            border_style,
        )
    }

    /// Measures the width of a pane title.
    pub fn measure_pane_title_width(&mut self, scale_factor: f32) -> f32 {
        self.pipeline
            .bindings
            .pane
            .measure_width(&mut self.font_system, scale_factor)
    }

    /// Reconfigures the text pipeline for new screen dimensions.
    pub fn configure(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }
}

impl EventListener for TextRenderer {
    fn on_screen(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.pipeline
            .bindings
            .tab
            .invalidate_cache(ctx.screen.scale_factor);
        self.pipeline
            .bindings
            .pane
            .invalidate_cache(ctx.screen.scale_factor);
        self.pipeline
            .bindings
            .menu
            .invalidate_cache(ctx.screen.scale_factor);
        self.pipeline
            .bindings
            .helix
            .invalidate_cache(ctx.screen.scale_factor);
        self.configure(queue, &ctx.screen);
    }
}
