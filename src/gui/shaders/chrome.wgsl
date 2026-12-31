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
    quick_border_rgba: vec4<f32>,
    quick_border_edge: f32,
    _quick_pad0: f32,
    _quick_pad1: f32,
    _quick_pad2: f32,
};

struct ButtonUniform {
    rgba: vec4<f32>,
    icon_rgba: vec4<f32>,
    radius: f32,
    margin: f32,
    spacing: f32,
    _padding: f32,
};

struct ToolbarUniform {
    rgba: vec4<f32>,
    border_rgba: vec4<f32>,
    orientation: f32,
    sidebar_width: f32,
    height: f32,
    border_thickness: f32,
};

struct OverflowUniform {
    icon_rgba: vec4<f32>,
    hover_rgba: vec4<f32>,
    _padding: vec2<f32>,
    size: f32,
    margin_right: f32,
    dot_radius: f32,
    _dot_padding: f32,
    dot_gap: f32,
    hover_radius: f32,
};

struct NewTabUniform {
    icon_rgba: vec4<f32>,
    hover_rgba: vec4<f32>,
    size: f32,
    center_x: f32,
    center_y: f32,
    line_thickness: f32,
    line_width: f32,
    line_gap: f32,
    hover_radius: f32,
    _padding: f32,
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
    is_vertical: f32,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> state: StateUniform;
@group(0) @binding(1) var<uniform> button: ButtonUniform;
@group(0) @binding(2) var<uniform> toolbar: ToolbarUniform;
@group(0) @binding(3) var<uniform> overflow: OverflowUniform;
@group(0) @binding(4) var<uniform> tabs_scrollbar: ScrollbarUniform;
@group(0) @binding(5) var<uniform> new_tab: NewTabUniform;

// Anti-alias half-width in logical pixels.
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

// Composite src over dst (both premultiplied alpha). Returns premultiplied.
fn composite(dst: vec4<f32>, src_rgb: vec3<f32>, src_a: f32) -> vec4<f32> {
    let a = src_a + dst.a * (1.0 - src_a);
    let rgb = src_rgb * src_a + dst.rgb * (1.0 - src_a);
    return vec4<f32>(rgb, a);
}

fn coverage(dist: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, dist);
}

fn apply_window_mask(color: vec4<f32>, local_pos: vec2<f32>, half_res: vec2<f32>, scale: f32) -> vec4<f32> {
    let radius = state.window_radius * scale;
    let dist = sd_rounded_box(local_pos, half_res, radius);
    let aa = AA * scale;
    let mask = coverage(dist, aa);
    let alpha = color.a * mix(mask, 1.0, state.native_decorations);
    return vec4<f32>(color.rgb, alpha);
}

fn toolbar_orientation_masks() -> vec4<f32> {
    // x = top, y = left, z = bottom, w = right
    let o = toolbar.orientation;
    return vec4<f32>(
        1.0 - step(0.5, o),
        step(0.5, o) * (1.0 - step(1.5, o)),
        step(1.5, o) * (1.0 - step(2.5, o)),
        step(2.5, o),
    );
}

fn apply_toolbar(color: vec4<f32>, local_pos: vec2<f32>, res: vec2<f32>, scale: f32) -> vec4<f32> {
    let h = toolbar.height * scale;
    let sw = toolbar.sidebar_width * scale;
    let masks = toolbar_orientation_masks();
    let in_bar = masks.x * (1.0 - step(h, local_pos.y))
        + masks.y * (1.0 - step(sw, local_pos.x))
        + masks.z * step(res.y - h, local_pos.y)
        + masks.w * step(res.x - sw, local_pos.x);
    let mask = in_bar * state.show_toolbar;
    return composite(color, toolbar.rgba.rgb, mask * toolbar.rgba.a);
}

