use crate::gui::{Context, Engine, chrome::ChromeDrawer, text::TextDrawer};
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

            // Pass 1: ChromeUniforms
            pass.draw_chrome(&engine.renderer.chrome.pipeline);

            // Pass 2: Menu Text
            if engine.renderer.text.pipeline.bindings.menu.should_render() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &engine.renderer.text.pipeline.bindings.menu.buffer,
                    engine.renderer.text.pipeline.bindings.menu.count,
                );
            }
        }

        engine.queue.submit(Some(encoder.finish()));
        ctx.window.pre_present_notify();
        frame.present();
    }
}
