struct StateUniform {
    background_rgba: vec4<f32>,
    mouse_position: vec2<f32>,
    resolution: vec2<f32>,
    _padding: vec2<f32>,
    window_radius: f32,
    scale_factor: f32,
    left_is_pressed: f32,
    native_decorations: f32,
    custom_buttons: f32,
    show_toolbar: f32,
};

struct ButtonUniform {
    rgba: vec4<f32>,
    radius: f32,
    margin: f32,
    spacing: f32,
    _padding: f32,
};

struct ToolbarUniform {
    rgba: vec4<f32>,
    border_rgba: vec4<f32>,
    height: f32,
    border_thickness: f32,
    _padding: vec2<f32>,
};

struct OverflowUniform {
    icon_rgba: vec4<f32>,
    hover_rgba: vec4<f32>,
    size: f32,
    margin_right: f32,
    line_thickness: f32,
    line_width: f32,
    line_gap: f32,
    hover_radius: f32,
    _padding: vec2<f32>,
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
    @builtin(position) clip_position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> state: StateUniform;
@group(0) @binding(1) var<uniform> button: ButtonUniform;
@group(0) @binding(2) var<uniform> toolbar: ToolbarUniform;
@group(0) @binding(3) var<uniform> overflow: OverflowUniform;
@group(0) @binding(4) var<uniform> menu: MenuUniform;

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

fn window_mask(p: vec2<f32>, res: vec2<f32>, s: f32) -> f32 {
    let centered_p = p - (res * 0.5);
    let half_res = res * 0.5;
    let r_pixel = state.window_radius * s;
    let dist_to_window_edge = sd_rounded_box(centered_p, half_res, r_pixel);
    return 1.0 - smoothstep(-0.7, 0.7, dist_to_window_edge);
}

fn toolbar_color(color: vec4<f32>, py: f32, s: f32) -> vec4<f32> {
    let height = toolbar.height * s;
    let border_th = toolbar.border_thickness * s;
    let mask = (1.0 - step(height, py)) * state.show_toolbar;
    let border_mask = step(height - border_th, py) * mask;
    let toolbar_color = mix(toolbar.rgba, toolbar.border_rgba, border_mask);
    let cov = mask * toolbar_color.a;
    return vec4<f32>(mix(color.rgb, toolbar_color.rgb, cov), cov + color.a * (1.0 - cov));
}

fn overflow_masks(p: vec2<f32>, s: f32, res_x: f32) -> vec2<f32> {
    let center = vec2<f32>(res_x - overflow.margin_right * s, (toolbar.height * s) / 2.0);
    let lp = p - center;

    let half_size = vec2<f32>(overflow.size * s);
    let radius = overflow.hover_radius * s;

    let mouse_dist = sd_rounded_box(state.mouse_position - center, half_size, radius);

    let hover_mask = (1.0 - step(0.0, mouse_dist)) * (1.0 - smoothstep(-0.6, 0.6, sd_rounded_box(lp, half_size, radius))) * state.show_toolbar;

    let th = overflow.line_thickness * s;
    let w = overflow.line_width * s;
    let gap = overflow.line_gap * s;

    let top_line = sd_segment(lp - vec2<f32>(0.0, -gap), vec2<f32>(-w, 0.0), vec2<f32>(w, 0.0));
    let mid_line = sd_segment(lp, vec2<f32>(-w, 0.0), vec2<f32>(w, 0.0));
    let bot_line = sd_segment(lp - vec2<f32>(0.0, gap), vec2<f32>(-w, 0.0), vec2<f32>(w, 0.0));

    return vec2<f32>(hover_mask, (1.0 - smoothstep(th - 0.5, th + 0.5, min(mid_line, min(top_line, bot_line)))) * state.show_toolbar);
}

fn buttons_hover_mask(s: f32, margin: f32, radius: f32, spacing: f32) -> f32 {
    let hover_max_x = margin + (2.0 * radius) + (2.0 * spacing);
    let hover_max_y = margin + (2.0 * radius);
    return step(margin, state.mouse_position.x) * step(state.mouse_position.x, hover_max_x) * 
           step(margin, state.mouse_position.y) * step(state.mouse_position.y, hover_max_y) *
           state.custom_buttons;
}

fn button_color(color: vec4<f32>, p: vec2<f32>, i: i32, s: f32, margin_radius: f32, radius: f32, spacing: f32, buttons_hover: f32) -> vec4<f32> {
    let center = vec2<f32>(margin_radius + f32(i) * spacing, margin_radius);
    let dist = sd_circle(p - center, radius);
    let circle_mask = (1.0 - smoothstep(-0.6, 0.6, dist)) * state.custom_buttons;

    let mouse_dist = sd_circle(state.mouse_position - center, radius);
    let is_over_button = 1.0 - step(0.0, mouse_dist);
    let click_mask = is_over_button * step(0.5, state.left_is_pressed);

    let lp = p - center;
    let sz = 2.5 * s;
    let th = 1.0 * s;

    let icon_maximize_diag = sd_segment(lp, vec2(-sz, sz), vec2(sz, -sz));
    let icon_maximize_cap1 = min(sd_segment(lp, vec2(-sz, sz), vec2(-sz + 2.5 * s, sz)), sd_segment(lp, vec2(-sz, sz), vec2(-sz, sz - 2.5 * s)));
    let icon_maximize_cap2 = min(sd_segment(lp, vec2(sz, -sz), vec2(sz - 2.5 * s, -sz)), sd_segment(lp, vec2(sz, -sz), vec2(sz, -sz + 2.5 * s)));
    let icon_maximize = min(icon_maximize_diag, min(icon_maximize_cap1, icon_maximize_cap2));
    let icon_close = min(sd_segment(lp, vec2(-sz), vec2(sz)), sd_segment(lp, vec2(-sz, sz), vec2(sz, -sz)));
    let icon_minimize = sd_segment(lp, vec2(-sz, 0.0), vec2(sz, 0.0));
    let icon = select(
        select(icon_maximize, icon_minimize, i == 1),
        icon_close, i == 0,
    );
    let icon_mask = (1.0 - smoothstep(th - 0.5, th + 0.5, icon)) * buttons_hover;

    let btn_rgb = mix(button.rgba.rgb, vec3<f32>(0.0), icon_mask);
    let btn_alpha = button.rgba.a * mix(1.0, 0.6, click_mask);

    let cov = circle_mask * btn_alpha;
    let rgb = mix(color.rgb, btn_rgb, cov);
    let alpha = cov + color.a * (1.0 - cov);

    return vec4<f32>(rgb, alpha);
}

fn menu_color(color: vec4<f32>, p: vec2<f32>, s: f32) -> vec4<f32> {
    let bounds = menu.bounds * s;
    let center = bounds.xy + bounds.zw * 0.5;
    let half_size = bounds.zw * 0.5;
    let radius = menu.radius * s;
    let lp = p - center;
    let dist = sd_rounded_box(lp, half_size, radius);

    var rgb = color.rgb;

    // Shadow.
    let shadow_softness = menu.shadow_softness * s;
    let shadow_mask = (1.0 - smoothstep(-shadow_softness, shadow_softness, dist)) * 0.4 * menu.is_visible;
    rgb = mix(rgb, menu.shadow_rgba.rgb, shadow_mask * menu.shadow_rgba.a);

    // Body fill.
    let fill_mask = (1.0 - smoothstep(-0.6, 0.6, dist)) * menu.is_visible;
    rgb = mix(rgb, menu.rgba.rgb, fill_mask * menu.rgba.a);

    // Hover row (only inside the body).
    let hover_bounds = menu.hover_bounds * s;
    let hover_lp = p - (hover_bounds.xy + hover_bounds.zw * 0.5);
    let hover_dist = sd_rounded_box(hover_lp, hover_bounds.zw * 0.5, 4.0 * s);
    let hover_mask = (1.0 - smoothstep(-0.6, 0.6, hover_dist)) * step(0.1, menu.hover_bounds.z);
    rgb = mix(rgb, menu.hover_rgba.rgb, hover_mask * menu.hover_rgba.a * fill_mask);

    // Border.
    let border_mask = (1.0 - smoothstep(0.0, 1.0 * s, abs(dist))) * menu.is_visible;
    rgb = mix(rgb, menu.border_rgba.rgb, border_mask * menu.border_rgba.a);

    return vec4<f32>(rgb, color.a);
}

@vertex
fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(in_vertex_index & 1u) << 2u) - 1.0;
    let y = f32(i32(in_vertex_index & 2u) << 1u) - 1.0;
    out.clip_position = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var color = state.background_rgba;
    let res = state.resolution;
    let s = state.scale_factor;
    let p = in.clip_position.xy;

    // Render toolbar.
    color = toolbar_color(color, p.y, s);

    // Render overflow button.
    let overflow_masks = overflow_masks(p, s, res.x);
    let hover_cov = overflow_masks.x * overflow.hover_rgba.a;
    color = vec4<f32>(mix(color.rgb, overflow.hover_rgba.rgb, hover_cov), hover_cov + color.a * (1.0 - hover_cov));
    let icon_cov = overflow_masks.y * overflow.icon_rgba.a;
    color = vec4<f32>(mix(color.rgb, overflow.icon_rgba.rgb, icon_cov), icon_cov + color.a * (1.0 - icon_cov));

    // Render window buttons.
    let margin = button.margin * s;
    let radius = button.radius * s;
    let spacing = button.spacing * s;
    let margin_radius = margin + radius;
    let buttons_hover = buttons_hover_mask(s, margin, radius, spacing);
    for (var i = 0; i < 3; i++) {
        color = button_color(color, p, i, s, margin_radius, radius, spacing, buttons_hover);
    }

    // Render menu.
    color = menu_color(color, p, s);

    // Render window radius if not native_decorations.
    let alpha = color.a * mix(window_mask(p, res, s), 1.0, state.native_decorations);
    return vec4<f32>(color.rgb * alpha, alpha);
}
