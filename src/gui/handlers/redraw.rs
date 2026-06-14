use wgpu::{
    Color, CurrentSurfaceTexture, LoadOp, Operations, RenderPassColorAttachment,
    RenderPassDescriptor, StoreOp, TextureViewDescriptor,
};

use crate::gui::{
    Context,
    render::{
        Engine,
        components::{
            chrome::ChromeDrawer, floating_pane::FloatingPaneDrawer, menu::MenuDrawer,
            pane::PaneDrawer, tab::TabDrawer, term::TermDrawer,
        },
        operators::TabOperator,
    },
    text::TextDrawer,
};

/// Orchestrates the entire redraw process.
pub struct RedrawRequestedHandler;

impl RedrawRequestedHandler {
    /// Executes a full render pass, drawing all UI components.
    pub fn handle(ctx: &Context, engine: &mut Engine) {
        // Drain any clipboard data written by OSC 52 from worker threads
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        for pty in tab_bar.active_ptys() {
            pty.drain_clipboard();
        }

        // Build floating pane PTY render info if the pane is visible.
        let fp_render = {
            let fp = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            if fp.is_visible {
                engine.floating_pane_pty.as_ref().map(|pty| {
                    use crate::gui::widgets::FLOATING_PANE_TOP_BAR_HEIGHT;
                    let padding = ctx.config.pane.padding;
                    let body_x = fp.x;
                    let body_y = fp.y + FLOATING_PANE_TOP_BAR_HEIGHT;
                    let body_w = (fp.width - 2.0 * padding).max(0.0);
                    let body_h =
                        (fp.height - FLOATING_PANE_TOP_BAR_HEIGHT - 2.0 * padding).max(0.0);
                    (
                        pty as &crate::term::pty::PtyHandle,
                        body_x,
                        body_y,
                        body_w,
                        body_h,
                    )
                })
            } else {
                None
            }
        };

        engine
            .renderer
            .render_panes(ctx, &engine.device, &engine.queue, fp_render);

        let frame = match engine.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            },
            st => {
                tracing::debug!(texture = ?st, "failed to get current texture from surface");
                return;
            },
        };
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = engine
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let tabs_bounds = engine.tab_bounds_scissor(ctx);
        let tabs_unpinned_bounds = engine.tab_unpinned_scissor(ctx);
        let pane_instances = engine.renderer.pane.instance_count;

        {
            let term = &engine.renderer.term;
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("term.accum.pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &term.accum_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: term.accum_load_op,
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });

            pass.draw_term_bg(&term.pipeline, 0..term.bg_count as u32);
            pass.draw_term_glyph(&term.pipeline, 0..term.glyph_count as u32);
            pass.draw_term_cursor(&term.pipeline, 0..term.cursor_count as u32);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });

            pass.draw_chrome(&engine.renderer.chrome.pipeline);

            if let Some((x, y, w, h)) = tabs_bounds {
                pass.set_scissor_rect(x, y, w, h);

                let tab_total = engine.renderer.tab.vertices_count();
                let tab_drag_start = engine.renderer.tab.drag_instance_start;
                let tab_unpinned_start = engine.renderer.tab.unpinned_instance_start;
                let title = &engine.renderer.text.pipeline.bindings.tab;
                let title_total = title.count;
                let title_drag_start = title.drag_vertex_start;
                let title_unpinned_start = title.unpinned_vertex_start;

                pass.draw_tab(&engine.renderer.tab.pipeline, 0..tab_unpinned_start);
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &title.buffer,
                    0..title_unpinned_start,
                );

                if let Some((ux, uy, uw, uh)) = tabs_unpinned_bounds {
                    pass.set_scissor_rect(ux, uy, uw, uh);
                }
                pass.draw_tab(
                    &engine.renderer.tab.pipeline,
                    tab_unpinned_start..tab_drag_start,
                );
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &title.buffer,
                    title_unpinned_start..title_drag_start,
                );

                pass.set_scissor_rect(x, y, w, h);
                pass.draw_tab(&engine.renderer.tab.pipeline, tab_drag_start..tab_total);
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &title.buffer,
                    title_drag_start..title_total,
                );

                pass.draw_tab_fade(
                    &engine.renderer.tab.pipeline,
                    0..engine.renderer.tab.fade_vertices_count,
                );

                pass.set_scissor_rect(0, 0, ctx.screen.width, ctx.screen.height);
            }

            let term = &engine.renderer.term;
            if term.composite_count > 0 {
                pass.draw_term_composite(&term.pipeline, 0..term.composite_count as u32);
            }

            pass.draw_pane(&engine.renderer.pane.pipeline, 0..pane_instances);

            let pane_text = &engine.renderer.text.pipeline.bindings.pane;
            if pane_text.should_render() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &pane_text.buffer,
                    0..pane_text.count,
                );
            }

            pass.draw_floating_pane(&engine.renderer.floating_pane.pipeline);

            if pane_text.should_render_floating() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &pane_text.fp_buffer,
                    0..pane_text.fp_count,
                );
            }

            pass.draw_menu(&engine.renderer.menu.pipeline);

            let menu = &engine.renderer.text.pipeline.bindings.menu;
            if menu.should_render() {
                pass.draw_text(&engine.renderer.text.pipeline, &menu.buffer, 0..menu.count);
            }
        }

        engine.queue.submit(Some(encoder.finish()));
        ctx.window.pre_present_notify();
        frame.present();

        // If any cursor has blinking enabled, schedule a redraw after the
        // blink half-period so the cursor toggles even when no other content
        // has changed. The worker thread would not otherwise wake us up.
        if engine.renderer.term.has_blinking_cursor {
            let window = ctx.window.clone();
            // Match BLINK_HALF_PERIOD_MS in term/renderer.rs
            let delay = std::time::Duration::from_millis(600);
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                window.request_redraw();
            });
        }
    }
}
