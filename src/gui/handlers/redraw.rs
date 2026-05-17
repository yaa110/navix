use crate::gui::{Context, Engine, chrome::ChromeDrawer, tab::TabDrawer, text::TextDrawer};
use wgpu::{CurrentSurfaceTexture, Operations, RenderPassColorAttachment, TextureViewDescriptor};

pub struct RedrawRequestedHandler;

impl RedrawRequestedHandler {
    pub fn handle(ctx: &Context, engine: &Engine) {
        let frame = match engine.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            st => {
                tracing::debug!(texture = ?st, "failed to get current texture from surface");
                return;
            }
        };
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = engine
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let tabs_bounds = engine.tabs_bounds_scissor();

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });

            // Pass 1: Chrome
            pass.draw_chrome(&engine.renderer.chrome.pipeline);

            // Pass 2: Tab bar
            if let Some((x, y, w, h)) = tabs_bounds {
                pass.set_scissor_rect(x, y, w, h);

                let tab_total = engine.renderer.tab.vertices_count();
                let tab_drag_start = engine.renderer.tab.drag_instance_start;
                let title = &engine.renderer.text.pipeline.bindings.tab;
                let title_total = title.count;
                let title_drag_start = title.drag_vertex_start;

                pass.draw_tab(&engine.renderer.tab.pipeline, 0..tab_drag_start);
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &title.buffer,
                    0..title_drag_start,
                );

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

            // Pass 3: Menu Text
            if engine.renderer.text.pipeline.bindings.menu.should_render() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &engine.renderer.text.pipeline.bindings.menu.buffer,
                    0..engine.renderer.text.pipeline.bindings.menu.count,
                );
            }
        }

        engine.queue.submit(Some(encoder.finish()));
        ctx.window.pre_present_notify();
        frame.present();
    }
}
