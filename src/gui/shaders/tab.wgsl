struct ScreenUniform {
    resolution: vec2<f32>,
    scale_factor: f32,
    _padding: f32,
};

struct TabUniform {
    normal_rgba: vec4<f32>,
    selected_rgba: vec4<f32>,
    hover_rgba: vec4<f32>,
    border_selected_rgba: vec4<f32>,
    title_normal_rgba: vec4<f32>,
    title_selected_rgba: vec4<f32>,
    title_hover_rgba: vec4<f32>,
    close_icon_rgba: vec4<f32>,
    close_hover_rgba: vec4<f32>,
    border_radius: f32,
    close_size: f32,
    close_icon_extent: f32,
    close_hover_radius: f32,
    close_padding_right: f32,
    scroll_step: f32,
    border_thickness: f32,
    _padding: f32,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(0) @binding(1) var<uniform> tab: TabUniform;

struct VertexInput {
    @builtin(vertex_index) id: u32,
    @location(0) state: vec4<f32>,
    @location(1) origin: vec2<f32>,
    @location(2) size: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) state: vec4<f32>,
    @location(1) local: vec2<f32>,
    @location(2) size: vec2<f32>,
};

fn sd_tab(p_in: vec2<f32>, half_size: vec2<f32>, top_radius: f32, bottom_radius: f32, is_selected: f32) -> f32 {
    let p = vec2<f32>(abs(p_in.x), p_in.y);
    let p_abs = vec2<f32>(p.x, abs(p.y));
    let is_top = step(p.y, 0.0);

    let q_unsel = p_abs - half_size;
    let q_r_unsel = q_unsel + vec2<f32>(top_radius, top_radius);
    let rounded_unsel = min(max(q_r_unsel.x, q_r_unsel.y), 0.0) + length(max(q_r_unsel, vec2<f32>(0.0))) - top_radius;
    let plain_unsel = min(max(q_unsel.x, q_unsel.y), 0.0) + length(max(q_unsel, vec2<f32>(0.0)));
    let d_unselected = mix(plain_unsel, rounded_unsel, is_top);

    let w_sel = max(0.0, half_size.x - bottom_radius);
    let q_sel = p_abs - vec2<f32>(w_sel, half_size.y);
    let q_r_sel = q_sel + vec2<f32>(top_radius, top_radius);
    let rounded_sel = min(max(q_r_sel.x, q_r_sel.y), 0.0) + length(max(q_r_sel, vec2<f32>(0.0))) - top_radius;
    let plain_sel = min(max(q_sel.x, q_sel.y), 0.0) + length(max(q_sel, vec2<f32>(0.0)));
    let d_main_sel = mix(plain_sel, rounded_sel, is_top);

    let C_bot = vec2<f32>(half_size.x, half_size.y - bottom_radius);
    let d_circle_solid = bottom_radius - length(C_bot - p);

    let is_bottom_flare = step(half_size.y - bottom_radius, p.y);
    let d_selected = mix(d_main_sel, min(d_main_sel, d_circle_solid), is_bottom_flare);

    return mix(d_unselected, d_selected, is_selected);
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
    );

    let c = quad[in.id];
    let pos_px = in.origin + c * in.size;
    let ndc = (pos_px / screen.resolution) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.state = in.state;
    out.local = c * in.size;
    out.size = in.size;

    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let is_selected = in.state.x;
    let color = mix(tab.normal_rgba, tab.selected_rgba, is_selected);

    let half = in.size * 0.5;
    let p = in.local - half;
    let top_radius = tab.border_radius * screen.scale_factor;
    let bottom_radius = top_radius * 0.5;

    let dist = sd_tab(p, half, top_radius, bottom_radius, is_selected);
    let body_mask = 1.0 - smoothstep(-0.6, 0.6, dist);

    let alpha = color.a * body_mask;
    let body = vec4<f32>(color.rgb * alpha, alpha);

    let th = tab.border_thickness * screen.scale_factor;
    let inner_mask = 1.0 - smoothstep(-th - 0.6, -th + 0.6, dist);
    let edge_mask = clamp(body_mask - inner_mask, 0.0, 1.0);
    let not_bottom = 1.0 - step(in.size.y - th, in.local.y);
    let border_mask = edge_mask * not_bottom * is_selected;

    let border_color = tab.border_selected_rgba;
    let border = vec4<f32>(border_color.rgb * border_color.a, border_color.a);
    return mix(body, border, border_mask);
}
