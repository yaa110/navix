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
    index_rgba: vec4<f32>,
    pinned_index_rgba: vec4<f32>,
    toolbar_bg_rgba: vec4<f32>,
    scrollbar_is_visible: f32,
    border_radius: f32,
    close_icon_size: f32,
    close_bg_size: f32,
    close_bg_radius: f32,
    close_padding_right: f32,
    border_thickness: f32,
    splitter_height: f32,
    splitter_thickness: f32,
    hover_inset: f32,
    hover_radius: f32,
    _padding: f32,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(0) @binding(1) var<uniform> tab: TabUniform;

struct VertexInput {
    @builtin(vertex_index) vertex_index: u32,
    // x: is_selected, y: is_hovered, z: close_hovered, w: splitter_right_visible
    @location(0) state: vec4<f32>,
    @location(1) origin: vec2<f32>,
    @location(2) size: vec2<f32>,
    // x: is_pinned, y: reserved
    @location(3) flags: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) state: vec4<f32>,
    @location(1) local: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) flags: vec2<f32>,
};

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_tab(p_in: vec2<f32>, half_size: vec2<f32>, top_radius: f32, bottom_radius: f32, is_selected: f32) -> f32 {
    let p = vec2<f32>(abs(p_in.x), p_in.y);
    let p_abs = vec2<f32>(p.x, abs(p.y));
    let is_top = step(p.y, 0.0);

    // Unselected tab shape
    let q_unsel = p_abs - half_size;
    let q_r_unsel = q_unsel + vec2<f32>(top_radius);
    let rounded_unsel = min(max(q_r_unsel.x, q_r_unsel.y), 0.0) + length(max(q_r_unsel, vec2<f32>(0.0))) - top_radius;
    let plain_unsel = min(max(q_unsel.x, q_unsel.y), 0.0) + length(max(q_unsel, vec2<f32>(0.0)));
    let d_unselected = mix(plain_unsel, rounded_unsel, is_top);

    // Selected tab shape (with bottom flares)
    let w_sel = max(0.0, half_size.x - bottom_radius);
    let q_sel = p_abs - vec2<f32>(w_sel, half_size.y);
    let q_r_sel = q_sel + vec2<f32>(top_radius);
    let rounded_sel = min(max(q_r_sel.x, q_r_sel.y), 0.0) + length(max(q_r_sel, vec2<f32>(0.0))) - top_radius;
    let plain_sel = min(max(q_sel.x, q_sel.y), 0.0) + length(max(q_sel, vec2<f32>(0.0)));
    let d_main_sel = mix(plain_sel, rounded_sel, is_top);

    let flare_center = vec2<f32>(half_size.x, half_size.y - bottom_radius);
    let d_flare = bottom_radius - length(flare_center - p);

    let is_bottom_flare = step(half_size.y - bottom_radius, p.y) * (1.0 - tab.scrollbar_is_visible);
    let d_selected = mix(d_main_sel, min(d_main_sel, d_flare), is_bottom_flare);

    return mix(d_unselected, d_selected, is_selected);
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    let quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(1.0, 0.0),
    );

    let c = quad[in.vertex_index];
    let pos_px = in.origin + c * in.size;
    let ndc = (pos_px / screen.resolution) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);

    var out: VertexOutput;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.state = in.state;
    out.local = c * in.size;
    out.size = in.size;
    out.flags = in.flags;

    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let s = screen.scale_factor;
    let is_selected = in.state.x;
    let is_hovered = in.state.y;
    let is_pinned = in.flags.x;
    let not_pinned = 1.0 - is_pinned;
    let close_hovered = in.state.z * not_pinned;
    let splitter_right = in.state.w;
    let close_visible = max(is_selected, is_hovered) * not_pinned;

    let half_size = in.size * 0.5;
    let p = in.local - half_size;
    let top_radius = tab.border_radius * s;
    let bottom_radius = top_radius * 0.5;

    // Body
    let dist = sd_tab(p, half_size, top_radius, bottom_radius, 1.0);
    let body_mask_sel = (1.0 - smoothstep(-0.6, 0.6, dist)) * is_selected;

    let hover_only = is_hovered * (1.0 - is_selected);
    let inset = tab.hover_inset * s;
    let hover_half = max(half_size - vec2<f32>(inset), vec2<f32>(0.0));
    let dist_hov = sd_rounded_box(p, hover_half, tab.hover_radius * s);
    let body_mask_hov = (1.0 - smoothstep(-0.6, 0.6, dist_hov)) * hover_only;

    let body_color = mix(mix(tab.normal_rgba, tab.hover_rgba, hover_only), tab.selected_rgba, is_selected);
    let body_mask = max(body_mask_sel, body_mask_hov);
    let body_a = body_color.a * body_mask;
    var color = vec4<f32>(body_color.rgb * body_a, body_a);

    // Selected Border
    let th = tab.border_thickness * s;
    let inner_mask = 1.0 - smoothstep(-th - 0.6, -th + 0.6, dist);
    let edge_mask = clamp(body_mask_sel - inner_mask, 0.0, 1.0);

    let w_sel = max(0.0, half_size.x - bottom_radius);
    let suppress_bottom = step(abs(p.x), w_sel) * step(in.size.y - th, in.local.y);
    let border_mask = edge_mask * (1.0 - suppress_bottom * (1.0 - tab.scrollbar_is_visible));

    let bc = tab.border_selected_rgba;
    color = mix(color, vec4<f32>(bc.rgb * bc.a, bc.a), border_mask);

    // Splitter
    let sp_th = max(tab.splitter_thickness * s, 1.0);
    let sp_h = tab.splitter_height * s;
    let sp_cx = in.size.x - sp_th * 0.5;
    let sp_cy = in.size.y * 0.5;
    let sp_lp = vec2<f32>(in.local.x - sp_cx, in.local.y - sp_cy);
    let sp_dist = sd_rounded_box(sp_lp, vec2<f32>(sp_th * 0.5, sp_h * 0.5), 0.0);
    let sp_mask = (1.0 - smoothstep(-0.5, 0.5, sp_dist)) * splitter_right;

    let sp = tab.hover_rgba;
    color = mix(color, vec4<f32>(sp.rgb * sp.a, sp.a), sp_mask);

    // Close Button (hidden on pinned tabs)
    let icon_size = tab.close_icon_size * s;
    let bg_size = tab.close_bg_size * s;
    let pad_right = tab.close_padding_right * s;
    let center = vec2<f32>(in.size.x - pad_right - bg_size * 0.5, in.size.y * 0.5);
    let lp = in.local - center;

    // Close background
    let bg_half = vec2<f32>(bg_size * 0.5);
    let bg_dist = sd_rounded_box(lp, bg_half, tab.close_bg_radius * s);
    let bg_mask = (1.0 - smoothstep(-0.6, 0.6, bg_dist)) * close_hovered;
    let bg_c = tab.close_hover_rgba;
    color = mix(color, vec4<f32>(bg_c.rgb * bg_c.a, bg_c.a), bg_mask);

    // Close icon (X)
    let icon_half = icon_size * 0.5;
    let stroke = max(1.0 * s, 1.0);
    let d_x1 = sd_segment(lp, vec2<f32>(-icon_half), vec2<f32>(icon_half));
    let d_x2 = sd_segment(lp, vec2<f32>(-icon_half, icon_half), vec2<f32>(icon_half, -icon_half));
    let icon_mask = (1.0 - smoothstep(stroke - 0.5, stroke + 0.5, min(d_x1, d_x2))) * close_visible;
    let ic = tab.close_icon_rgba;
    color = mix(color, vec4<f32>(ic.rgb * ic.a, ic.a), icon_mask);

    return color;
}

@vertex
fn vs_fade(in: VertexInput) -> VertexOutput {
    let quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(1.0, 0.0),
    );

    let c = quad[in.vertex_index];
    let pos_px = in.origin + c * in.size;
    let ndc = (pos_px / screen.resolution) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);

    var out: VertexOutput;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.state = in.state;
    out.local = c;
    out.size = in.size;
    out.flags = in.flags;
    return out;
}

@fragment
fn fs_fade(in: VertexOutput) -> @location(0) vec4<f32> {
    let alpha = mix(in.local.x, 1.0 - in.local.x, in.state.x);
    let shifted_alpha = 1.0 - pow(1.0 - alpha, 2.0);
    let eased_alpha = smoothstep(0.0, 1.0, shifted_alpha);

    let is_border = step(in.size.y - tab.border_thickness * screen.scale_factor, in.local.y * in.size.y);
    let base_color = mix(tab.toolbar_bg_rgba, tab.border_selected_rgba, is_border);

    let final_alpha = base_color.a * eased_alpha;
    return vec4<f32>(base_color.rgb * final_alpha, final_alpha);
}
