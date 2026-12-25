struct ScreenUniform {
    resolution: vec2<f32>,
    scale_factor: f32,
    _padding: f32,
};

struct PaneUniform {
    border_rgba: vec4<f32>,
    focused_rgba: vec4<f32>,
    broadcast_rgba: vec4<f32>,
    focused_rect: vec4<f32>,
    _padding: vec3<f32>,
    border_style: f32,
    border_radius: f32,
    outer_gap: f32,
    inner_padding: f32,
    border_thickness: f32,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(0) @binding(1) var<uniform> pane: PaneUniform;

struct VertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) state: vec4<f32>,
    @location(1) origin: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) edges: vec2<f32>,
    @location(4) title_gap: vec2<f32>,
    @location(5) broadcast_icon: vec2<f32>,

};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) state: vec4<f32>,
    @location(1) local: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) edges: vec2<f32>,
    @location(4) title_gap: vec2<f32>,
    @location(5) broadcast_icon: vec2<f32>,

    @location(6) origin: vec2<f32>,
};

const AA: f32 = 0.5;
const INV_TWO: f32 = 0.5;

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + r;
    let outer = min(max(q.x, q.y), 0.0);
    let inner_q = max(q, vec2(0.0));
    let inner = sqrt(inner_q.x * inner_q.x + inner_q.y * inner_q.y) - r;
    return outer + inner;
}

fn composite(dst: vec4<f32>, src_rgb: vec3<f32>, src_a: f32) -> vec4<f32> {
    let inv_src_a = 1.0 - src_a;
    let a = src_a + dst.a * inv_src_a;
    let rgb = src_rgb * src_a + dst.rgb * inv_src_a;
    return vec4<f32>(rgb, a);
}

fn coverage(dist: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, dist);
}

fn distance_squared(a: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = a - b;
    return dot(d, d);
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    let quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(1.0, 0.0),
    );

    let c = quad[in.vertex_index];
    let local_pos = c * in.size;
    let pos_px = in.origin + local_pos;
    let inv_resolution = vec2<f32>(1.0) / screen.resolution;
    let ndc = pos_px * inv_resolution * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);

    var out: VertexOutput;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.state = in.state;
    out.local = local_pos;
    out.size = in.size;
    out.edges = in.edges;
    out.title_gap = in.title_gap;
    out.broadcast_icon = in.broadcast_icon;
    out.origin = in.origin;

    return out;
}

fn sd_circle(p: vec2<f32>, r: f32) -> f32 {
    return length(p) - r;
}

