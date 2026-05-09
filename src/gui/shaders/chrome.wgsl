struct StateUniform {
    background_rgba: vec4<f32>,
    mouse_position: vec2<f32>,
    resolution: vec2<f32>,
    window_radius: f32,
    scale_factor: f32,
    left_is_pressed: f32,
    show_buttons: f32,
    _padding: vec3<f32>,
    show_decorations: f32,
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

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> state: StateUniform;

@group(0) @binding(1)
var<uniform> button: ButtonUniform;

@group(0) @binding(2)
var<uniform> toolbar: ToolbarUniform;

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

    let centered_p = p - (res * 0.5);
    let half_res = res * 0.5;
    let r_pixel = state.window_radius * s;

    let dist_to_window_edge = sd_rounded_box(centered_p, half_res, r_pixel);
    let window_mask = 1.0 - smoothstep(-0.7, 0.7, dist_to_window_edge);

    let toolbar_height = toolbar.height * s;
    let toolbar_border_th = toolbar.border_thickness * s;
    let toolbar_mask = (1.0 - step(toolbar_height, p.y)) * state.show_decorations;
    let toolbar_border_mask = step(toolbar_height - toolbar_border_th, p.y) * toolbar_mask;

    let margin = button.margin * s;
    let radius = button.radius * s;
    let spacing = button.spacing * s;
    let margin_radius = margin + radius;

    let buttons_hover_max_x = margin + (2.0 * radius) + (2.0 * spacing);
    let buttons_hover_max_y = margin + (2.0 * radius);
    let buttons_hover = step(margin, state.mouse_position.x) * step(state.mouse_position.x, buttons_hover_max_x) * 
                       step(margin, state.mouse_position.y) * step(state.mouse_position.y, buttons_hover_max_y) *
                       state.show_buttons;

    let toolbar_color = mix(toolbar.rgba, toolbar.border_rgba, toolbar_border_mask);
    color = mix(color, toolbar_color, toolbar_mask * toolbar_color.a);

    // Render window buttons.
    for (var i = 0; i < 3; i++) {
        let center = vec2<f32>(margin_radius + (f32(i) * spacing), margin_radius);
        let dist = sd_circle(p - center, radius);

        let circle_mask = (1.0 - smoothstep(-0.6, 0.6, dist)) * state.show_buttons;

        let mouse_dist = sd_circle(state.mouse_position - center, radius);
        let is_over_button = 1.0 - step(0.0, mouse_dist);

        let click_mask = is_over_button * step(0.5, state.left_is_pressed);

        var btn_color = button.rgba;
        btn_color.a = btn_color.a * mix(1.0, 0.6, click_mask);

        let lp = p - center;
        let sz = 2.5 * s;
        let th = 1.0 * s;

        let icon_close = min(sd_segment(lp, vec2(-sz), vec2(sz)), sd_segment(lp, vec2(-sz, sz), vec2(sz, -sz)));

        let icon_minimize = sd_segment(lp, vec2(-sz, 0.0), vec2(sz, 0.0));

        let icon_maximize_diag = sd_segment(lp, vec2(-sz, sz), vec2(sz, -sz));
        let icon_maximize_cap1 = min(sd_segment(lp, vec2(-sz, sz), vec2(-sz + 2.5 * s, sz)), sd_segment(lp, vec2(-sz, sz), vec2(-sz, sz - 2.5 * s)));
        let icon_maximize_cap2 = min(sd_segment(lp, vec2(sz, -sz), vec2(sz - 2.5 * s, -sz)), sd_segment(lp, vec2(sz, -sz), vec2(sz, -sz + 2.5 * s)));
        let icon_maximize = min(icon_maximize_diag, min(icon_maximize_cap1, icon_maximize_cap2));

        let icon = select(select(icon_maximize, icon_minimize, i == 1), icon_close, i == 0);
        let icon_mask = (1.0 - smoothstep(th - 0.5, th + 0.5, icon)) * buttons_hover;

        let btn = mix(btn_color, vec4<f32>(0.0, 0.0, 0.0, 0.4), icon_mask);
        color = mix(color, btn, circle_mask * btn.a);
    }

    // Render window radius.
    color.a = color.a * window_mask;

    return color;
}
