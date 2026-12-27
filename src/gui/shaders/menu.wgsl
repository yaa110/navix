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
    corner_radii: vec4<f32>,
    button_bounds: vec4<f32>,
    button_rgba: vec4<f32>,
    backdrop_rgba: vec4<f32>,
    secondary_button_bounds: vec4<f32>,
    secondary_button_rgba: vec4<f32>,
    primary_button_bounds: vec4<f32>,
    primary_button_rgba: vec4<f32>,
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

// Per-corner variant: r = (top-left, top-right, bottom-right, bottom-left).
// Framebuffer y grows downward.
fn sd_rounded_box_corners(p: vec2<f32>, b: vec2<f32>, r: vec4<f32>) -> f32 {
    let rx = select(r.x, r.y, p.x > 0.0);
    let rb = select(r.w, r.z, p.x > 0.0);
    let rad = select(rx, rb, p.y > 0.0);
    let q = abs(p) - b + rad;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - rad;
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
    let corner_radii = menu.corner_radii * scale;
    let local_pos = pos - center;
    let dist = sd_rounded_box_corners(local_pos, half_ext, corner_radii);
    let visibility = menu.is_visible;

    let fill_mask = coverage(dist, aa);

    // Optional full-viewport modal backdrop behind the dialog (e.g. Shortcuts).
    let backdrop_a = menu.backdrop_rgba.a * visibility;
    var color = composite(vec4<f32>(0.0), menu.backdrop_rgba.rgb, backdrop_a);

    // Shadow (strictly outside the fill, rendered above the backdrop)
    let shadow_softness = menu.shadow_softness * scale;
    let outside = max(dist, 0.0);
    let shadow_mask = (1.0 - smoothstep(0.0, shadow_softness, outside)) * (1.0 - fill_mask) * visibility;
    color = composite(color, menu.shadow_rgba.rgb, shadow_mask * menu.shadow_rgba.a * 0.52);

    // Fill
    let fill_a = fill_mask * menu.rgba.a * visibility;
    color = composite(color, menu.rgba.rgb, fill_a);

    // Toast action button (accent pill; hidden when alpha is 0).
    let btn = menu.button_bounds * scale;
    let btn_center = btn.xy + btn.zw * 0.5;
    let btn_dist = sd_rounded_box(pos - btn_center, btn.zw * 0.5, 6.0 * scale);
    let btn_mask = coverage(btn_dist, aa) * menu.button_rgba.a * visibility;
    color = composite(color, menu.button_rgba.rgb, btn_mask);

    // Close-confirm pill buttons, rendered analytically so curved edges stay smooth.
    let secondary = menu.secondary_button_bounds * scale;
    let secondary_center = secondary.xy + secondary.zw * 0.5;
    let secondary_dist = sd_rounded_box(
        pos - secondary_center,
        secondary.zw * 0.5,
        secondary.w * 0.5,
    );
    let secondary_mask = coverage(secondary_dist, aa) * menu.secondary_button_rgba.a * visibility;
    color = composite(color, menu.secondary_button_rgba.rgb, secondary_mask);

    let primary = menu.primary_button_bounds * scale;
    let primary_center = primary.xy + primary.zw * 0.5;
    let primary_dist = sd_rounded_box(pos - primary_center, primary.zw * 0.5, primary.w * 0.5);
    let primary_mask = coverage(primary_dist, aa) * menu.primary_button_rgba.a * visibility;
    color = composite(color, menu.primary_button_rgba.rgb, primary_mask);

    // Hover
    let hover_bounds = menu.hover_bounds * scale;
    let hover_center = hover_bounds.xy + hover_bounds.zw * 0.5;
    let hover_local = local_pos - (hover_center - center);
    let hover_dist = sd_rounded_box(hover_local, hover_bounds.zw * 0.5, 6.0 * scale);
    let is_hover_active = step(0.1, menu.hover_bounds.z);
    let hover_mask = coverage(hover_dist, aa) * is_hover_active * fill_mask * visibility;
    color = composite(color, menu.hover_rgba.rgb, hover_mask * menu.hover_rgba.a);

    // Border
    let border_aa = menu.border_thickness * scale;
    let border_mask = 1.0 - smoothstep(0.0, border_aa, abs(dist));
    let border_a = border_mask * menu.border_rgba.a * visibility;
    color = composite(color, menu.border_rgba.rgb, border_a);

    return color;
}
