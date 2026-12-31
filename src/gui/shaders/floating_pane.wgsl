struct ScreenUniform {
    resolution: vec2<f32>,
    scale_factor: f32,
    _padding: f32,
};

struct FloatingPaneUniform {
    background_rgba: vec4<f32>,
    border_rgba: vec4<f32>,
    shadow_rgba: vec4<f32>,
    top_bar_rgba: vec4<f32>,
    top_bar_border_rgba: vec4<f32>,
    close_rgba: vec4<f32>,
    close_icon_rgba: vec4<f32>,
    bounds: vec4<f32>,
    resize_icon_rgba: vec4<f32>,
    _padding: vec2<f32>,
    window_radius: f32,
    is_visible: f32,
    close_hovered: f32,
    close_pressed: f32,
    radius: f32,
    border_thickness: f32,
    shadow_softness: f32,
    top_bar_height: f32,
    close_radius: f32,
    close_margin: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(0) @binding(1) var<uniform> fp: FloatingPaneUniform;

const AA: f32 = 0.5;

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
}

fn sd_circle(p: vec2<f32>, r: f32) -> f32 {
    return length(p) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_rotated_box(p: vec2<f32>, half: vec2<f32>, angle: f32) -> f32 {
    let c = cos(angle);
    let s = sin(angle);
    let rp = vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
    let d = abs(rp) - half;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

fn composite(dst: vec4<f32>, src_rgb: vec3<f32>, src_a: f32) -> vec4<f32> {
    let a = src_a + dst.a * (1.0 - src_a);
    let rgb = src_rgb * src_a + dst.rgb * (1.0 - src_a);
    return vec4<f32>(rgb, a);
}

fn coverage(dist: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, dist);
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(vertex_index & 1u) << 2u) - 1.0;
    let y = f32(i32(vertex_index & 2u) << 1u) - 1.0;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let pos = in.position.xy;
    let scale = screen.scale_factor;
    let aa = AA * scale;
    let bounds = fp.bounds * scale;
    let center = bounds.xy + bounds.zw * 0.5;
    let half_ext = bounds.zw * 0.5;
    let radius = fp.radius * scale;
    let local_pos = pos - center;
    var dist = sd_rounded_box(local_pos, half_ext, radius);
    // Un-round the bottom-right corner: replace rounded SDF with sharp-box SDF
    let in_br = step(0.0, local_pos.x) * step(0.0, local_pos.y);
    let q_sharp = abs(local_pos) - half_ext;
    let d_sharp = min(max(q_sharp.x, q_sharp.y), 0.0) + length(max(q_sharp, vec2<f32>(0.0)));
    dist = mix(dist, d_sharp, in_br);
    let visibility = fp.is_visible;

    // Fill mask covers the entire rounded body
    let fill_mask = coverage(dist, aa);

    // Top bar region: only the top strip (height = top_bar_h)
    let top_bar_h = fp.top_bar_height * scale;
    let top_local_y = pos.y - (center.y - half_ext.y);
    let in_top = step(0.0, top_local_y) * step(top_local_y, top_bar_h);

    // Body region (below the top bar): leave it TRANSPARENT so the term
    // content composited into the accum texture shows through. Without this,
    // the opaque background_rgba covers the floating pane PTY output.
    // Only fill the top bar with the background+top_bar colors.
    var color = vec4<f32>(0.0);

    // Background fill applied ONLY to the top bar region (not the body).
    let top_fill_a = fill_mask * in_top * fp.background_rgba.a * visibility;
    color = composite(color, fp.background_rgba.rgb, top_fill_a);

    // Top bar overlay color on top of background
    let top_bar_mask = fill_mask * in_top * visibility;
    color = composite(color, fp.top_bar_rgba.rgb, top_bar_mask * fp.top_bar_rgba.a);

    // Top bar bottom border
    let border_th = fp.border_thickness * scale;
    let top_bar_border_local = top_local_y - (top_bar_h - border_th);
    let top_bar_border_mask = (1.0 - smoothstep(0.0, border_th, abs(top_bar_border_local)))
        * step(0.0, top_bar_border_local)
        * in_top
        * visibility;
    let border_a = top_bar_border_mask * fp.top_bar_border_rgba.a * fill_mask;
    color = composite(color, fp.top_bar_border_rgba.rgb, border_a);

    // Close button
    let close_center = vec2<f32>(
        center.x - half_ext.x + (fp.close_margin + fp.close_radius) * scale,
        center.y - half_ext.y + (fp.close_margin + fp.close_radius) * scale,
    );
    let close_local = pos - close_center;
    let close_dist = sd_circle(close_local, fp.close_radius * scale);
    let close_mask = coverage(close_dist, aa) * visibility * fill_mask;

    let is_hover = fp.close_hovered;
    let is_press = fp.close_pressed;
    let close_bg = mix(
        fp.close_rgba,
        vec4<f32>(fp.close_rgba.rgb * 0.6, fp.close_rgba.a),
        is_press,
    );
    let close_alpha = close_mask * close_bg.a * visibility * fill_mask;
    color = composite(color, close_bg.rgb, close_alpha);

    // Close button X icon — matching chrome window controls
    let x_sz = 2.5 * scale;
    let x_dist = min(
        sd_segment(close_local, vec2<f32>(-x_sz, -x_sz), vec2<f32>(x_sz, x_sz)),
        sd_segment(close_local, vec2<f32>(-x_sz, x_sz), vec2<f32>(x_sz, -x_sz)),
    );
    let x_mask = coverage(x_dist - scale, aa) * is_hover * visibility * fp.close_icon_rgba.a;
    color = composite(color, fp.close_icon_rgba.rgb, x_mask);

    // Resize grip icon: 3 rows of dots (1, 2, 3), right-aligned at bottom-right corner
    let icon_padding = 6.0 * scale;
    let icon_anchor = vec2<f32>(
        center.x + half_ext.x - icon_padding,
        center.y + half_ext.y - icon_padding,
    );
    let dot_spacing = 3.0 * scale;
    let dot_radius = 1.3 * scale;
    var dot_dist = 1e10;
    dot_dist = min(dot_dist, sd_circle(pos - icon_anchor, dot_radius));
    dot_dist = min(dot_dist, sd_circle(pos - (icon_anchor - vec2(dot_spacing, 0.0)), dot_radius));
    dot_dist = min(dot_dist, sd_circle(pos - (icon_anchor - vec2(2.0 * dot_spacing, 0.0)), dot_radius));
    dot_dist = min(dot_dist, sd_circle(pos - (icon_anchor - vec2(0.0, dot_spacing)), dot_radius));
    dot_dist = min(dot_dist, sd_circle(pos - (icon_anchor - vec2(dot_spacing, dot_spacing)), dot_radius));
    dot_dist = min(dot_dist, sd_circle(pos - (icon_anchor - vec2(0.0, 2.0 * dot_spacing)), dot_radius));
    let icon_mask = coverage(dot_dist, aa) * visibility * fill_mask;
    color = composite(color, fp.resize_icon_rgba.rgb, icon_mask * fp.resize_icon_rgba.a);

    // Border
    let border_aa = fp.border_thickness * scale;
    let border_mask = 1.0 - smoothstep(0.0, border_aa, abs(dist));
    let border_a2 = border_mask * fp.border_rgba.a * visibility;
    color = composite(color, fp.border_rgba.rgb, border_a2);

    // Shadow — smooth gradient fade at top, lower alpha
    let shadow_softness = fp.shadow_softness * scale;
    let outside = max(dist, 0.0);
    let shadow_mask = (1.0 - smoothstep(0.0, shadow_softness, outside)) * visibility;
    let top_fade = smoothstep(center.y - half_ext.y, center.y - half_ext.y + 12.0 * scale, pos.y);
    color = composite(color, fp.shadow_rgba.rgb, shadow_mask * fp.shadow_rgba.a * 0.25 * top_fade);

    // Clip to window corners
    let window_radius = fp.window_radius * scale;
    let window_center = pos - (screen.resolution * 0.5);
    let window_half = screen.resolution * 0.5;
    let window_dist = sd_rounded_box(window_center, window_half, window_radius);
    let window_mask = 1.0 - smoothstep(-aa, aa, window_dist);
    color.a = color.a * window_mask;

    return color;
}
