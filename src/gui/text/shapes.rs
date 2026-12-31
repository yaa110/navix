use std::f32::consts::{FRAC_PI_2, PI};

use crate::gui::text::TextVertex;

const SOLID_UV: [f32; 2] = [-1.0, -1.0];
/// Physical-pixel antialias fringe width for tessellated rounded rectangles.
const AA_WIDTH: f32 = 1.0;

/// Emits a high-quality, antialiased rounded rectangle into the text pipeline.
///
/// The interior is filled with a triangle fan and the curved boundary gets a
/// one-physical-pixel alpha fringe, so rounded corners stay smooth at every
/// display scale instead of showing faceted low-segment edges.
#[allow(clippy::too_many_arguments)]
pub(crate) fn push_rounded_rect(
    out: &mut Vec<TextVertex>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [f32; 4],
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r < 0.5 {
        push_quad(out, x, y, w, h, color);
        return;
    }

    // Adaptive corner resolution: enough segments for sub-pixel chord error
    // while keeping vertex counts bounded for large shortcut dialogs.
    let segments = ((r * 0.75).round() as usize).clamp(6, 12);
    let corners = [
        (x + w - r, y + r, -FRAC_PI_2, 0.0),
        (x + w - r, y + h - r, 0.0, FRAC_PI_2),
        (x + r, y + h - r, FRAC_PI_2, PI),
        (x + r, y + r, PI, 1.5 * PI),
    ];

    let mut ring = Vec::with_capacity(4 * (segments + 1));
    for &(kx, ky, a0, a1) in &corners {
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let angle = a0 + (a1 - a0) * t;
            let (sin, cos) = angle.sin_cos();
            let inner = [kx + r * cos, ky + r * sin];
            let outer_r = r + AA_WIDTH;
            let outer = [kx + outer_r * cos, ky + outer_r * sin];
            ring.push((inner, outer));
        }
    }

    let center = [x + w * 0.5, y + h * 0.5];
    let center_vertex = TextVertex {
        position: center,
        uv: SOLID_UV,
        color,
    };
    let mut fringe_color = color;
    fringe_color[3] = 0.0;

    let n = ring.len();
    for i in 0..n {
        let (inner0, outer0) = ring[i];
        let (inner1, outer1) = ring[(i + 1) % n];

        // Solid interior triangle.
        out.push(center_vertex);
        out.push(TextVertex {
            position: inner0,
            uv: SOLID_UV,
            color,
        });
        out.push(TextVertex {
            position: inner1,
            uv: SOLID_UV,
            color,
        });

        // Antialiased boundary fringe (inner full alpha -> outer transparent).
        out.push(TextVertex {
            position: inner0,
            uv: SOLID_UV,
            color,
        });
        out.push(TextVertex {
            position: outer0,
            uv: SOLID_UV,
            color: fringe_color,
        });
        out.push(TextVertex {
            position: outer1,
            uv: SOLID_UV,
            color: fringe_color,
        });
        out.push(TextVertex {
            position: inner0,
            uv: SOLID_UV,
            color,
        });
        out.push(TextVertex {
            position: outer1,
            uv: SOLID_UV,
            color: fringe_color,
        });
        out.push(TextVertex {
            position: inner1,
            uv: SOLID_UV,
            color,
        });
    }
}