fn apply_overflow(color: vec4<f32>, pos: vec2<f32>, res: vec2<f32>, scale: f32) -> vec4<f32> {
    let h = toolbar.height * scale;
    let mr = overflow.margin_right * scale;
    let masks = toolbar_orientation_masks();
    let top_right_center = vec2<f32>(res.x - mr, h * 0.5);
    let left_center = vec2<f32>(toolbar.sidebar_width * scale - mr, h * 0.5);
    let bottom_center = vec2<f32>(res.x - mr, res.y - h * 0.5);
    let side_center = select(top_right_center, left_center, masks.y >= 0.5);
    let center = select(side_center, bottom_center, masks.z >= 0.5);
    let local_pos = pos - center;
    let mouse_local = state.mouse_position - center;
    let half_ext = vec2<f32>(overflow.size * scale);
    let radius = overflow.hover_radius * scale;
    let aa = AA * scale;
    let visibility = state.show_toolbar;

    let hover_dist = sd_rounded_box(local_pos, half_ext, radius);
    let mouse_dist = sd_rounded_box(mouse_local, half_ext, radius);
    let is_hovered = 1.0 - step(0.0, mouse_dist);
    let hover_mask = coverage(hover_dist, aa) * is_hovered * visibility;
    let hover_a = hover_mask * overflow.hover_rgba.a;
    var result = composite(color, overflow.hover_rgba.rgb, hover_a);

    let r = overflow.dot_radius * scale;
    let gap = overflow.dot_gap * scale;
    let d1 = sd_circle(local_pos - vec2<f32>(0.0, -gap), r);
    let d2 = sd_circle(local_pos, r);
    let d3 = sd_circle(local_pos - vec2<f32>(0.0, gap), r);
    let icon_dist = min(d1, min(d2, d3));
    let icon_mask = coverage(icon_dist, aa) * visibility;
    let icon_a = icon_mask * overflow.icon_rgba.a;
    return composite(result, overflow.icon_rgba.rgb, icon_a);
}

fn apply_new_tab(color: vec4<f32>, pos: vec2<f32>, res: vec2<f32>, scale: f32) -> vec4<f32> {
    let center = vec2<f32>(new_tab.center_x * scale, new_tab.center_y * scale);
    let local_pos = pos - center;
    let mouse_local = state.mouse_position - center;
    let half_ext = vec2<f32>(new_tab.size * scale);
    let radius = new_tab.hover_radius * scale;
    let aa = AA * scale;
    let visibility = state.show_toolbar;

    let hover_dist = sd_rounded_box(local_pos, half_ext, radius);
    let mouse_dist = sd_rounded_box(mouse_local, half_ext, radius);
    let is_hovered = 1.0 - step(0.0, mouse_dist);
    let hover_mask = coverage(hover_dist, aa) * is_hovered * visibility;
    let hover_a = hover_mask * new_tab.hover_rgba.a;
    var result = composite(color, new_tab.hover_rgba.rgb, hover_a);

    let th = new_tab.line_thickness * scale;
    let hw = new_tab.line_width * scale;
    let horizontal = sd_segment(local_pos, vec2<f32>(-hw, 0.0), vec2<f32>(hw, 0.0));
    let vertical = sd_segment(local_pos, vec2<f32>(0.0, -hw), vec2<f32>(0.0, hw));
    let icon_dist = min(horizontal, vertical) - th;
    let icon_mask = coverage(icon_dist, aa) * visibility;
    let icon_a = icon_mask * new_tab.icon_rgba.a;
    return composite(result, new_tab.icon_rgba.rgb, icon_a);
}

fn apply_button(color: vec4<f32>, pos: vec2<f32>, btn_origin: vec2<f32>, scale: f32, index: f32, icon_dist: f32, buttons_hover: f32) -> vec4<f32> {
    let margin = button.margin * scale;
    let radius = button.radius * scale;
    let spacing = button.spacing * scale;
    let margin_radius = margin + radius;
    let center = btn_origin + vec2<f32>(margin_radius + index * spacing, margin_radius);
    let local_pos = pos - center;
    let mouse_local = state.mouse_position - center;
    let aa = AA * scale;
    let stroke = scale;

    let dist = sd_circle(local_pos, radius);
    let circle_mask = coverage(dist, aa) * state.custom_buttons;

    let mouse_dist = sd_circle(mouse_local, radius);
    let is_over = 1.0 - step(0.0, mouse_dist);
    let is_pressed = step(0.5, state.left_is_pressed);
    let click_mask = is_over * is_pressed;

    let circle_a = circle_mask * button.rgba.a * mix(1.0, 0.6, click_mask);
    let with_circle = composite(color, button.rgba.rgb, circle_a);
    let icon_mask = coverage(icon_dist - stroke, aa) * buttons_hover * button.icon_rgba.a;

    return composite(with_circle, button.icon_rgba.rgb, icon_mask);
}

