use navix_bsp_tree::NodeId;
use rustc_hash::FxHashMap;
use wgpu::{Device, Queue, TextureFormat};

use crate::{
    gui::{
        Context, Screen,
        render::{
            EventListener,
            components::pane::{PanePipeline, PaneVertex},
        },
        widgets::{
            BROADCAST_ICON_PADDING, BROADCAST_ICON_SIZE, PANE_BORDER_RADIUS, PANE_BORDER_THICKNESS,
            PANE_OUTER_GAP, PANE_STACK_OFFSET, PANE_TITLE_GAP_PADDING, PaneState,
        },
    },
    manifest::{PaneBorderStyle, Theme, Tint},
};

/// Specialized renderer for terminal panes.
pub struct PaneRenderer {
    pub pipeline: PanePipeline,
    pub instance_count: u32,
}

impl PaneRenderer {
    /// Creates a new pane renderer.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: PanePipeline::new(ctx, device, format),
            instance_count: 0,
        }
    }

    /// Updates appearance-specific properties (colors) and re-syncs the buffer.
    pub fn update_appearance(
        &mut self,
        queue: &Queue,
        theme: &Theme,
        focused_color: &Tint,
        is_dark: bool,
    ) {
        self.pipeline
            .bindings
            .update_appearance(theme, focused_color, is_dark);
        self.update_pane(queue);
    }

    /// Updates the border style and re-syncs the buffer.
    pub fn update_border_style(&mut self, queue: &Queue, style: PaneBorderStyle) {
        self.pipeline.bindings.set_border_style(style);
        self.update_pane(queue);
    }

    /// Updates screen dimensions and re-syncs the pipeline buffer.
    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }

    /// Synchronizes the pane uniform buffer with the CPU state.
    pub fn update_pane(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.pane,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.pane]),
        );
    }

    /// Generates instance data for all visible panes and uploads it to the GPU.
    pub fn render(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
        title_widths: &FxHashMap<(NodeId, usize), f32>,
    ) {
        let border = self.pipeline.bindings.border;

        if pane_state.zoomed.is_some() {
            self.instance_count = 0;
            return;
        }

        let broadcast_active = pane_state.broadcast;

        if matches!(border, PaneBorderStyle::Borderless) {
            if !broadcast_active {
                self.instance_count = 0;
                return;
            }
            self.instance_count = 0;
        }

        let total_panes = pane_state.total_panes();
        if total_panes < 2 && !matches!(border, PaneBorderStyle::Borderless) {
            self.instance_count = 0;
            return;
        }

        let decorations = ctx.config.window.decorations_state();
        let content_left = PaneState::left(decorations.toolbar, ctx.config.tab.position);
        let content_top = PaneState::top(
            decorations.toolbar,
            decorations.custom_buttons,
            ctx.config.tab.position,
        );
        let content_right = ctx.screen.logical_width()
            - PaneState::right_inset(decorations.toolbar, ctx.config.tab.position);
        let content_bottom = ctx.screen.logical_height()
            - PaneState::bottom_inset(decorations.toolbar, ctx.config.tab.position);
        let outer_gap = PANE_OUTER_GAP;

        let thickness = (PANE_BORDER_THICKNESS * ctx.screen.scale_factor).max(1.0);
        let half_th_physical = thickness * 0.5;
        let half_th_logical = half_th_physical / ctx.screen.scale_factor;
        let mut focused_rect_physical = [0.0; 4];
        if let Some(focused_stack) = pane_state.stacks.get(&pane_state.focused) {
            let rect = focused_stack.bounds;
            let is_left_edge = (rect.x - content_left).abs() < 1.0;
            let is_top_edge = (rect.y - content_top).abs() < 1.0;
            let is_right_edge = (rect.x + rect.w - content_right).abs() < 1.0;
            let is_bottom_edge = (rect.y + rect.h - content_bottom).abs() < 1.0;

            let exp_left = if is_left_edge { 0.0 } else { half_th_logical };
            let exp_top = if is_top_edge { 0.0 } else { half_th_logical };
            let exp_right = if is_right_edge { 0.0 } else { half_th_logical };
            let exp_bottom = if is_bottom_edge { 0.0 } else { half_th_logical };

            focused_rect_physical = [
                (rect.x - exp_left) * ctx.screen.scale_factor,
                (rect.y - exp_top) * ctx.screen.scale_factor,
                (rect.w + exp_left + exp_right) * ctx.screen.scale_factor,
                (rect.h + exp_top + exp_bottom) * ctx.screen.scale_factor,
            ];
        }
        if self.pipeline.bindings.pane.focused_rect != focused_rect_physical {
            self.pipeline.bindings.pane.focused_rect = focused_rect_physical;
            self.update_pane(queue);
        }

        self.pipeline
            .buffers
            .ensure_capacity(device, (total_panes * 10 + 100) as u32);

        let vertices = &mut self.pipeline.bindings.vertices;
        vertices.clear();

        let gap_x_physical = (PANE_BORDER_THICKNESS + 8.0) * ctx.screen.scale_factor;
        let gap_pad_physical = 2.0 * PANE_TITLE_GAP_PADDING * ctx.screen.scale_factor;
        let stack_offset = PANE_STACK_OFFSET;

        let bcast_icon_w = (BROADCAST_ICON_SIZE + BROADCAST_ICON_PADDING) * ctx.screen.scale_factor;
        let bcast_icon_off = [0.0f32; 2];

        let screen_w = ctx.screen.logical_width();
        let screen_h = ctx.screen.logical_height();

        let mut focused_vertices = Vec::with_capacity(10);

        for (node_id, stack) in &pane_state.stacks {
            let rect = stack.bounds;

            if rect.x + rect.w < 0.0
                || rect.x > screen_w
                || rect.y + rect.h < 0.0
                || rect.y > screen_h
            {
                continue;
            }

            let is_focused = pane_state.focused == *node_id;
            let num_panes = stack.panes.len();
            let active_idx = stack.active;

            let is_left_edge = (rect.x - content_left).abs() < 1.0;
            let is_top_edge = (rect.y - content_top).abs() < 1.0;
            let is_right_edge = (rect.x + rect.w - content_right).abs() < 1.0;
            let is_bottom_edge = (rect.y + rect.h - content_bottom).abs() < 1.0;

            match border {
                PaneBorderStyle::Frame | PaneBorderStyle::Outline => {
                    let gap = outer_gap;
                    let left = if is_left_edge { gap } else { gap * 0.5 };
                    let top_inset = if is_top_edge { gap } else { gap * 0.5 };
                    let right = if is_right_edge { gap } else { gap * 0.5 };
                    let bottom = if is_bottom_edge { gap } else { gap * 0.5 };

                    let box_x = rect.x + left;
                    let box_y = rect.y + top_inset;
                    let box_w = (rect.w - left - right).max(0.0);
                    let box_h = (rect.h - top_inset - bottom).max(0.0);

                    if box_w <= 0.0 || box_h <= 0.0 {
                        continue;
                    }

                    let title_gap_w = |idx: usize| -> f32 {
                        let w = title_widths.get(&(*node_id, idx)).copied().unwrap_or(0.0);
                        let max_w =
                            (box_w * ctx.screen.scale_factor - gap_x_physical * 2.0).max(0.0);
                        (w + gap_pad_physical).min(max_w)
                    };

                    let target_vertices: &mut Vec<_> = if is_focused {
                        &mut focused_vertices
                    } else {
                        vertices
                    };

                    let outer_gap_x = if matches!(border, PaneBorderStyle::Outline) || num_panes > 1
                    {
                        0.0
                    } else {
                        gap_x_physical
                    };
                    let outer_gap_w = if matches!(border, PaneBorderStyle::Outline) || num_panes > 1
                    {
                        0.0
                    } else {
                        title_gap_w(0)
                    };

                    let border_radius = self.pipeline.bindings.pane.border_radius;
                    let bcast_main_x = if broadcast_active {
                        let icon_x_in_rect = (rect.x + rect.w) * ctx.screen.scale_factor
                            - BROADCAST_ICON_SIZE * ctx.screen.scale_factor
                            - BROADCAST_ICON_PADDING * ctx.screen.scale_factor
                            - 2.0 * border_radius * ctx.screen.scale_factor;
                        let icon_x_in_box = icon_x_in_rect - box_x * ctx.screen.scale_factor;
                        (icon_x_in_box - BROADCAST_ICON_PADDING * 0.5 * ctx.screen.scale_factor)
                            .max(0.0)
                    } else {
                        0.0
                    };

                    target_vertices.push(PaneVertex {
                        origin: [
                            box_x * ctx.screen.scale_factor,
                            box_y * ctx.screen.scale_factor,
                        ],
                        size: [
                            box_w * ctx.screen.scale_factor,
                            box_h * ctx.screen.scale_factor,
                        ],
                        state: [is_focused.into(), 1.0, 1.0, 1.0],
                        edges: [1.0, 1.0],
                        title_gap: [outer_gap_x, outer_gap_w],
                        broadcast_icon: if broadcast_active {
                            [bcast_main_x, bcast_icon_w]
                        } else {
                            bcast_icon_off
                        },
                        _padding: [0.0; 2],
                    });

                    if num_panes > 1 {
                        // Draw horizontal dividers only between stacked panes (not
                        // between the active pane's title and its content).
                        for i in 1..=active_idx {
                            let splitter_y = box_y + i as f32 * stack_offset;
                            target_vertices.push(PaneVertex {
                                origin: [
                                    box_x * ctx.screen.scale_factor,
                                    splitter_y * ctx.screen.scale_factor,
                                ],
                                size: [
                                    box_w * ctx.screen.scale_factor,
                                    stack_offset * ctx.screen.scale_factor,
                                ],
                                state: [is_focused.into(), 1.0, 1.0, 1.0],
                                edges: [1.0, 2.0],
                                title_gap: [0.0, 0.0],
                                broadcast_icon: bcast_icon_off,
                                _padding: [0.0; 2],
                            });
                        }
                        for i in (active_idx + 1)..num_panes {
                            let splitter_y = box_y + box_h - (num_panes - i) as f32 * stack_offset;
                            target_vertices.push(PaneVertex {
                                origin: [
                                    box_x * ctx.screen.scale_factor,
                                    splitter_y * ctx.screen.scale_factor,
                                ],
                                size: [
                                    box_w * ctx.screen.scale_factor,
                                    stack_offset * ctx.screen.scale_factor,
                                ],
                                state: [is_focused.into(), 1.0, 1.0, 1.0],
                                edges: [1.0, 2.0],
                                title_gap: [0.0, 0.0],
                                broadcast_icon: bcast_icon_off,
                                _padding: [0.0; 2],
                            });
                        }
                    }
                },
                PaneBorderStyle::Compact => {
                    let exp_left = if is_left_edge { 0.0 } else { half_th_logical };
                    let exp_top = if is_top_edge { 0.0 } else { half_th_logical };
                    let exp_right = if is_right_edge { 0.0 } else { half_th_logical };
                    let exp_bottom = if is_bottom_edge { 0.0 } else { half_th_logical };

                    let box_x = rect.x - exp_left;
                    let box_y = rect.y - exp_top;
                    let box_w = rect.w + exp_left + exp_right;
                    let box_h = rect.h + exp_top + exp_bottom;

                    let draw_left = !is_left_edge;
                    let draw_top = !is_top_edge;
                    let draw_right = !is_right_edge && is_focused;
                    let draw_bottom = !is_bottom_edge && is_focused;

                    let pushing: &mut Vec<_> = if is_focused {
                        &mut focused_vertices
                    } else {
                        vertices
                    };

                    let bcast_main_x = if broadcast_active {
                        let icon_x_in_rect = (rect.x + rect.w) * ctx.screen.scale_factor
                            - BROADCAST_ICON_SIZE * ctx.screen.scale_factor
                            - BROADCAST_ICON_PADDING * ctx.screen.scale_factor;
                        let icon_x_in_box = icon_x_in_rect - box_x * ctx.screen.scale_factor;
                        (icon_x_in_box - BROADCAST_ICON_PADDING * 0.5 * ctx.screen.scale_factor)
                            .max(0.0)
                    } else {
                        0.0
                    };

                    pushing.push(PaneVertex {
                        origin: [
                            box_x * ctx.screen.scale_factor,
                            box_y * ctx.screen.scale_factor,
                        ],
                        size: [
                            box_w * ctx.screen.scale_factor,
                            box_h * ctx.screen.scale_factor,
                        ],
                        state: [
                            is_focused.into(),
                            draw_left.into(),
                            draw_top.into(),
                            draw_right.into(),
                        ],
                        edges: [draw_bottom.into(), 1.0],
                        title_gap: [0.0, 0.0],
                        broadcast_icon: if broadcast_active {
                            [bcast_main_x, bcast_icon_w]
                        } else {
                            bcast_icon_off
                        },
                        _padding: [0.0; 2],
                    });

                    if num_panes > 1 {
                        // Draw crisp horizontal dividers only between stacked panes
                        // (not between the active pane's title and its content).
                        for i in 1..=active_idx {
                            let splitter_y = box_y + i as f32 * stack_offset;
                            pushing.push(PaneVertex {
                                origin: [
                                    box_x * ctx.screen.scale_factor,
                                    splitter_y * ctx.screen.scale_factor,
                                ],
                                size: [
                                    box_w * ctx.screen.scale_factor,
                                    stack_offset * ctx.screen.scale_factor,
                                ],
                                state: [is_focused.into(), 0.0, 1.0, 0.0],
                                edges: [0.0, 2.0],
                                title_gap: [0.0, 0.0],
                                broadcast_icon: bcast_icon_off,
                                _padding: [0.0; 2],
                            });
                        }
                        for i in (active_idx + 1)..num_panes {
                            let splitter_y = box_y + box_h - (num_panes - i) as f32 * stack_offset;
                            pushing.push(PaneVertex {
                                origin: [
                                    box_x * ctx.screen.scale_factor,
                                    splitter_y * ctx.screen.scale_factor,
                                ],
                                size: [
                                    box_w * ctx.screen.scale_factor,
                                    stack_offset * ctx.screen.scale_factor,
                                ],
                                state: [is_focused.into(), 0.0, 1.0, 0.0],
                                edges: [0.0, 2.0],
                                title_gap: [0.0, 0.0],
                                broadcast_icon: bcast_icon_off,
                                _padding: [0.0; 2],
                            });
                        }
                    }
                },
                PaneBorderStyle::Borderless => {
                    if !broadcast_active {
                        continue;
                    }
                    let icon_x_in_rect = (rect.x + rect.w) * ctx.screen.scale_factor
                        - BROADCAST_ICON_SIZE * ctx.screen.scale_factor
                        - BROADCAST_ICON_PADDING * ctx.screen.scale_factor;
                    let icon_x_in_box = icon_x_in_rect - rect.x * ctx.screen.scale_factor;
                    let bcast_main_x = (icon_x_in_box
                        - BROADCAST_ICON_PADDING * 0.5 * ctx.screen.scale_factor)
                        .max(0.0);

                    vertices.push(PaneVertex {
                        origin: [
                            rect.x * ctx.screen.scale_factor,
                            rect.y * ctx.screen.scale_factor,
                        ],
                        size: [
                            rect.w * ctx.screen.scale_factor,
                            rect.h * ctx.screen.scale_factor,
                        ],
                        state: [0.0, 0.0, 0.0, 0.0],
                        edges: [0.0, 1.0],
                        title_gap: [0.0, 0.0],
                        broadcast_icon: [bcast_main_x, bcast_icon_w],
                        _padding: [0.0; 2],
                    });
                },
            }
        }

        vertices.extend(focused_vertices);

        self.instance_count = vertices.len() as u32;

        if !vertices.is_empty() {
            queue.write_buffer(
                &self.pipeline.buffers.vertices,
                0,
                bytemuck::cast_slice(vertices),
            );
        }
    }
}

impl EventListener for PaneRenderer {
    fn on_config(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.pipeline.bindings.pane.inner_padding = ctx.config.pane.padding;
        self.pipeline.bindings.pane.border_radius = if ctx.profile.square_corners {
            0.0
        } else {
            PANE_BORDER_RADIUS
        };
        self.update_appearance(queue, theme, &ctx.config.pane.focused_color, ctx.is_dark);
        self.update_border_style(queue, ctx.config.pane.border);
    }

    fn on_appearance(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.pipeline.bindings.pane.border_radius = if ctx.profile.square_corners {
            0.0
        } else {
            PANE_BORDER_RADIUS
        };
        self.update_appearance(queue, theme, &ctx.config.pane.focused_color, ctx.is_dark);
    }

    fn on_screen(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);
    }
}