/// Emits a rectangle whose top-left corner is rounded and antialiased while
/// the other three corners stay square. Straight right/bottom edges are not
/// expanded by a fringe, so the shape can sit flush against a pane edge.
#[allow(clippy::too_many_arguments)]
pub(crate) fn push_top_left_rounded_rect(
    out: &mut Vec<TextVertex>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [f32; 4],
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = radius.min(w).min(h).max(0.0);
    if r < 0.5 {
        push_quad(out, x, y, w, h, color);
        return;
    }
    // Use a much finer arc than a generic rounded rect: the badge corner is a
    // prominent single curve, so faceting is immediately visible.
    let segments = ((r * 3.0).round() as usize).clamp(24, 128);
    let cx = x + r;
    let cy = y + r;
    let outer_r = r + AA_WIDTH;
    let mut arc_inner = Vec::with_capacity(segments + 1);
    let mut arc_outer = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let angle = PI + FRAC_PI_2 * t;
        let (sin, cos) = angle.sin_cos();
        arc_inner.push([cx + r * cos, cy + r * sin]);
        arc_outer.push([cx + outer_r * cos, cy + outer_r * sin]);
    }

    // Clockwise perimeter: top-left arc from left point to top point, then the
    // three square corners (top-right, bottom-right, bottom-left).
    let mut boundary = Vec::with_capacity(arc_inner.len() + 3);
    boundary.extend_from_slice(&arc_inner);
    boundary.push([x + w, y]);
    boundary.push([x + w, y + h]);
    boundary.push([x, y + h]);

    let center = [x + w * 0.5, y + h * 0.5];
    let center_vertex = TextVertex {
        position: center,
        uv: SOLID_UV,
        color,
    };
    let n = boundary.len();
    for i in 0..n {
        out.push(center_vertex);
        out.push(TextVertex {
            position: boundary[i],
            uv: SOLID_UV,
            color,
        });
        out.push(TextVertex {
            position: boundary[(i + 1) % n],
            uv: SOLID_UV,
            color,
        });
    }

    let mut fringe_color = color;
    fringe_color[3] = 0.0;
    for i in 0..segments {
        let inner0 = arc_inner[i];
        let inner1 = arc_inner[i + 1];
        let outer0 = arc_outer[i];
        let outer1 = arc_outer[i + 1];
        out.push(TextVertex {
            position: inner0,
            uv: SOLID_UV,
            color,
        });
        out.push(TextVertex {
            position: outer0,
            uv: SOLID_UV,
            color: fringe_color,
        });
        out.push(TextVertex {
            position: outer1,
            uv: SOLID_UV,
            color: fringe_color,
        });
        out.push(TextVertex {
            position: inner0,
            uv: SOLID_UV,
            color,
        });
        out.push(TextVertex {
            position: outer1,
            uv: SOLID_UV,
            color: fringe_color,
        });
        out.push(TextVertex {
            position: inner1,
            uv: SOLID_UV,
            color,
        });
    }
}

pub(crate) fn push_quad(
    out: &mut Vec<TextVertex>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [f32; 4],
) {
    let tl = TextVertex {
        position: [x, y],
        uv: SOLID_UV,
        color,
    };
    let bl = TextVertex {
        position: [x, y + h],
        uv: SOLID_UV,
        color,
    };
    let br = TextVertex {
        position: [x + w, y + h],
        uv: SOLID_UV,
        color,
    };
    let tr = TextVertex {
        position: [x + w, y],
        uv: SOLID_UV,
        color,
    };
    out.extend_from_slice(&[tl, bl, br, tl, br, tr]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_left_rounded_rect_keeps_square_edges_flush() {
        let mut vertices = Vec::new();
        push_top_left_rounded_rect(&mut vertices, 10.0, 20.0, 100.0, 28.0, 9.0, [1.0; 4]);
        assert!(vertices.len() > 200);
        let max_x = vertices
            .iter()
            .map(|v| v.position[0])
            .fold(f32::MIN, f32::max);
        let max_y = vertices
            .iter()
            .map(|v| v.position[1])
            .fold(f32::MIN, f32::max);
        let min_x = vertices
            .iter()
            .map(|v| v.position[0])
            .fold(f32::MAX, f32::min);
        let min_y = vertices
            .iter()
            .map(|v| v.position[1])
            .fold(f32::MAX, f32::min);
        // No fringe on the right/bottom edges.
        assert_eq!(max_x, 110.0);
        assert_eq!(max_y, 48.0);
        // The top-left arc extends one physical pixel outward for antialiasing.
        assert!((9.0..10.0).contains(&min_x));
        assert!((19.0..20.0).contains(&min_y));
    }
}
