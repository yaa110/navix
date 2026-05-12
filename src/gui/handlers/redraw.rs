use crate::gui::{Context, Renderer, text::TextDrawer};
use wgpu::{CurrentSurfaceTexture, Operations, RenderPassColorAttachment, TextureViewDescriptor};

pub struct RedrawRequestedHandler;

impl RedrawRequestedHandler {
    pub fn handle(ctx: &Context, renderer: &Renderer) {
        let frame = match renderer.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            st => {
                tracing::debug!(texture = ?st, "failed to get current texture from surface");
                return;
            }
        };
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = renderer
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

            // Pass 1: Chrome
            pass.set_pipeline(&renderer.render_pipeline);
            pass.set_bind_group(0, &renderer.bind_group, &[]);
            pass.draw(0..3, 0..1);

            // Pass 2: Menu Text
            if renderer.text.menu_vertex.count > 0 {
                pass.draw_text(
                    &renderer.text.pipeline,
                    &renderer.text.menu_vertex.buffer,
                    renderer.text.menu_vertex.count,
                );
            }
        }

        renderer.queue.submit(Some(encoder.finish()));
        ctx.window.pre_present_notify();
        frame.present();
    }
}