fn sd_box(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

fn sd_broadcast_icon(p: vec2<f32>, cx: f32, cy: f32, size: f32) -> f32 {
    let pc = p - vec2(cx, cy);
    var d: f32 = sd_circle(pc, size * 0.17);
    let th = size * 0.04;
    let r1 = size * 0.50;
    let r2 = size * 0.83;
    let a1 = abs(sd_circle(pc, r1)) - th;
    let a2 = abs(sd_circle(pc, r2)) - th;
    d = min(d, max(a1, pc.x));
    d = min(d, max(a2, pc.x));
    d = min(d, max(a1, -pc.x));
    d = min(d, max(a2, -pc.x));
    return d;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let scale = screen.scale_factor;
    let aa = AA * scale;
    let is_focused = in.state.x;
    let compact_left = in.state.y;
    let compact_top = in.state.z;
    let compact_right = in.state.w;
    let compact_bottom = in.edges.x;

    let style = pane.border_style;
    let is_frame = 1.0 - step(0.5, style);
    let is_outline = step(0.5, style) * (1.0 - step(1.5, style));
    let is_compact = step(1.5, style) * (1.0 - step(2.5, style));

    let is_internal = step(1.5, in.edges.y);
    let has_box = (is_frame + is_outline) * (1.0 - is_internal);

    let border_color = mix(pane.border_rgba, pane.focused_rgba, is_focused);
    // Stacked pane separators use a softer, lower-contrast hairline inset from
    // the outer pane edges so they read as secondary internal dividers rather
    // than primary split borders.
    let stack_color = vec4<f32>(pane.border_rgba.rgb, pane.border_rgba.a * 0.52);
    let stack_inset = 10.0 * scale;
    let stack_x_mask = step(stack_inset, in.local.x) * (1.0 - step(in.size.x - stack_inset, in.local.x));

    let half_ext = in.size * 0.5;
    let local_pos = in.local - half_ext;
    let radius = pane.border_radius * scale;
    let th = pane.border_thickness * scale;

    // Frame/Outline: rounded box border
    let box_dist = sd_rounded_box(local_pos, half_ext, radius);
    let outer_cov = coverage(box_dist, aa);

    let inner_half = max(half_ext - vec2<f32>(th), vec2<f32>(0.0));
    let inner_radius = max(radius - th, 0.0);
    let inner_dist = sd_rounded_box(local_pos, inner_half, inner_radius);
    let inner_cov = coverage(inner_dist, aa);

    let border_ring = outer_cov * (1.0 - inner_cov) * has_box;

    // Internal hairline for Frame/Outline stacked panes
    let internal_dist = abs(in.local.y - th * 0.5) - th * 0.5;
    let internal_mask = coverage(internal_dist, aa) * is_internal * stack_x_mask * (is_frame + is_outline);

    // Title gap: mask out border in the title region (zellij-style)
    let gap_x = in.title_gap.x;
    let gap_w = in.title_gap.y;
    let has_gap = step(0.5, gap_w);
    let gap_center = vec2<f32>(
        -half_ext.x + gap_x + gap_w * 0.5,
        -half_ext.y,
    );
    let gap_half = vec2<f32>(gap_w * 0.5, th * 2.0);
    let gap_dist = sd_box(local_pos - gap_center, gap_half);
    let gap_cov = coverage(gap_dist, aa) * has_gap;

    let bcast_x = in.broadcast_icon.x;
    let bcast_w = in.broadcast_icon.y;
    let has_bcast = step(0.5, bcast_w);
    let bcast_center = vec2<f32>(
        -half_ext.x + bcast_x + bcast_w * 0.5,
        -half_ext.y,
    );

    let border_with_gap = border_ring * (1.0 - gap_cov);

    var color = vec4<f32>(0.0);
    color = composite(color, border_color.rgb, border_with_gap * border_color.a);
    color = composite(color, stack_color.rgb, internal_mask * stack_color.a);

    // Compact: border lines
    let thickness = max(pane.border_thickness * scale, 1.0);
    let half_th = thickness * 0.5;

    let top_dist = abs(in.local.y - half_th) - half_th;
    let top_mask = coverage(top_dist, aa) * compact_top * is_compact;

    let bot_y = in.size.y - half_th;
    let bot_dist = abs(in.local.y - bot_y) - half_th;
    let bot_mask = coverage(bot_dist, aa) * compact_bottom * is_compact;

    let left_dist = abs(in.local.x - half_th) - half_th;
    let left_mask = coverage(left_dist, aa) * compact_left * is_compact;

    let right_x = in.size.x - half_th;
    let right_dist = abs(in.local.x - right_x) - half_th;
    let right_mask = coverage(right_dist, aa) * compact_right * is_compact;

    let global_pos = in.origin + in.local;
    let f_rect = pane.focused_rect;
    let inside_x = step(f_rect.x, global_pos.x) * step(global_pos.x, f_rect.x + f_rect.z);
    let inside_y = step(f_rect.y, global_pos.y) * step(global_pos.y, f_rect.y + f_rect.w);
    let inside_focused = inside_x * inside_y;
    
    let is_unfocused = 1.0 - is_focused;
    let focused_mask = 1.0 - (inside_focused * is_unfocused * is_compact);

    let compact_outer = (top_mask + bot_mask + left_mask + right_mask) * (1.0 - is_internal) * (1.0 - gap_cov) * focused_mask;
    let compact_stack = top_mask * is_internal * stack_x_mask;
    color = composite(color, border_color.rgb, compact_outer * border_color.a);
    color = composite(color, stack_color.rgb, compact_stack * stack_color.a);

    // Broadcast icon (SDF)
    if has_bcast > 0.0 {
        let icon_center_x = bcast_center.x;
        let icon_center_y = -half_ext.y + max(th, 2.0 * scale) * 0.5;
        let icon_size = bcast_w * 0.45;
        let icon_sdf = sd_broadcast_icon(local_pos, icon_center_x, icon_center_y, icon_size);
        let icon_cov = coverage(icon_sdf, aa);
        let broadcast_color = pane.broadcast_rgba;
        color = composite(color, broadcast_color.rgb, icon_cov * broadcast_color.a);
    }

    return color;
}