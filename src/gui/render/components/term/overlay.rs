use std::time::Instant;

use crate::{
    gui::{Context, render::components::term::BgVertex, widgets::FLOATING_PANE_TOP_BAR_HEIGHT},
    manifest::{CursorShape, TabBarPosition, UnfocusedCursorShape},
    term::{
        bidi,
        helix::{HelixCursor, last_content_logical},
        pty::{CursorRenderState, PtyHandle, Selection, SelectionMode},
        scrollback::{Cell, ScrollbackBuffer, WIDE_CONT},
    },
};

/// Half-period of the cursor blink cycle (ms). The cursor is visible for this
/// duration, then invisible for the same duration.
pub const BLINK_HALF_PERIOD_MS: u128 = 600;

/// Actively hovered URL (`Cmd`+hover on macOS, `Ctrl`+hover elsewhere over an
/// `http://` or `https://` link in the history buffer). Rendered in the
/// lightweight cursor overlay pass so it never mutates scrollback cells or
/// forces an `accum_texture` rebuild.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoveredUrl {
    pub pty_id: u64,
    pub logical_row: usize,
    pub start_col: usize,
    pub end_col_excl: usize,
    pub url: String,
}

pub(super) fn blink_phase(epoch: Instant) -> u128 {
    epoch.elapsed().as_millis() % (2 * BLINK_HALF_PERIOD_MS)
}

