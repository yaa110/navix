struct ScreenUniform {
    resolution: vec2<f32>,
    scale_factor: f32,
    _padding: f32,
};

struct MenuUniform {
    rgba: vec4<f32>,
    border_rgba: vec4<f32>,
    shadow_rgba: vec4<f32>,
    hover_rgba: vec4<f32>,
    text_rgba: vec4<f32>,
    bounds: vec4<f32>,
    hover_bounds: vec4<f32>,
    is_visible: f32,
    radius: f32,
    border_thickness: f32,
    shadow_softness: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(0) @binding(1) var<uniform> menu: MenuUniform;

// Anti-alias half-width in logical pixels.
const AA: f32 = 0.5;

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
}

// Composite src over dst (both premultiplied alpha). Returns premultiplied.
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
    let bounds = menu.bounds * scale;
    let center = bounds.xy + bounds.zw * 0.5;
    let half_ext = bounds.zw * 0.5;
    let radius = menu.radius * scale;
    let local_pos = pos - center;
    let dist = sd_rounded_box(local_pos, half_ext, radius);
    let visibility = menu.is_visible;

    // Fill
    let fill_mask = coverage(dist, aa);
    let fill_a = fill_mask * menu.rgba.a * visibility;
    var color = composite(vec4<f32>(0.0), menu.rgba.rgb, fill_a);

    // Hover
    let hover_bounds = menu.hover_bounds * scale;
    let hover_center = hover_bounds.xy + hover_bounds.zw * 0.5;
    let hover_local = local_pos - (hover_center - center);
    let hover_dist = sd_rounded_box(hover_local, hover_bounds.zw * 0.5, 4.0 * scale);
    let is_hover_active = step(0.1, menu.hover_bounds.z);
    let hover_mask = coverage(hover_dist, aa) * is_hover_active * fill_mask * visibility;
    color = composite(color, menu.hover_rgba.rgb, hover_mask * menu.hover_rgba.a);

    // Border
    let border_aa = menu.border_thickness * scale;
    let border_mask = 1.0 - smoothstep(0.0, border_aa, abs(dist));
    let border_a = border_mask * menu.border_rgba.a * visibility;
    color = composite(color, menu.border_rgba.rgb, border_a);

    // Shadow (strictly outside the fill so it never darkens the menu interior)
    let shadow_softness = menu.shadow_softness * scale;
    let outside = max(dist, 0.0);
    let shadow_mask = (1.0 - smoothstep(0.0, shadow_softness, outside)) * (1.0 - fill_mask) * visibility;
    color = composite(color, menu.shadow_rgba.rgb, shadow_mask * menu.shadow_rgba.a * 0.45);

    return color;
}
