#[cfg(test)]
use std::process;
use std::{
    env, fs, io,
    path::Path,
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use tracing::{debug, info, warn};
use wgpu::{
    BufferDescriptor, BufferUsages, COPY_BYTES_PER_ROW_ALIGNMENT, Color, CommandEncoderDescriptor,
    CurrentSurfaceTexture, Extent3d, LoadOp, MapMode, Operations, Origin3d, PollType,
    RenderPassColorAttachment, RenderPassDescriptor, StoreOp, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureFormat, TextureUsages,
    TextureViewDescriptor,
};

use crate::{
    gui::{
        Context,
        handlers::{self, screenshot::capture_rect},
        render::{
            Engine, ToastAction,
            components::{
                chrome::ChromeDrawer, floating_pane::FloatingPaneDrawer, menu::MenuDrawer,
                pane::PaneDrawer, tab::TabDrawer, term::TermDrawer,
            },
            operators::{MenuOperator, TabOperator},
            toast_error_message, toast_success_message,
        },
        text::TextDrawer,
        widgets::MenuCacheKey,
    },
    term::pty::PtyHandle,
};

/// Orchestrates the entire redraw process.
pub struct RedrawRequestedHandler;

impl RedrawRequestedHandler {
    /// Executes a full render pass, drawing all UI components.
    pub fn handle(ctx: &Context, engine: &mut Engine) {
        // AppKit can reset titlebar button geometry after appearance or title
        // changes; re-center them before drawing each frame.
        ctx.reposition_mac_titlebar_buttons();

        // Dismiss an expired toast before anything draws this frame.
        engine.tick_toast(ctx);

        // Clear loading indicators on pinned tabs whose background history
        // restore has finished, and sync OSC 0/2 shell titles to tabs and panes.
        let renaming_id = engine.tab_rename.as_ref().map(|r| r.tab_id);
        let tab_bar = &mut engine.renderer.chrome.pipeline.bindings.tab_bar;
        let loading_changed = tab_bar.poll_history_loading();
        let (shell_tabs_changed, pane_titles_changed) = tab_bar.sync_shell_titles(renaming_id);
        let tab_animating = tab_bar.tick_animations(Instant::now());
        if loading_changed || shell_tabs_changed || tab_animating {
            engine.renderer.render_tabs(ctx, &engine.queue);
        }
        if tab_animating {
            ctx.window.request_redraw();
        }
        if pane_titles_changed {
            engine
                .renderer
                .render_pane_chrome(ctx, &engine.device, &engine.queue);
        }

        // Keep the OS window title synced with the selected tab's title.
        let selected_title = {
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            tab_bar
                .tabs
                .iter()
                .find(|t| t.id == tab_bar.state.selected)
                .map(|t| t.title.as_str())
                .unwrap_or(env!("CARGO_PKG_NAME"))
        };
        if engine.last_window_title != selected_title {
            let next = selected_title.to_owned();
            ctx.set_window_title(&next);
            engine.last_window_title = next;
        }

        // Apply any OSC 22 mouse cursor shape changes immediately without
        // waiting for the next pointer-move event.
        handlers::sync_pane_pointer_cursor(ctx, engine);

        // Sync floating pane OSC 0/2 shell title into the floating pane top bar.
        if let Some(ref fp_pty) = engine.floating_pane_pty {
            let (title_gen, title) = {
                let sb = fp_pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                let g = sb.title_gen.load(Ordering::Acquire);
                if g != engine.last_floating_title_gen {
                    let t = sb.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    (Some(g), if t.is_empty() { None } else { Some(t) })
                } else {
                    (None, None)
                }
            };
            if let Some(g) = title_gen {
                engine.last_floating_title_gen = g;
                engine
                    .renderer
                    .set_floating_pane_title(ctx, &engine.queue, title, g);
            }
        }

        // Drive blinking cursor while in-place tab renaming is active.
        if engine.tab_rename.is_some() {
            engine.tab_rename_tick(ctx);
        }

        // Advance any active smooth mouse-wheel scroll animations.
        // Collect the active PTYs once and reuse for both smooth-scroll ticks
        // and clipboard drains.
        let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
        let active: Vec<_> = tab_bar.active_ptys();
        let mut smooth_scrolling = false;
        for pty in &active {
            let previous_viewport = (pty.helix.borrow().is_some()
                && pty.scroll_target.get().is_some())
            .then(|| handlers::HelixController::scroll_viewport_start(pty));
            if pty.tick_smooth_scroll() {
                smooth_scrolling = true;
            }
            if let Some(previous_viewport) = previous_viewport {
                handlers::HelixController::sync_cursor_after_scroll(pty, previous_viewport);
            }
            pty.drain_clipboard();
        }
        if let Some(ref fp_pty) = engine.floating_pane_pty {
            let previous_viewport = (fp_pty.helix.borrow().is_some()
                && fp_pty.scroll_target.get().is_some())
            .then(|| handlers::HelixController::scroll_viewport_start(fp_pty));
            if fp_pty.tick_smooth_scroll() {
                smooth_scrolling = true;
            }
            if let Some(previous_viewport) = previous_viewport {
                handlers::HelixController::sync_cursor_after_scroll(fp_pty, previous_viewport);
            }
            fp_pty.drain_clipboard();
        }
        drop(active);
        if smooth_scrolling {
            // Pace directly to display VSync/ProMotion without spawning OS threads.
            ctx.window.request_redraw();
        }

        let (helix_exited, hide_helix_menu) = handlers::HelixController::sync_live_output(engine);
        if helix_exited {
            let hide_menu = hide_helix_menu && {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible
                    && !matches!(
                        menu.cache_key,
                        MenuCacheKey::Toast
                            | MenuCacheKey::CloseConfirm
                            | MenuCacheKey::CaptureDialog
                    )
            };
            if hide_menu {
                engine.renderer.menu.pipeline.bindings.menu.hide();
                engine.renderer.render_menu(ctx, &engine.queue);
            }
            ctx.window.request_redraw();
        }

        // Blink the search dialog input caret smoothly via WaitUntil.
        {
            const SEARCH_BLINK_MS: u128 = 530;
            let search_open = {
                let menu = &engine.renderer.menu.pipeline.bindings.menu;
                menu.is_visible
                    && matches!(
                        menu.cache_key,
                        MenuCacheKey::Search | MenuCacheKey::Shortcuts
                    )
            };
            if search_open {
                let elapsed = engine.search_cursor_epoch.elapsed().as_millis();
                let visible = (elapsed / SEARCH_BLINK_MS).is_multiple_of(2);
                let changed = {
                    let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
                    if menu.cursor_visible != visible {
                        menu.cursor_visible = visible;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    engine.menu_render(ctx);
                }
                let rem = (SEARCH_BLINK_MS - (elapsed % SEARCH_BLINK_MS)).max(16) as u64;
                engine.schedule_redraw_at(Instant::now() + Duration::from_millis(rem));
            }
        }

        // Continue auto-scrolling while a selection drag is held at an edge.
        if handlers::selection_autoscroll_tick(ctx, engine) {
            engine.schedule_redraw_at(Instant::now() + Duration::from_millis(16));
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
                    let body_x = fp.x;
                    let body_y = fp.y + FLOATING_PANE_TOP_BAR_HEIGHT;
                    let body_w = fp.width.max(0.0);
                    let body_h = (fp.height - FLOATING_PANE_TOP_BAR_HEIGHT).max(0.0);
                    (pty as &PtyHandle, body_x, body_y, body_w, body_h)
                })
            } else {
                None
            }
        };

        engine
            .renderer
            .render_panes(ctx, &engine.device, &engine.queue, fp_render);

        let (frame, suboptimal) = match engine.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) => (frame, false),
            CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Outdated => {
                if engine.config.width > 0 && engine.config.height > 0 {
                    engine.surface.configure(&engine.device, &engine.config);
                    ctx.window.request_redraw();
                }
                return;
            },
            st => {
                debug!(texture = ?st, "failed to get current texture from surface");
                return;
            },
        };
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = engine
            .device
            .create_command_encoder(&CommandEncoderDescriptor::default());
        let tabs_bounds = engine.tab_bounds_scissor(ctx);
        let tabs_unpinned_bounds = engine.tab_unpinned_scissor(ctx);
        let pane_instances = engine.renderer.pane.instance_count;

        {
            let term = &engine.renderer.term;
            // Perform any GPU VRAM-to-VRAM scroll blits before painting newly
            // revealed rows over the accumulation texture.
            if !term.scroll_blits.is_empty()
                && let Some(ref scratch) = term.scroll_scratch
            {
                for blit in &term.scroll_blits {
                    let extent = Extent3d {
                        width: blit.width,
                        height: blit.height,
                        depth_or_array_layers: 1,
                    };
                    encoder.copy_texture_to_texture(
                        TexelCopyTextureInfo {
                            texture: &term.accum_texture,
                            mip_level: 0,
                            origin: Origin3d {
                                x: blit.x,
                                y: blit.src_y,
                                z: 0,
                            },
                            aspect: TextureAspect::All,
                        },
                        TexelCopyTextureInfo {
                            texture: scratch,
                            mip_level: 0,
                            origin: Origin3d::ZERO,
                            aspect: TextureAspect::All,
                        },
                        extent,
                    );
                    encoder.copy_texture_to_texture(
                        TexelCopyTextureInfo {
                            texture: scratch,
                            mip_level: 0,
                            origin: Origin3d::ZERO,
                            aspect: TextureAspect::All,
                        },
                        TexelCopyTextureInfo {
                            texture: &term.accum_texture,
                            mip_level: 0,
                            origin: Origin3d {
                                x: blit.x,
                                y: blit.dst_y,
                                z: 0,
                            },
                            aspect: TextureAspect::All,
                        },
                        extent,
                    );
                }
            }
            let needs_accum_pass = !matches!(term.accum_load_op, LoadOp::Load)
                || term.bg_count > 0
                || term.glyph_count > 0;
            if needs_accum_pass {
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

                // Draw tiled panes (bg + glyphs) first, then the floating pane
                // (opaque bg + glyphs) on top so tiled glyphs never bleed
                // through the floating pane body.
                let tiled_bg_end = term.fp_bg_start.min(term.bg_count) as u32;
                let tiled_glyph_end = term.fp_glyph_start.min(term.glyph_count) as u32;
                if tiled_bg_end > 0 {
                    pass.draw_term_bg(&term.pipeline, 0..tiled_bg_end);
                }
                if tiled_glyph_end > 0 {
                    pass.draw_term_glyph(&term.pipeline, 0..tiled_glyph_end);
                }
                let total_bg = term.bg_count as u32;
                let total_glyph = term.glyph_count as u32;
                if tiled_bg_end < total_bg {
                    pass.draw_term_bg(&term.pipeline, tiled_bg_end..total_bg);
                }
                if tiled_glyph_end < total_glyph {
                    pass.draw_term_glyph(&term.pipeline, tiled_glyph_end..total_glyph);
                }
            }
            engine.renderer.term.mark_accum_drawn();
        }

        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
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
            let tiled_comp_end = term.fp_composite_start.min(term.composite_count) as u32;
            let total_comp = term.composite_count as u32;
            let tiled_cursor_end = term.fp_cursor_start.min(term.cursor_count) as u32;
            let total_cursor = term.cursor_count as u32;
            if tiled_comp_end > 0 {
                pass.draw_term_composite(&term.pipeline, 0..tiled_comp_end);
            }
            if !term.kitty_draws.is_empty() {
                pass.draw_term_images(&term.pipeline, &term.kitty_draws, false);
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

            // Draw tiled pane cursors & progress bars *below* the floating pane
            // so cursors from background panes (e.g. Helix) never bleed on top
            // of the opaque floating pane.
            if tiled_cursor_end > 0 {
                pass.draw_term_cursor(&term.pipeline, 0..tiled_cursor_end);
            }

            let helix_text = &engine.renderer.text.pipeline.bindings.helix;
            if helix_text.should_render() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &helix_text.buffer,
                    0..helix_text.count,
                );
            }

            // Draw the horizontal tab bar scrollbar overlay above terminal panes
            // so it is never occluded by pane backgrounds.
            pass.draw_chrome_scrollbar(&engine.renderer.chrome.pipeline);

            // Composite the floating pane body *above* tiled panes, tiled
            // cursors, and tiled pane borders, then draw its chrome/top bar.
            if tiled_comp_end < total_comp {
                pass.draw_term_composite(&term.pipeline, tiled_comp_end..total_comp);
            }
            if !term.kitty_draws.is_empty() {
                pass.draw_term_images(&term.pipeline, &term.kitty_draws, true);
            }

            pass.draw_floating_pane(&engine.renderer.floating_pane.pipeline);

            if pane_text.should_render_floating() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &pane_text.fp_buffer,
                    0..pane_text.fp_count,
                );
            }

            // Floating pane cursor & progress bar overlay drawn on top of the
            // floating pane body.
            if tiled_cursor_end < total_cursor {
                pass.draw_term_cursor(&term.pipeline, tiled_cursor_end..total_cursor);
            }

            if helix_text.should_render_floating() {
                pass.draw_text(
                    &engine.renderer.text.pipeline,
                    &helix_text.fp_buffer,
                    0..helix_text.fp_count,
                );
            }

            pass.draw_menu(&engine.renderer.menu.pipeline);

            let menu = &engine.renderer.text.pipeline.bindings.menu;
            if menu.should_render() {
                pass.draw_text(&engine.renderer.text.pipeline, &menu.buffer, 0..menu.count);
            }

            pass.set_scissor_rect(0, 0, ctx.screen.width, ctx.screen.height);
            pass.draw_quick_border(&engine.renderer.chrome.pipeline);
        }

        let screenshot = engine.pending_screenshot.take();
        if let Some(request) = screenshot {
            // Capture from the composed surface (tab scope includes pane chrome
            // and the floating window); fall back to the accumulation texture on
            // adapters without surface COPY_SRC support.
            let (src_texture, full_w, full_h, format) =
                if engine.config.usage.contains(TextureUsages::COPY_SRC) {
                    let t = frame.texture.clone();
                    let (w, h) = (t.width(), t.height());
                    let f = t.format();
                    (t, w, h, f)
                } else {
                    let t = engine.renderer.term.accum_texture.clone();
                    let (w, h) = (t.width(), t.height());
                    let f = t.format();
                    (t, w, h, f)
                };
            let scale = ctx.screen.scale_factor;
            let crop = capture_rect(ctx, engine, request.scope).and_then(|rect| {
                let x0 = (rect[0] * scale).round().clamp(0.0, full_w as f32) as u32;
                let y0 = (rect[1] * scale).round().clamp(0.0, full_h as f32) as u32;
                let x1 = ((rect[0] + rect[2]) * scale)
                    .round()
                    .clamp(0.0, full_w as f32) as u32;
                let y1 = ((rect[1] + rect[3]) * scale)
                    .round()
                    .clamp(0.0, full_h as f32) as u32;
                let width = x1.saturating_sub(x0);
                let height = y1.saturating_sub(y0);
                (width > 0 && height > 0).then_some((x0, y0, width, height))
            });
            let bg = &ctx.active_theme().surface.primary.background;
            let bg_rgb = [
                (bg.red * 255.0).round().clamp(0.0, 255.0) as u8,
                (bg.green * 255.0).round().clamp(0.0, 255.0) as u8,
                (bg.blue * 255.0).round().clamp(0.0, 255.0) as u8,
            ];

            if let Some((crop_x, crop_y, width, height)) = crop {
                let bytes_per_pixel = 4u32;
                let unpadded_bytes_per_row = bytes_per_pixel * width;
                let align = COPY_BYTES_PER_ROW_ALIGNMENT;
                let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
                let buffer_size = (padded_bytes_per_row * height) as u64;
                let buffer = engine.device.create_buffer(&BufferDescriptor {
                    label: Some("navix_screenshot_readback"),
                    size: buffer_size,
                    usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
                encoder.copy_texture_to_buffer(
                    TexelCopyTextureInfo {
                        texture: &src_texture,
                        mip_level: 0,
                        origin: Origin3d {
                            x: crop_x,
                            y: crop_y,
                            z: 0,
                        },
                        aspect: TextureAspect::All,
                    },
                    TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(padded_bytes_per_row),
                            rows_per_image: Some(height),
                        },
                    },
                    Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                );
                engine.queue.submit(Some(encoder.finish()));
                let slice = buffer.slice(..);
                let (tx, rx) = mpsc::channel();
                slice.map_async(MapMode::Read, move |res| {
                    let _ = tx.send(res);
                });
                let _ = engine.device.poll(PollType::wait_indefinitely());
                if rx.recv().ok().and_then(|r| r.ok()).is_some()
                    && let Ok(data) = slice.get_mapped_range()
                {
                    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
                    let is_bgra = matches!(
                        format,
                        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb
                    );
                    for row in 0..height as usize {
                        let start = row * padded_bytes_per_row as usize;
                        let row_data = &data[start..start + unpadded_bytes_per_row as usize];
                        for px in row_data.as_chunks::<4>().0 {
                            let (r, g, b) = if is_bgra {
                                (px[2], px[1], px[0])
                            } else {
                                (px[0], px[1], px[2])
                            };
                            let a = px[3] as u32;
                            if a == 255 {
                                rgb.extend_from_slice(&[r, g, b]);
                            } else {
                                // Premultiplied over the theme background.
                                let inv = 255 - a;
                                let blend = |c: u8, bg: u8| {
                                    (c as u32 + bg as u32 * inv / 255).min(255) as u8
                                };
                                rgb.extend_from_slice(&[
                                    blend(r, bg_rgb[0]),
                                    blend(g, bg_rgb[1]),
                                    blend(b, bg_rgb[2]),
                                ]);
                            }
                        }
                    }
                    drop(data);
                    buffer.unmap();
                    match write_png_rgb(&request.path, width, height, &rgb) {
                        Ok(()) => {
                            info!(path = ?request.path, "screenshot saved");
                            engine.show_toast(
                                ctx,
                                toast_success_message(&request.path),
                                Some(ToastAction::OpenPath(request.path)),
                            );
                        },
                        Err(err) => {
                            warn!(error = %err, path = ?request.path, "screenshot save failed");
                            engine.show_toast(ctx, toast_error_message(), None);
                        },
                    }
                } else {
                    buffer.unmap();
                    warn!(path = ?request.path, "screenshot: map_async failed");
                    engine.show_toast(ctx, toast_error_message(), None);
                }
            } else {
                // Degenerate (zero-area) capture counts as a failure.
                engine.queue.submit(Some(encoder.finish()));
                engine.show_toast(ctx, toast_error_message(), None);
            }
            ctx.window.pre_present_notify();
            engine.queue.present(frame);
        } else {
            engine.queue.submit(Some(encoder.finish()));
            ctx.window.pre_present_notify();
            engine.queue.present(frame);
        }

        if suboptimal && engine.config.width > 0 && engine.config.height > 0 {
            engine.surface.configure(&engine.device, &engine.config);
        }

        // Schedule an immediate follow-up redraw if any row read contended with
        // concurrent PTY writes or an indeterminate progress bar is animating;
        // otherwise schedule phase-locked cursor blink wakeups via WaitUntil.
        if engine.renderer.term.needs_retry_redraw || engine.renderer.term.has_progress_animation {
            ctx.window.request_redraw();
        } else if engine.renderer.term.has_blinking_cursor {
            engine.schedule_redraw_at(Instant::now() + engine.renderer.term.next_blink_delay());
        }
    }
}