pub(super) fn cursor_screen_row(
    cursor: CursorRenderState,
    is_alt: bool,
    viewport_start: usize,
    visible_rows: usize,
) -> Option<usize> {
    if !cursor.visible {
        return None;
    }
    let row = if is_alt {
        cursor.row
    } else {
        cursor.row.checked_sub(viewport_start)?
    };
    (row < visible_rows).then_some(row)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_hovered_url_underline(
    ctx: &Context,
    hovered: &HoveredUrl,
    viewport_start: usize,
    visible_rows: usize,
    inner_x: f32,
    inner_y: f32,
    clip_right: f32,
    clip_bottom: f32,
    glyph_wh: (f32, f32),
    scale_factor: f32,
    occluder: Option<[f32; 4]>,
    out: &mut Vec<BgVertex>,
) {
    let Some(screen_row) = hovered.logical_row.checked_sub(viewport_start) else {
        return;
    };
    if screen_row >= visible_rows || hovered.end_col_excl <= hovered.start_col {
        return;
    }
    let thickness = (1.0 * scale_factor).max(1.0);
    let x0 = inner_x + hovered.start_col as f32 * glyph_wh.0;
    let x1 = (inner_x + hovered.end_col_excl as f32 * glyph_wh.0).min(clip_right);
    let y0 = inner_y + (screen_row as f32 + 1.0) * glyph_wh.1 - thickness;
    if x1 <= x0 || y0 + thickness > clip_bottom {
        return;
    }
    if occluder.is_some_and(|r| rects_overlap([x0, y0, x1, y0 + thickness], r)) {
        return;
    }
    let theme = ctx.config.theme(ctx.is_dark);
    let color: [f32; 4] = (&theme.surface.primary.foreground).into();
    out.push(BgVertex {
        origin: [x0, y0],
        size: [x1 - x0, thickness],
        color,
    });
}

fn push_clipped_bg(out: &mut Vec<BgVertex>, mut vertex: BgVertex, clip: [f32; 4]) {
    let x0 = vertex.origin[0].max(clip[0]);
    let y0 = vertex.origin[1].max(clip[1]);
    let x1 = (vertex.origin[0] + vertex.size[0]).min(clip[2]);
    let y1 = (vertex.origin[1] + vertex.size[1]).min(clip[3]);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    vertex.origin = [x0, y0];
    vertex.size = [x1 - x0, y1 - y0];
    out.push(vertex);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_cursor_vertices(
    ctx: &Context,
    cursor: CursorRenderState,
    cursor_cells: Option<&[Cell]>,
    screen_row: usize,
    cols: usize,
    inner_x: f32,
    inner_y: f32,
    glyph_wh: (f32, f32),
    scale_factor: f32,
    phase_ms: u128,
    clip_bounds: [f32; 4],
    is_focused: bool,
    blinking: &mut bool,
    out: &mut Vec<BgVertex>,
    occluder: Option<[f32; 4]>,
) {
    if cols == 0 {
        return;
    }
    let clamped_col = cursor.col.min(cols - 1);
    let visual_col = cursor_cells
        .map(|cells| bidi::logical_to_visual(cells, clamped_col))
        .unwrap_or(clamped_col)
        .min(cols - 1);
    let cursor_x = inner_x + visual_col as f32 * glyph_wh.0;
    let cursor_y = inner_y + screen_row as f32 * glyph_wh.1;
    if cursor_y >= clip_bounds[3]
        || cursor_y + glyph_wh.1 <= clip_bounds[1]
        || cursor_x >= clip_bounds[2]
        || cursor_x + glyph_wh.0 <= clip_bounds[0]
    {
        return;
    }
    // A cursor hidden behind an opaque overlay (e.g. the floating pane)
    // must not draw on top of it.
    if occluder.is_some_and(|r| {
        rects_overlap(
            [
                cursor_x,
                cursor_y,
                cursor_x + glyph_wh.0,
                cursor_y + glyph_wh.1,
            ],
            r,
        )
    }) {
        return;
    }

    let theme = ctx.config.theme(ctx.is_dark);
    let cursor_color: [f32; 4] = (&theme.surface.cursor.background).into();

    // Unfocused panes never blink; render according to `cursor.unfocused`.
    if !is_focused {
        match ctx.config.terminal.cursor.unfocused {
            UnfocusedCursorShape::Hidden => return,
            UnfocusedCursorShape::Hollow => {
                let t = (1.0 * scale_factor).round().max(1.0);
                // Top, bottom, left, right outline edges.
                for vertex in [
                    BgVertex {
                        origin: [cursor_x, cursor_y],
                        size: [glyph_wh.0, t],
                        color: cursor_color,
                    },
                    BgVertex {
                        origin: [cursor_x, cursor_y + glyph_wh.1 - t],
                        size: [glyph_wh.0, t],
                        color: cursor_color,
                    },
                    BgVertex {
                        origin: [cursor_x, cursor_y + t],
                        size: [t, (glyph_wh.1 - 2.0 * t).max(0.0)],
                        color: cursor_color,
                    },
                    BgVertex {
                        origin: [cursor_x + glyph_wh.0 - t, cursor_y + t],
                        size: [t, (glyph_wh.1 - 2.0 * t).max(0.0)],
                        color: cursor_color,
                    },
                ] {
                    push_clipped_bg(out, vertex, clip_bounds);
                }
                return;
            },
            UnfocusedCursorShape::Steady => {},
        }
    }

    let (render_shape, shape_blink) = match cursor.shape {
        0 => (
            ctx.config.terminal.cursor.shape,
            ctx.config.terminal.cursor.blink,
        ),
        1 | 2 => (CursorShape::Block, cursor.shape & 1 == 1),
        3 | 4 => (CursorShape::Underline, cursor.shape & 1 == 1),
        _ => (CursorShape::Beam, cursor.shape & 1 == 1),
    };
    // DEC blink mode (CSI ?12) overrides the shape/config default when set,
    // but only the focused pane is allowed to blink.
    let blink = is_focused && cursor.blink.unwrap_or(shape_blink);

    let blink_visible = if blink {
        *blinking = true;
        phase_ms < BLINK_HALF_PERIOD_MS
    } else {
        true
    };
    if !blink_visible {
        return;
    }

    let vertex = match render_shape {
        CursorShape::Block => BgVertex {
            origin: [cursor_x, cursor_y],
            size: [glyph_wh.0, glyph_wh.1],
            color: cursor_color,
        },
        CursorShape::Beam => {
            let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                .round()
                .max(1.0);
            BgVertex {
                origin: [cursor_x, cursor_y],
                size: [t, glyph_wh.1],
                color: cursor_color,
            }
        },
        CursorShape::Underline => {
            let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                .round()
                .max(1.0);
            BgVertex {
                origin: [cursor_x, cursor_y + glyph_wh.1 - t],
                size: [glyph_wh.0, t],
                color: cursor_color,
            }
        },
    };
    push_clipped_bg(out, vertex, clip_bounds);
}

struct HelixOverlayGeometry<'a> {
    sb: &'a ScrollbackBuffer,
    viewport_start: usize,
    visible_rows: usize,
    inner_x: f32,
    inner_y: f32,
    glyph_wh: (f32, f32),
    scale_factor: f32,
    clip_bounds: [f32; 4],
    occluder: Option<[f32; 4]>,
}

impl HelixOverlayGeometry<'_> {
    fn viewport_end(&self) -> usize {
        self.viewport_start.saturating_add(self.visible_rows)
    }

    fn push_run(
        &self,
        out: &mut Vec<BgVertex>,
        start: usize,
        end: usize,
        row_y: f32,
        row_h: f32,
        color: [f32; 4],
    ) {
        if end <= start {
            return;
        }
        let rect = [
            self.inner_x + start as f32 * self.glyph_wh.0,
            row_y,
            self.inner_x + end as f32 * self.glyph_wh.0,
            row_y + row_h,
        ];
        if self
            .occluder
            .is_some_and(|occluder| rects_overlap(rect, occluder))
        {
            return;
        }
        push_clipped_bg(
            out,
            BgVertex {
                origin: [rect[0], rect[1]],
                size: [rect[2] - rect[0], rect[3] - rect[1]],
                color,
            },
            self.clip_bounds,
        );
    }
}

