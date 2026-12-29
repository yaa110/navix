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
    splitter_opacity: f32,
    hover_inset: f32,
    hover_radius: f32,
    // 0.0 = top, 1.0 = left, 2.0 = bottom, 3.0 = right
    orientation: f32,
    _padding0: f32,
    _padding1: f32,
    _padding2: f32,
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

// Anti-alias half-width in logical pixels.
const AA: f32 = 0.5;

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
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

fn sd_tab(local_pos: vec2<f32>, half_ext: vec2<f32>, top_radius: f32, bottom_radius: f32, is_selected: f32) -> f32 {
    let p = vec2<f32>(abs(local_pos.x), local_pos.y);
    let p_abs = vec2<f32>(p.x, abs(p.y));
    let is_top = step(p.y, 0.0);

    // Unselected tab shape: full-width, top-only rounding
    let q_unsel = p_abs - half_ext;
    let q_r_unsel = q_unsel + vec2<f32>(top_radius);
    let d_rounded_unsel = min(max(q_r_unsel.x, q_r_unsel.y), 0.0) + length(max(q_r_unsel, vec2(0.0))) - top_radius;
    let d_plain_unsel = min(max(q_unsel.x, q_unsel.y), 0.0) + length(max(q_unsel, vec2(0.0)));
    let d_unselected = mix(d_plain_unsel, d_rounded_unsel, is_top);

    // Selected tab shape: inset width for bottom flares
    let w_sel = max(0.0, half_ext.x - bottom_radius);
    let q_sel = p_abs - vec2<f32>(w_sel, half_ext.y);
    let q_r_sel = q_sel + vec2<f32>(top_radius);
    let d_rounded_sel = min(max(q_r_sel.x, q_r_sel.y), 0.0) + length(max(q_r_sel, vec2(0.0))) - top_radius;
    let d_plain_sel = min(max(q_sel.x, q_sel.y), 0.0) + length(max(q_sel, vec2(0.0)));
    let d_main_sel = mix(d_plain_sel, d_rounded_sel, is_top);

    let flare_center = vec2<f32>(half_ext.x, half_ext.y - bottom_radius);
    let d_flare = bottom_radius - length(flare_center - p);

    let is_bottom_flare = step(half_ext.y - bottom_radius, p.y) * (1.0 - tab.scrollbar_is_visible);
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
    let scale = screen.scale_factor;
    let aa = AA * scale;
    let is_selected = in.state.x;
    let is_hovered = in.state.y;
    let is_pinned = in.flags.x;
    let is_left = tab.orientation >= 0.5 && tab.orientation < 1.5;
    let is_bottom = tab.orientation >= 1.5 && tab.orientation < 2.5;
    let is_right = tab.orientation >= 2.5;
    let is_vertical = is_left || is_right;
    let allow_close = max(1.0 - is_pinned, select(0.0, 1.0, is_vertical));
    let close_hovered = in.state.z * allow_close;
    let splitter_right = in.state.w;
    let close_visible = max(is_selected, is_hovered) * allow_close;

    let half_ext = in.size * 0.5;
    let local_pos = in.local - half_ext;
    let top_radius = tab.border_radius * scale;
    let bottom_radius = top_radius * 0.5;

    // Body
    let hover_only = is_hovered * (1.0 - is_selected);

    // Vertical tab body.
    // Left sidebar: inset 8px on left (rounded left corners), flush right to content.
    // Right sidebar: inset 8px on right (rounded right corners), flush left to content.
    let side_inset = 8.0 * scale;
    let sel_center_x = select(
        (in.size.x - side_inset) * 0.5,
        side_inset + (in.size.x - side_inset) * 0.5,
        is_left,
    );
    let sel_half_w = max((in.size.x - side_inset) * 0.5, 0.0);
    let sel_local = vec2<f32>(in.local.x - sel_center_x, local_pos.y);
    let r_side = min(8.0 * scale, min(sel_half_w, half_ext.y));
    let is_rounded_side = select(step(0.0, sel_local.x), step(sel_local.x, 0.0), is_left);
    let q = vec2<f32>(abs(sel_local.x), abs(sel_local.y)) - vec2<f32>(sel_half_w, half_ext.y);
    let q_r = q + vec2<f32>(r_side);
    let d_round = min(max(q_r.x, q_r.y), 0.0) + length(max(q_r, vec2<f32>(0.0))) - r_side;
    let d_plain = min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0)));
    let dist_sel_v = mix(d_plain, d_round, is_rounded_side);
    let body_mask_sel_v = coverage(dist_sel_v, aa) * is_selected;
    let hov_inset_v = vec2<f32>(8.0 * scale, 2.0 * scale);
    let hov_half_v = max(half_ext - hov_inset_v, vec2<f32>(0.0));
    let dist_hov_v = sd_rounded_box(local_pos, hov_half_v, tab.hover_radius * scale);
    let body_mask_hov_v = coverage(dist_hov_v, aa) * hover_only;

    // Horizontal tab body. Bottom bar mirrors Top vertically so curves connect UP to content area.
    let tab_pos = select(local_pos, vec2<f32>(local_pos.x, -local_pos.y), is_bottom);
    let dist_h = sd_tab(tab_pos, half_ext, top_radius, bottom_radius, 1.0);
    let body_mask_sel_h = coverage(dist_h, aa) * is_selected;
    let inset = tab.hover_inset * scale;
    let hover_half_h = max(half_ext - vec2<f32>(inset), vec2<f32>(0.0));
    let dist_hov_h = sd_rounded_box(local_pos, hover_half_h, tab.hover_radius * scale);
    let body_mask_hov_h = coverage(dist_hov_h, aa) * hover_only;

    let body_mask_sel = select(body_mask_sel_h, body_mask_sel_v, is_vertical);
    let body_mask_hov = select(body_mask_hov_h, body_mask_hov_v, is_vertical);

    let body_rgb = mix(mix(tab.normal_rgba.rgb, tab.hover_rgba.rgb, hover_only), tab.selected_rgba.rgb, is_selected);
    let body_a = max(body_mask_sel, body_mask_hov) * mix(mix(tab.normal_rgba.a, tab.hover_rgba.a, hover_only), tab.selected_rgba.a, is_selected);
    var color = composite(vec4<f32>(0.0), body_rgb, body_a);

    // Splitter
    let splitter_half_w = max(tab.splitter_thickness * scale, 1.0) * 0.5;
    let splitter_half_h = tab.splitter_height * scale * 0.5;
    let splitter_local = vec2<f32>(in.local.x - (in.size.x - splitter_half_w), in.local.y - in.size.y * 0.5);
    let splitter_dist = sd_rounded_box(splitter_local, vec2<f32>(splitter_half_w, splitter_half_h), 0.0);
    let splitter_mask = coverage(splitter_dist, aa) * splitter_right;

    // Splitters use the theme's primary background color, matching selected tabs.
    color = composite(
        color,
        tab.selected_rgba.rgb,
        splitter_mask * tab.selected_rgba.a * tab.splitter_opacity,
    );

    // Close button (hidden on pinned tabs)
    let icon_size = tab.close_icon_size * scale;
    let bg_size = tab.close_bg_size * scale;
    let pad_right = tab.close_padding_right * scale;
    let center = vec2<f32>(in.size.x - pad_right - bg_size * 0.5, in.size.y * 0.5);
    let close_local = in.local - center;

    // Close background
    let bg_half = vec2<f32>(bg_size * 0.5);
    let bg_dist = sd_rounded_box(close_local, bg_half, tab.close_bg_radius * scale);
    let bg_mask = coverage(bg_dist, aa) * close_hovered;

    color = composite(color, tab.close_hover_rgba.rgb, bg_mask * tab.close_hover_rgba.a);

    // Close icon (X)
    let icon_half = icon_size * 0.5;
    let stroke = max(1.0 * scale, 1.0);
    let d_x1 = sd_segment(close_local, vec2<f32>(-icon_half), vec2<f32>(icon_half));
    let d_x2 = sd_segment(close_local, vec2<f32>(-icon_half, icon_half), vec2<f32>(icon_half, -icon_half));
    let icon_mask = coverage(min(d_x1, d_x2) - stroke, aa) * close_visible;

    color = composite(color, tab.close_icon_rgba.rgb, icon_mask * tab.close_icon_rgba.a);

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
    let is_vertical = (tab.orientation >= 0.5 && tab.orientation < 1.5) || tab.orientation >= 2.5;
    let coord = select(in.local.x, in.local.y, is_vertical);
    let alpha = mix(coord, 1.0 - coord, in.state.x);
    let eased_alpha = smoothstep(0.0, 1.0, 1.0 - pow(1.0 - alpha, 2.0));

    return composite(vec4<f32>(0.0), tab.toolbar_bg_rgba.rgb, tab.toolbar_bg_rgba.a * eased_alpha);
}