fn apply_scrollbar_vertical(
    color: vec4<f32>,
    pos: vec2<f32>,
    res: vec2<f32>,
    scale: f32,
) -> vec4<f32> {
    let aa = AA * scale;
    let visibility = state.show_toolbar * tabs_scrollbar.is_visible;
    let thickness = tabs_scrollbar.height * scale;
    let right = select(
        (toolbar.sidebar_width - 1.0) * scale,
        res.x - 1.0 * scale,
        toolbar.orientation >= 2.5,
    );
    let left = right - thickness;
    let track_top = tabs_scrollbar.track_x * scale;
    let track_bottom = (tabs_scrollbar.track_x + tabs_scrollbar.track_width) * scale;
    let in_zone = step(left, pos.x) * (1.0 - step(right, pos.x))
        * step(track_top, pos.y) * (1.0 - step(track_bottom, pos.y));

    let bg_a = in_zone * visibility * tabs_scrollbar.rgba.a;
    let result = composite(color, tabs_scrollbar.rgba.rgb, bg_a);

    let thumb_y = (tabs_scrollbar.track_x + tabs_scrollbar.thumb_x) * scale;
    let thumb_h = max(tabs_scrollbar.thumb_width * scale - 4.0 * scale, 8.0 * scale);
    let cx = left + thickness * 0.5;
    let cy = thumb_y + tabs_scrollbar.thumb_width * scale * 0.5;
    let local_pos = pos - vec2<f32>(cx, cy);
    let half_ext = vec2<f32>(thickness * 0.5, thumb_h * 0.5);
    let r = min(tabs_scrollbar.thumb_radius * scale, min(half_ext.x, half_ext.y));
    let dist = sd_rounded_box(local_pos, half_ext, r);
    let mouse_in_x = step(left - 12.0 * scale, state.mouse_position.x)
        * (1.0 - step(right + 3.0 * scale, state.mouse_position.x));
    let mouse_in_y = step(thumb_y - 6.0 * scale, state.mouse_position.y)
        * (1.0 - step(thumb_y + tabs_scrollbar.thumb_width * scale + 6.0 * scale, state.mouse_position.y));
    let thumb_hover = mouse_in_x * mouse_in_y;
    let hover_boost = mix(1.0, 1.65, thumb_hover);
    let thumb_a = coverage(dist, aa) * visibility * min(tabs_scrollbar.thumb_rgba.a * hover_boost, 0.35);

    return composite(result, tabs_scrollbar.thumb_rgba.rgb, thumb_a);
}

fn apply_scrollbar_horizontal(
    color: vec4<f32>,
    pos: vec2<f32>,
    res: vec2<f32>,
    scale: f32,
) -> vec4<f32> {
    let aa = AA * scale;
    let visibility = state.show_toolbar * tabs_scrollbar.is_visible;
    let height = tabs_scrollbar.height * scale;
    let is_bottom = toolbar.orientation >= 1.5 && toolbar.orientation < 2.5;
    let top = select(toolbar.height * scale, res.y - toolbar.height * scale - height, is_bottom);
    let bottom = top + height;
    let in_zone = step(top, pos.y) * (1.0 - step(bottom, pos.y));

    let bg_a = in_zone * visibility * tabs_scrollbar.rgba.a;
    let result = composite(color, tabs_scrollbar.rgba.rgb, bg_a);

    let thumb_x = (tabs_scrollbar.track_x + tabs_scrollbar.thumb_x) * scale;
    let thumb_w = max(tabs_scrollbar.thumb_width * scale - 4.0 * scale, 8.0 * scale);
    let cx = thumb_x + tabs_scrollbar.thumb_width * scale * 0.5;
    let cy = top + height * 0.5;
    let local_pos = pos - vec2<f32>(cx, cy);
    let half_ext = vec2<f32>(thumb_w * 0.5, height * 0.5);
    let r = min(tabs_scrollbar.thumb_radius * scale, min(half_ext.x, half_ext.y));
    let dist = sd_rounded_box(local_pos, half_ext, r);
    let mouse_in_x = step(thumb_x - 6.0 * scale, state.mouse_position.x)
        * (1.0 - step(thumb_x + tabs_scrollbar.thumb_width * scale + 6.0 * scale, state.mouse_position.x));
    let slop_top = select(3.0, 12.0, is_bottom) * scale;
    let slop_bot = select(12.0, 3.0, is_bottom) * scale;
    let mouse_in_y = step(top - slop_top, state.mouse_position.y)
        * (1.0 - step(bottom + slop_bot, state.mouse_position.y));
    let thumb_hover = mouse_in_x * mouse_in_y;
    let hover_boost = mix(1.0, 1.65, thumb_hover);
    let thumb_a = coverage(dist, aa) * visibility * min(tabs_scrollbar.thumb_rgba.a * hover_boost, 0.35);

    return composite(result, tabs_scrollbar.thumb_rgba.rgb, thumb_a);
}

