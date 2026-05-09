use wgpu::{CurrentSurfaceTexture, Operations, RenderPassColorAttachment, TextureViewDescriptor};

use crate::gui::Renderer;

pub struct RedrawRequestedHandler;

impl RedrawRequestedHandler {
    pub fn handle(renderer: &Renderer) {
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
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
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
            rpass.set_pipeline(&renderer.render_pipeline);
            rpass.set_bind_group(0, &renderer.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        renderer.queue.submit(Some(encoder.finish()));
        frame.present();
    }
}