/// Write a 24-bit RGB PNG. Uses stored (uncompressed) deflate blocks so we do
/// not need an extra compression dependency for the occasional screenshot.
fn write_png_rgb(path: &Path, width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
    let row_bytes = width as usize * 3;
    if rgb.len() < row_bytes * height as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "pixel buffer is too small",
        ));
    }

    let mut out = Vec::with_capacity(rgb.len() + 1024);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit, truecolour, deflate, no filter, no interlace
    png_chunk(&mut out, b"IHDR", &ihdr);

    // Filter byte 0 in front of every scanline.
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for row in 0..height as usize {
        raw.push(0);
        let start = row * row_bytes;
        raw.extend_from_slice(&rgb[start..start + row_bytes]);
    }

    // zlib stream (CMF=0x78, FLG=0x01) with stored deflate blocks.
    let mut zlib = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut pos = 0usize;
    while pos < raw.len() {
        let len = (raw.len() - pos).min(65535);
        let is_last = pos + len >= raw.len();
        zlib.push(if is_last { 1 } else { 0 });
        let n = len as u16;
        zlib.extend_from_slice(&n.to_le_bytes());
        zlib.extend_from_slice(&(!n).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + len]);
        pos += len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    png_chunk(&mut out, b"IDAT", &zlib);
    png_chunk(&mut out, b"IEND", &[]);

    fs::write(path, out)
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_writer_emits_valid_chunks() {
        let path = env::temp_dir().join(format!("navix-png-test-{}.png", process::id()));
        let rgb = [255u8, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        write_png_rgb(&path, 2, 2, &rgb).unwrap();
        let data = fs::read(&path).unwrap();
        let _ = fs::remove_file(&path);

        assert_eq!(
            &data[..8],
            &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]
        );

        // Walk chunks and verify every CRC.
        let mut pos = 8usize;
        let mut saw_ihdr = false;
        let mut saw_iend = false;
        while pos + 12 <= data.len() {
            let len = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &data[pos + 4..pos + 8];
            let body_end = pos + 8 + len;
            let crc_expected = u32::from_be_bytes(data[body_end..body_end + 4].try_into().unwrap());
            let crc_actual = crc32(&data[pos + 4..body_end]);
            assert_eq!(crc_expected, crc_actual, "bad CRC for chunk");
            saw_ihdr |= kind == b"IHDR";
            saw_iend |= kind == b"IEND";
            pos = body_end + 4;
        }
        assert!(saw_ihdr && saw_iend, "missing required chunks");
        assert_eq!(pos, data.len(), "trailing data");
    }
}
