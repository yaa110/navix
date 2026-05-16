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

struct ScrollbarUniform {
    rgba: vec4<f32>,
    thumb_rgba: vec4<f32>,
    thumb_x: f32,
    thumb_width: f32,
    track_x: f32,
    track_width: f32,
    height: f32,
    thumb_radius: f32,
    is_visible: f32,
    _padding: f32,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> state: StateUniform;
@group(0) @binding(1) var<uniform> button: ButtonUniform;
@group(0) @binding(2) var<uniform> toolbar: ToolbarUniform;
@group(0) @binding(3) var<uniform> overflow: OverflowUniform;
@group(0) @binding(4) var<uniform> menu: MenuUniform;
@group(0) @binding(5) var<uniform> tabs_scrollbar: ScrollbarUniform;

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

fn apply_window_mask(color: vec4<f32>, p: vec2<f32>, res: vec2<f32>, s: f32) -> vec4<f32> {
    let centered_p = p - (res * 0.5);
    let half_res = res * 0.5;
    let radius = state.window_radius * s;
    let dist = sd_rounded_box(centered_p, half_res, radius);
    let mask = 1.0 - smoothstep(-0.7, 0.7, dist);
    let alpha = color.a * mix(mask, 1.0, state.native_decorations);
    return vec4<f32>(color.rgb, alpha);
}

fn apply_toolbar(color: vec4<f32>, p: vec2<f32>, s: f32) -> vec4<f32> {
    let height = toolbar.height * s;
    let thickness = toolbar.border_thickness * s;
    let is_visible = state.show_toolbar;
    let mask = (1.0 - step(height, p.y)) * is_visible;
    let border_mask = step(height - thickness, p.y) * mask;
    let layer_color = mix(toolbar.rgba, toolbar.border_rgba, border_mask);
    let coverage = mask * layer_color.a;
    let rgb = mix(color.rgb, layer_color.rgb, coverage);
    let alpha = coverage + color.a * (1.0 - coverage);
    return vec4<f32>(rgb, alpha);
}

fn apply_overflow(color: vec4<f32>, p: vec2<f32>, res: vec2<f32>, s: f32) -> vec4<f32> {
    let center = vec2<f32>(res.x - overflow.margin_right * s, (toolbar.height * s) * 0.5);
    let lp = p - center;
    let mouse_p = state.mouse_position - center;
    let size = vec2<f32>(overflow.size * s);
    let radius = overflow.hover_radius * s;
    let is_visible = state.show_toolbar;

    let hover_dist = sd_rounded_box(lp, size, radius);
    let mouse_dist = sd_rounded_box(mouse_p, size, radius);
    let is_hovered = 1.0 - step(0.0, mouse_dist);
    let hover_mask = is_hovered * (1.0 - smoothstep(-0.6, 0.6, hover_dist)) * is_visible;
    let hover_cov = hover_mask * overflow.hover_rgba.a;
    var res_color = vec4<f32>(mix(color.rgb, overflow.hover_rgba.rgb, hover_cov), hover_cov + color.a * (1.0 - hover_cov));

    let th = overflow.line_thickness * s;
    let w = overflow.line_width * s;
    let gap = overflow.line_gap * s;
    let d1 = sd_segment(lp - vec2<f32>(0.0, -gap), vec2<f32>(-w, 0.0), vec2<f32>(w, 0.0));
    let d2 = sd_segment(lp, vec2<f32>(-w, 0.0), vec2<f32>(w, 0.0));
    let d3 = sd_segment(lp - vec2<f32>(0.0, gap), vec2<f32>(-w, 0.0), vec2<f32>(w, 0.0));
    let icon_dist = min(d1, min(d2, d3));
    let icon_mask = (1.0 - smoothstep(th - 0.5, th + 0.5, icon_dist)) * is_visible;
    let icon_cov = icon_mask * overflow.icon_rgba.a;
    return vec4<f32>(mix(res_color.rgb, overflow.icon_rgba.rgb, icon_cov), icon_cov + res_color.a * (1.0 - icon_cov));
}

fn apply_button(color: vec4<f32>, p: vec2<f32>, s: f32, index: f32, icon_dist: f32, buttons_hover: f32) -> vec4<f32> {
    let margin = button.margin * s;
    let radius = button.radius * s;
    let spacing = button.spacing * s;
    let margin_radius = margin + radius;
    let center = vec2<f32>(margin_radius + index * spacing, margin_radius);
    let lp = p - center;
    let mouse_lp = state.mouse_position - center;

    let dist = sd_circle(lp, radius);
    let circle_mask = (1.0 - smoothstep(-0.6, 0.6, dist)) * state.custom_buttons;

    let mouse_dist = sd_circle(mouse_lp, radius);
    let is_over = 1.0 - step(0.0, mouse_dist);
    let is_pressed = step(0.5, state.left_is_pressed);
    let click_mask = is_over * is_pressed;

    let th = 1.0 * s;
    let icon_mask = (1.0 - smoothstep(th - 0.5, th + 0.5, icon_dist)) * buttons_hover;
    let btn_rgb = mix(button.rgba.rgb, vec3<f32>(0.0), icon_mask);
    let btn_alpha = button.rgba.a * mix(1.0, 0.6, click_mask);

    let coverage = circle_mask * btn_alpha;
    let rgb = mix(color.rgb, btn_rgb, coverage);
    let alpha = coverage + color.a * (1.0 - coverage);
    return vec4<f32>(rgb, alpha);
}

fn apply_menu(color: vec4<f32>, p: vec2<f32>, s: f32) -> vec4<f32> {
    let bounds = menu.bounds * s;
    let center = bounds.xy + bounds.zw * 0.5;
    let half_size = bounds.zw * 0.5;
    let radius = menu.radius * s;
    let lp = p - center;
    let dist = sd_rounded_box(lp, half_size, radius);

    var rgb = color.rgb;
    let is_visible = menu.is_visible;
    let shadow_softness = menu.shadow_softness * s;
    let shadow_mask = (1.0 - smoothstep(-shadow_softness, shadow_softness, dist)) * 0.4 * is_visible;
    rgb = mix(rgb, menu.shadow_rgba.rgb, shadow_mask * menu.shadow_rgba.a);

    let fill_mask = (1.0 - smoothstep(-0.6, 0.6, dist)) * is_visible;
    rgb = mix(rgb, menu.rgba.rgb, fill_mask * menu.rgba.a);

    let hover_bounds = menu.hover_bounds * s;
    let hover_lp = p - (hover_bounds.xy + hover_bounds.zw * 0.5);
    let hover_dist = sd_rounded_box(hover_lp, hover_bounds.zw * 0.5, 4.0 * s);
    let is_hover_active = step(0.1, menu.hover_bounds.z);
    let hover_mask = (1.0 - smoothstep(-0.6, 0.6, hover_dist)) * is_hover_active;
    rgb = mix(rgb, menu.hover_rgba.rgb, hover_mask * menu.hover_rgba.a * fill_mask);

    let border_mask = (1.0 - smoothstep(0.0, 1.0 * s, abs(dist))) * is_visible;
    rgb = mix(rgb, menu.border_rgba.rgb, border_mask * menu.border_rgba.a);
    return vec4<f32>(rgb, color.a);
}

fn apply_scrollbar(color: vec4<f32>, p: vec2<f32>, s: f32) -> vec4<f32> {
    let top = toolbar.height * s;
    let height = tabs_scrollbar.height * s;
    let bottom = top + height;
    let in_zone = step(top, p.y) * (1.0 - step(bottom, p.y));
    let is_visible = state.show_toolbar * tabs_scrollbar.is_visible;

    // Background (full width)
    let mask = in_zone * is_visible;
    let coverage = mask * tabs_scrollbar.rgba.a;
    var rgb = mix(color.rgb, tabs_scrollbar.rgba.rgb, coverage);
    var alpha = coverage + color.a * (1.0 - coverage);

    // Thumb
    let thumb_x = (tabs_scrollbar.track_x + tabs_scrollbar.thumb_x) * s;
    let thumb_w = tabs_scrollbar.thumb_width * s;
    let cx = thumb_x + thumb_w * 0.5;
    let cy = top + height * 0.5;
    let lp = p - vec2<f32>(cx, cy);
    let half = vec2<f32>(thumb_w * 0.5, height * 0.5);
    let r = min(tabs_scrollbar.thumb_radius * s, min(half.x, half.y));
    let dist = sd_rounded_box(lp, half, r);
    let thumb_mask = (1.0 - smoothstep(-0.6, 0.6, dist)) * is_visible;
    let thumb_cov = thumb_mask * tabs_scrollbar.thumb_rgba.a;
    rgb = mix(rgb, tabs_scrollbar.thumb_rgba.rgb, thumb_cov);
    alpha = thumb_cov + alpha * (1.0 - thumb_cov);

    return vec4<f32>(rgb, alpha);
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
    let res = state.resolution;
    let s = state.scale_factor;
    var color = state.background_rgba;

    color = apply_toolbar(color, p, s);
    color = apply_scrollbar(color, p, s);
    color = apply_overflow(color, p, res, s);

    let margin = button.margin * s;
    let radius = button.radius * s;
    let spacing = button.spacing * s;
    let margin_radius = margin + radius;
    let hover_max_x = margin + (2.0 * radius) + (2.0 * spacing);
    let hover_max_y = margin + (2.0 * radius);
    let buttons_hover = step(margin, state.mouse_position.x) * step(state.mouse_position.x, hover_max_x) * 
                        step(margin, state.mouse_position.y) * step(state.mouse_position.y, hover_max_y) *
                        state.custom_buttons;

    let sz = 2.5 * s;
    let lp0 = p - vec2<f32>(margin_radius, margin_radius);
    let d_close = min(sd_segment(lp0, vec2(-sz), vec2(sz)), sd_segment(lp0, vec2(-sz, sz), vec2(sz, -sz)));
    color = apply_button(color, p, s, 0.0, d_close, buttons_hover);

    let lp1 = p - vec2<f32>(margin_radius + 1.0 * spacing, margin_radius);
    let d_min = sd_segment(lp1, vec2(-sz, 0.0), vec2(sz, 0.0));
    color = apply_button(color, p, s, 1.0, d_min, buttons_hover);

    let lp2 = p - vec2<f32>(margin_radius + 2.0 * spacing, margin_radius);
    let d_max_diag = sd_segment(lp2, vec2(-sz, sz), vec2(sz, -sz));
    let d_max_cap1 = min(sd_segment(lp2, vec2(-sz, sz), vec2(-sz + 2.5 * s, sz)), sd_segment(lp2, vec2(-sz, sz), vec2(-sz, sz - 2.5 * s)));
    let d_max_cap2 = min(sd_segment(lp2, vec2(sz, -sz), vec2(sz - 2.5 * s, -sz)), sd_segment(lp2, vec2(sz, -sz), vec2(sz, -sz + 2.5 * s)));
    let d_max = min(d_max_diag, min(d_max_cap1, d_max_cap2));
    color = apply_button(color, p, s, 2.0, d_max, buttons_hover);

    color = apply_menu(color, p, s);
    color = apply_window_mask(color, p, res, s);
    return vec4<f32>(color.rgb * color.a, color.a);
}