fn apply_scrollbar(color: vec4<f32>, pos: vec2<f32>, res: vec2<f32>, scale: f32) -> vec4<f32> {
    let horizontal = apply_scrollbar_horizontal(color, pos, res, scale);
    let vertical = apply_scrollbar_vertical(color, pos, res, scale);
    return select(horizontal, vertical, tabs_scrollbar.is_vertical >= 0.5);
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
    let local_pos = in.position.xy;
    let res = state.resolution;
    let scale = state.scale_factor;
    let aa = AA * scale;
    var color = state.background_rgba;

    color = apply_toolbar(color, local_pos, res, scale);
    color = apply_new_tab(color, local_pos, res, scale);
    color = apply_overflow(color, local_pos, res, scale);

    let btn_origin = vec2<f32>(
        select(0.0, res.x - toolbar.sidebar_width * scale, toolbar.orientation >= 2.5),
        select(0.0, res.y - toolbar.height * scale, toolbar.orientation >= 1.5 && toolbar.orientation < 2.5),
    );
    let margin = button.margin * scale;
    let radius = button.radius * scale;
    let spacing = button.spacing * scale;
    let margin_radius = margin + radius;
    let hover_min_x = btn_origin.x + margin;
    let hover_max_x = hover_min_x + (2.0 * radius) + (2.0 * spacing);
    let hover_min_y = btn_origin.y + margin;
    let hover_max_y = hover_min_y + (2.0 * radius);
    let buttons_hover = step(hover_min_x, state.mouse_position.x) * step(state.mouse_position.x, hover_max_x) *
                        step(hover_min_y, state.mouse_position.y) * step(state.mouse_position.y, hover_max_y) *
                        state.custom_buttons;

    let sz = 2.5 * scale;
    let close_local = local_pos - (btn_origin + vec2<f32>(margin_radius, margin_radius));
    let close_dist = min(sd_segment(close_local, vec2(-sz), vec2(sz)), sd_segment(close_local, vec2(-sz, sz), vec2(sz, -sz)));
    color = apply_button(color, local_pos, btn_origin, scale, 0.0, close_dist, buttons_hover);

    let min_local = local_pos - (btn_origin + vec2<f32>(margin_radius + spacing, margin_radius));
    let minimize_dist = sd_segment(min_local, vec2(-sz, 0.0), vec2(sz, 0.0));
    color = apply_button(color, local_pos, btn_origin, scale, 1.0, minimize_dist, buttons_hover);

    let max_local = local_pos - (btn_origin + vec2<f32>(margin_radius + 2.0 * spacing, margin_radius));
    // Two separate outward-pointing arrowheads (top-right and bottom-left)
    // with no diagonal line connecting them.
    let cap1_dist = min(sd_segment(max_local, vec2(-sz, sz), vec2(-sz + 2.5 * scale, sz)), sd_segment(max_local, vec2(-sz, sz), vec2(-sz, sz - 2.5 * scale)));
    let cap2_dist = min(sd_segment(max_local, vec2(sz, -sz), vec2(sz - 2.5 * scale, -sz)), sd_segment(max_local, vec2(sz, -sz), vec2(sz, -sz + 2.5 * scale)));
    let maximize_dist = min(cap1_dist, cap2_dist);
    color = apply_button(color, local_pos, btn_origin, scale, 2.0, maximize_dist, buttons_hover);

    let centered_pos = local_pos - res * 0.5;
    color = apply_window_mask(color, centered_pos, res * 0.5, scale);
    return color;
}

@fragment
fn fs_scrollbar(in: VertexOutput) -> @location(0) vec4<f32> {
    return apply_scrollbar(vec4<f32>(0.0), in.position.xy, state.resolution, state.scale_factor);
}

@fragment
fn fs_quick_border(in: VertexOutput) -> @location(0) vec4<f32> {
    let edge = state.quick_border_edge;
    let thickness = max(1.0, state.scale_factor);
    let half_thickness = thickness * 0.5;
    let edge_active = step(0.5, edge);

    let left_dist = abs(in.position.x - half_thickness) - half_thickness;
    let right_dist = abs(in.position.x - (state.resolution.x - half_thickness)) - half_thickness;
    let vertical_mask = coverage(min(left_dist, right_dist), 0.5);

    let top_center = half_thickness;
    let bottom_center = state.resolution.y - half_thickness;
    let center_y = mix(bottom_center, top_center, step(1.5, edge));
    let horizontal_dist = abs(in.position.y - center_y) - half_thickness;
    let horizontal_mask = coverage(horizontal_dist, 0.5);

    let mask = max(vertical_mask, horizontal_mask) * edge_active;
    let rgba = state.quick_border_rgba;
    return vec4<f32>(rgba.rgb * rgba.a * mask, rgba.a * mask);
}
