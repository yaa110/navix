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

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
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
    let p = in.position.xy;
    let s = screen.scale_factor;
    let bounds = menu.bounds * s;
    let center = bounds.xy + bounds.zw * 0.5;
    let half_size = bounds.zw * 0.5;
    let radius = menu.radius * s;
    let lp = p - center;
    let dist = sd_rounded_box(lp, half_size, radius);

    var rgb = vec3<f32>(0.0);
    var alpha = 0.0;

    let shadow_softness = menu.shadow_softness * s;
    let shadow_mask = (1.0 - smoothstep(-shadow_softness, shadow_softness, dist)) * 0.4;
    let shadow_cov = shadow_mask * menu.shadow_rgba.a;
    rgb = mix(rgb, menu.shadow_rgba.rgb, shadow_cov);
    alpha = shadow_cov;

    let fill_mask = 1.0 - smoothstep(-0.6, 0.6, dist);
    let fill_cov = fill_mask * menu.rgba.a;
    rgb = mix(rgb, menu.rgba.rgb, fill_cov);
    alpha = fill_cov + alpha * (1.0 - fill_cov);

    let hover_bounds = menu.hover_bounds * s;
    let hover_lp = p - (hover_bounds.xy + hover_bounds.zw * 0.5);
    let hover_dist = sd_rounded_box(hover_lp, hover_bounds.zw * 0.5, 4.0 * s);
    let is_hover_active = step(0.1, menu.hover_bounds.z);
    let hover_mask = (1.0 - smoothstep(-0.6, 0.6, hover_dist)) * is_hover_active;
    let hover_cov = hover_mask * menu.hover_rgba.a * fill_mask;
    rgb = mix(rgb, menu.hover_rgba.rgb, hover_cov);

    let border_mask = 1.0 - smoothstep(0.0, 1.0 * s, abs(dist));
    let border_cov = border_mask * menu.border_rgba.a;
    rgb = mix(rgb, menu.border_rgba.rgb, border_cov);
    alpha = border_cov + alpha * (1.0 - border_cov);

    let final_alpha = alpha * step(0.5, menu.is_visible);
    return vec4<f32>(rgb * final_alpha, final_alpha);
}