/// Draws Helix selection highlights and the one-character cursor underline
/// for a pane into the lightweight cursor overlay pass.
#[allow(clippy::too_many_arguments)]
pub(super) fn push_helix_overlay_vertices(
    ctx: &Context,
    pty: &PtyHandle,
    sb: &ScrollbackBuffer,
    viewport_start: usize,
    visible_rows: usize,
    inner_x: f32,
    inner_y: f32,
    glyph_wh: (f32, f32),
    scale_factor: f32,
    clip_bounds: [f32; 4],
    occluder: Option<[f32; 4]>,
    out: &mut Vec<BgVertex>,
) {
    let guard = pty.helix.borrow();
    let Some(state) = guard.as_ref() else {
        return;
    };
    if sb.cols() == 0 || visible_rows == 0 {
        return;
    }
    let theme = ctx.config.theme(ctx.is_dark);
    let geometry = HelixOverlayGeometry {
        sb,
        viewport_start,
        visible_rows,
        inner_x,
        inner_y,
        glyph_wh,
        scale_factor,
        clip_bounds,
        occluder,
    };

    if let Some(selection) = state.active_selection() {
        let mut color: [f32; 4] = (&theme.surface.selection.background).into();
        color[3] = if ctx.is_dark { 0.62 } else { 0.32 };
        push_helix_selection(&geometry, selection, color, out);
    }

    let cursor_color: [f32; 4] = (&theme.surface.cursor.background).into();
    push_helix_cursor_underline(&geometry, state.cursor, cursor_color, out);
}

