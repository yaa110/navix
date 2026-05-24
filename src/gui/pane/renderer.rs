use crate::gui::pane::PaneVertex;
use crate::gui::widgets::{
    BROADCAST_ICON_PADDING, BROADCAST_ICON_SIZE, PANE_BORDER_RADIUS, PANE_BORDER_THICKNESS,
    PANE_OUTER_GAP, PANE_STACK_OFFSET, PANE_TITLE_GAP_PADDING,
};
use crate::{
    gui::{Context, Screen, pane::PanePipeline, widgets::PaneState},
    manifest::{PaneBorderStyle, Theme, Tint},
};
use wgpu::{Device, Queue, TextureFormat};

pub struct PaneRenderer {
    pub pipeline: PanePipeline,
    pub instance_count: u32,
}

impl PaneRenderer {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: PanePipeline::new(ctx, device, format),
            instance_count: 0,
        }
    }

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

    pub fn update_border_style(&mut self, queue: &Queue, style: PaneBorderStyle) {
        self.pipeline.bindings.set_border_style(style);
        self.update_pane(queue);
    }

    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }

    pub fn update_pane(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.pane,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.pane]),
        );
    }

    pub fn render(
        &mut self,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
        screen: &Screen,
        show_toolbar: bool,
        custom_buttons: bool,
        title_width: f32,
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

        let content_left = 0.0f32;
        let content_top = PaneState::top(show_toolbar, custom_buttons);
        let content_right = screen.logical_width();
        let content_bottom = screen.logical_height();
        let outer_gap = PANE_OUTER_GAP;

        let thickness = (PANE_BORDER_THICKNESS * screen.scale_factor).max(1.0);
        let half_th_physical = thickness * 0.5;
        let half_th_logical = half_th_physical / screen.scale_factor;
        let mut focused_rect_physical = [0.0; 4];
        if let Some(focused_stack) = pane_state.stacks.get(&pane_state.focused) {
            let rect = focused_stack.bounds;
            let is_left_edge = (rect.x - content_left).abs() < 1.0;
            let is_top_edge = (rect.y - content_top).abs() < 1.0;
            let is_right_edge = (rect.x + rect.w - content_right).abs() < 1.0;
            let is_bottom_edge = (rect.y + rect.h - content_bottom).abs() < 1.0;

            let exp_left = if is_left_edge { 0.0 } else { half_th_physical };
            let exp_top = if is_top_edge { 0.0 } else { half_th_physical };
            let exp_right = if is_right_edge { 0.0 } else { half_th_physical };
            let exp_bottom = if is_bottom_edge {
                0.0
            } else {
                half_th_physical
            };

            focused_rect_physical = [
                (rect.x - exp_left) * screen.scale_factor,
                (rect.y - exp_top) * screen.scale_factor,
                (rect.w + exp_left + exp_right) * screen.scale_factor,
                (rect.h + exp_top + exp_bottom) * screen.scale_factor,
            ];
        }
        self.pipeline.bindings.pane.focused_rect = focused_rect_physical;
        self.update_pane(queue);

        self.pipeline
            .buffers
            .ensure_capacity(device, (total_panes * 10 + 100) as u32);

        let vertices = &mut self.pipeline.bindings.vertices;
        vertices.clear();

        let gap_x_physical = (PANE_BORDER_THICKNESS + 8.0) * screen.scale_factor;
        let gap_w_physical = title_width + 2.0 * PANE_TITLE_GAP_PADDING * screen.scale_factor;
        let stack_offset = PANE_STACK_OFFSET;

        let bcast_icon_w = (BROADCAST_ICON_SIZE + BROADCAST_ICON_PADDING) * screen.scale_factor;
        let bcast_icon_off = [0.0f32; 2];

        let screen_w = screen.logical_width();
        let screen_h = screen.logical_height();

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

                    let (gap_x, gap_w) =
                        if matches!(border, PaneBorderStyle::Frame | PaneBorderStyle::Outline) {
                            (gap_x_physical, gap_w_physical)
                        } else {
                            (0.0, 0.0)
                        };

                    let target_vertices: &mut Vec<_> = if is_focused {
                        &mut focused_vertices
                    } else {
                        vertices
                    };

                    let outer_gap_x = if matches!(border, PaneBorderStyle::Outline) {
                        0.0
                    } else {
                        gap_x
                    };
                    let outer_gap_w = if matches!(border, PaneBorderStyle::Outline) {
                        0.0
                    } else {
                        gap_w
                    };

                    let bcast_main_x = if broadcast_active {
                        let icon_x_in_rect = (rect.x + rect.w) * screen.scale_factor
                            - BROADCAST_ICON_SIZE * screen.scale_factor
                            - BROADCAST_ICON_PADDING * screen.scale_factor
                            - 2.0 * PANE_BORDER_RADIUS * screen.scale_factor;
                        let icon_x_in_box = icon_x_in_rect - box_x * screen.scale_factor;
                        (icon_x_in_box - BROADCAST_ICON_PADDING * 0.5 * screen.scale_factor)
                            .max(0.0)
                    } else {
                        0.0
                    };

                    target_vertices.push(PaneVertex {
                        origin: [box_x * screen.scale_factor, box_y * screen.scale_factor],
                        size: [box_w * screen.scale_factor, box_h * screen.scale_factor],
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

                    for i in 1..num_panes {
                        let y_offset = if i <= active_idx {
                            i as f32 * stack_offset
                        } else {
                            box_h - (num_panes - i) as f32 * stack_offset
                        };

                        let splitter_y = box_y + y_offset;

                        target_vertices.push(PaneVertex {
                            origin: [
                                box_x * screen.scale_factor,
                                splitter_y * screen.scale_factor,
                            ],
                            size: [
                                box_w * screen.scale_factor,
                                stack_offset * screen.scale_factor,
                            ],
                            state: [is_focused.into(), 1.0, 1.0, 1.0],
                            edges: [1.0, 2.0],
                            title_gap: [gap_x, gap_w],
                            broadcast_icon: bcast_icon_off,
                            _padding: [0.0; 2],
                        });
                    }
                }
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
                        let icon_x_in_rect = (rect.x + rect.w) * screen.scale_factor
                            - BROADCAST_ICON_SIZE * screen.scale_factor
                            - BROADCAST_ICON_PADDING * screen.scale_factor;
                        let icon_x_in_box = icon_x_in_rect - box_x * screen.scale_factor;
                        (icon_x_in_box - BROADCAST_ICON_PADDING * 0.5 * screen.scale_factor)
                            .max(0.0)
                    } else {
                        0.0
                    };

                    pushing.push(PaneVertex {
                        origin: [box_x * screen.scale_factor, box_y * screen.scale_factor],
                        size: [box_w * screen.scale_factor, box_h * screen.scale_factor],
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

                    for i in 1..num_panes {
                        let y_offset = if i <= active_idx {
                            i as f32 * stack_offset
                        } else {
                            box_h - (num_panes - i) as f32 * stack_offset
                        };
                        let splitter_y = box_y + y_offset;

                        pushing.push(PaneVertex {
                            origin: [
                                box_x * screen.scale_factor,
                                splitter_y * screen.scale_factor,
                            ],
                            size: [
                                box_w * screen.scale_factor,
                                stack_offset * screen.scale_factor,
                            ],
                            state: [is_focused.into(), 0.0, 1.0, 0.0],
                            edges: [0.0, 2.0],
                            title_gap: [gap_x_physical, gap_w_physical],
                            broadcast_icon: bcast_icon_off,
                            _padding: [0.0; 2],
                        });
                    }
                }
                PaneBorderStyle::Borderless => {
                    if !broadcast_active {
                        continue;
                    }
                    let icon_x_in_rect = (rect.x + rect.w) * screen.scale_factor
                        - BROADCAST_ICON_SIZE * screen.scale_factor
                        - BROADCAST_ICON_PADDING * screen.scale_factor;
                    let icon_x_in_box = icon_x_in_rect - rect.x * screen.scale_factor;
                    let bcast_main_x = (icon_x_in_box
                        - BROADCAST_ICON_PADDING * 0.5 * screen.scale_factor)
                        .max(0.0);

                    vertices.push(PaneVertex {
                        origin: [rect.x * screen.scale_factor, rect.y * screen.scale_factor],
                        size: [rect.w * screen.scale_factor, rect.h * screen.scale_factor],
                        state: [0.0, 0.0, 0.0, 0.0],
                        edges: [0.0, 1.0],
                        title_gap: [0.0, 0.0],
                        broadcast_icon: [bcast_main_x, bcast_icon_w],
                        _padding: [0.0; 2],
                    });
                }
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