fn push_helix_selection(
    geometry: &HelixOverlayGeometry<'_>,
    selection: Selection,
    color: [f32; 4],
    out: &mut Vec<BgVertex>,
) {
    let (sr, _, er, _) = selection.normalized();
    let row_start = sr.max(geometry.viewport_start);
    let row_end = er.min(geometry.viewport_end().saturating_sub(1));
    if row_start > row_end {
        return;
    }
    let cols = geometry.sb.cols();
    let row_h = geometry.glyph_wh.1.round().max(1.0);
    for row in row_start..=row_end {
        let screen_row = row - geometry.viewport_start;
        let row_y = geometry.inner_y + screen_row as f32 * geometry.glyph_wh.1;
        if row_y >= geometry.clip_bounds[3] || row_y + row_h <= geometry.clip_bounds[1] {
            continue;
        }
        geometry.sb.with_row(row, |cells| {
            let map = bidi::map_row(cells);
            let line_mode = selection.mode == SelectionMode::Line;
            let line_end = if line_mode {
                last_content_logical(cells).unwrap_or(0)
            } else {
                cols.saturating_sub(1)
            };
            let in_line_bounds = |logical: usize| !line_mode || logical <= line_end;
            let mut run_start = None;
            for visual in 0..cols {
                let logical = map.visual_to_logical_col(visual).min(cells.len() - 1);
                let selected = (selection.contains(row, logical) && in_line_bounds(logical))
                    || (cells[logical].ch == WIDE_CONT
                        && logical > 0
                        && selection.contains(row, logical - 1)
                        && in_line_bounds(logical - 1));
                match (selected, run_start) {
                    (true, None) => run_start = Some(visual),
                    (false, Some(start)) => {
                        geometry.push_run(out, start, visual, row_y, row_h, color);
                        run_start = None;
                    },
                    _ => {},
                }
            }
            if let Some(start) = run_start {
                geometry.push_run(out, start, cols, row_y, row_h, color);
            }
        });
    }
}

fn push_helix_cursor_underline(
    geometry: &HelixOverlayGeometry<'_>,
    cursor: HelixCursor,
    color: [f32; 4],
    out: &mut Vec<BgVertex>,
) {
    let row = cursor.row;
    if row < geometry.viewport_start || row >= geometry.viewport_end() {
        return;
    }
    let cols = geometry.sb.cols();
    let (visual_col, span) = geometry
        .sb
        .with_row(row, |cells| {
            let map = bidi::map_row(cells);
            let mut logical = map
                .visual_to_logical_col(cursor.visual_col.min(cols - 1))
                .min(cells.len() - 1);
            while logical > 0 && cells[logical].ch == WIDE_CONT {
                logical -= 1;
            }
            let span = if logical + 1 < cells.len() && cells[logical + 1].ch == WIDE_CONT {
                2usize
            } else {
                1usize
            };
            (map.logical_to_visual_col(logical), span)
        })
        .unwrap_or((cursor.visual_col.min(cols - 1), 1));
    let thickness = (2.0 * geometry.scale_factor).round().max(1.0);
    let screen_row = row - geometry.viewport_start;
    let x0 = (geometry.inner_x + visual_col as f32 * geometry.glyph_wh.0).round();
    let x1 = (x0 + span as f32 * geometry.glyph_wh.0).min(geometry.clip_bounds[2]);
    let y0 =
        (geometry.inner_y + (screen_row as f32 + 1.0) * geometry.glyph_wh.1 - thickness).round();
    let rect = [x0, y0, x1, y0 + thickness];
    if x1 <= x0
        || geometry
            .occluder
            .is_some_and(|occluder| rects_overlap(rect, occluder))
    {
        return;
    }
    push_clipped_bg(
        out,
        BgVertex {
            origin: [x0, y0],
            size: [x1 - x0, thickness],
            color,
        },
        geometry.clip_bounds,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_progress_bar_vertices(
    ctx: &Context,
    packed: u16,
    pane_x: f32,
    pane_y: f32,
    pane_w: f32,
    pane_h: f32,
    edge: TabBarPosition,
    scale_factor: f32,
    epoch: Instant,
    animating: &mut bool,
    out: &mut Vec<BgVertex>,
) {
    use crate::manifest::TabBarPosition;

    let state = (packed >> 8) as u8;
    let vertical = edge.is_vertical();
    let extent = if vertical { pane_h } else { pane_w };
    if state == 0 || extent <= 0.0 {
        return;
    }
    let progress = (packed & 0x7f).min(100) as f32 / 100.0;
    let theme = ctx.config.theme(ctx.is_dark);
    let thickness = (1.5 * scale_factor).round().max(1.0);
    let fixed_x = match edge {
        TabBarPosition::Right => pane_x + pane_w - thickness,
        _ => pane_x,
    };
    let fixed_y = match edge {
        TabBarPosition::Bottom => pane_y + pane_h - thickness,
        _ => pane_y,
    };
    let color: [f32; 4] = match state {
        2 => (&theme.palettes.normal.red).into(),
        4 => (&theme.palettes.normal.yellow).into(),
        _ => (&theme.palettes.normal.green).into(),
    };
    if state == 3 {
        *animating = true;
        // Smooth 1.4s ease-in-out sliding bar along the pane edge.
        let raw = (epoch.elapsed().as_secs_f32() / 1.4).fract();
        let t = raw * raw * (3.0 - 2.0 * raw);
        let seg = (extent * 0.25).max(24.0 * scale_factor).min(extent);
        let travel = extent + seg;
        let start = if vertical { pane_y } else { pane_x };
        let p0 = (start - seg + t * travel).clamp(start, start + extent);
        let p1 = (start - seg + t * travel + seg).clamp(start, start + extent);
        if p1 > p0 {
            let (origin, size) = if vertical {
                ([fixed_x, p0], [thickness, p1 - p0])
            } else {
                ([p0, fixed_y], [p1 - p0, thickness])
            };
            out.push(BgVertex {
                origin,
                size,
                color,
            });
        }
    } else {
        let len = (extent * progress).round().clamp(0.0, extent);
        if len > 0.0 {
            let (origin, size) = if vertical {
                ([fixed_x, pane_y], [thickness, len])
            } else {
                ([pane_x, fixed_y], [len, thickness])
            };
            out.push(BgVertex {
                origin,
                size,
                color,
            });
        }
    }
}

/// Floating-pane occluder in physical pixels for cursor/URL culling.
pub(super) fn fp_occluder(
    floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
    scale_factor: f32,
) -> Option<[f32; 4]> {
    floating_pty.map(|(_, x, y, w, h)| fp_occluder_rect(x, y, w, h, scale_factor))
}

/// Whole floating-pane rect (body plus title bar) in physical pixels.
fn fp_occluder_rect(x: f32, y: f32, w: f32, h: f32, scale_factor: f32) -> [f32; 4] {
    [
        (x * scale_factor).round(),
        ((y - FLOATING_PANE_TOP_BAR_HEIGHT) * scale_factor).round(),
        ((x + w) * scale_factor).round(),
        ((y + h) * scale_factor).round(),
    ]
}

/// True when the two `[x0, y0, x1, y1]` rectangles overlap with positive area.
fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

#[cfg(test)]
mod cursor_occlusion_tests {
    use super::{fp_occluder_rect, rects_overlap};

    #[test]
    fn test_overlap_inside() {
        assert!(rects_overlap(
            [10.0, 10.0, 20.0, 20.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_overlap_partial() {
        assert!(rects_overlap(
            [90.0, 90.0, 110.0, 110.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_no_overlap_touching_edge() {
        assert!(!rects_overlap(
            [100.0, 0.0, 110.0, 10.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_no_overlap_apart() {
        assert!(!rects_overlap(
            [200.0, 200.0, 210.0, 210.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_occluder_scales_to_physical_pixels_and_covers_title_bar() {
        // Body (10, 40, 100, 100) at 2x: title bar starts 30 logical px above.
        let r = fp_occluder_rect(10.0, 40.0, 100.0, 100.0, 2.0);
        assert_eq!(r, [20.0, 20.0, 220.0, 280.0]);
        // A tiled cursor inside the scaled rect is occluded...
        assert!(rects_overlap([100.0, 100.0, 110.0, 120.0], r));
        // ...one outside is not.
        assert!(!rects_overlap([230.0, 100.0, 240.0, 120.0], r));
    }
}
