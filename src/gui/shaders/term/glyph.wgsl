struct ScreenUniform {
    resolution: vec2<f32>,
    scale_factor: f32,
    _padding: f32,
};

struct VertexInput {
    @location(0) origin: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) flags: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) flags: vec4<f32>,
    @location(3) local_uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(1) @binding(0) var font_texture: texture_2d<f32>;
@group(1) @binding(1) var font_sampler: sampler;

const QUAD: array<vec2<f32>, 6> = array(
    vec2(0.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0),
    vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(1.0, 0.0),
);

@vertex
fn vs_main(in: VertexInput, @builtin(vertex_index) vid: u32) -> VertexOutput {
    let corner = QUAD[vid];
    let pos = in.origin + corner * in.size;
    let ndc = (pos / screen.resolution) * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let uv = in.uv.xy + corner.xy * (in.uv.zw - in.uv.xy);
    return VertexOutput(vec4(ndc, 0.0, 1.0), uv, in.color, in.flags, corner.xy);
}

fn curly_underline_mask(local_uv: vec2<f32>) -> f32 {
    let phase = local_uv.x * 6.28318530718;
    let wave_offset = sin(phase) * 0.20;
    let wave_center = 0.5 + wave_offset;
    let dist = abs(local_uv.y - wave_center);
    let edge = fwidth(dist);
    return 1.0 - smoothstep(0.10 - edge, 0.10 + edge, dist);
}

fn dotted_underline_mask(local_uv: vec2<f32>, aspect: f32) -> f32 {
    // A dot fills the full quad height; the aspect ratio (cell width divided
    // by underline thickness) selects an integer number of round dots per cell.
    let radius = 0.5;
    let dot_radius = 0.70710678;
    let min_dots = ceil(aspect / (4.0 * dot_radius));
    let max_dots = floor(aspect / (3.0 * dot_radius));
    let dot_count = max(min(min_dots, max_dots), 1.0);
    let x_phase = fract(local_uv.x * dot_count);
    let slot_aspect = aspect / dot_count;
    let dx = (x_phase - 0.5) * slot_aspect;
    let dy = local_uv.y - 0.5;
    let dist = length(vec2(dx, dy));
    let edge = fwidth(dist);
    return 1.0 - smoothstep(radius - edge, radius + edge, dist);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let sampled = textureSample(font_texture, font_sampler, in.uv);
    let is_color = step(0.5, in.flags.x);
    let is_braille = step(0.5, in.flags.z);

    let braille_dist = length(in.local_uv - vec2(0.5, 0.5));
    let braille_alpha = 1.0 - smoothstep(0.40, 0.45, braille_dist);
    let braille_rgb = in.color.rgb * braille_alpha * in.color.a;

    let normal_rgb = in.color.rgb * sampled.a * in.color.a;
    // Color emoji bitmaps are uploaded as straight (non-premultiplied) RGBA
    // into an sRGB texture; multiply by sampled.a in linear light for
    // PREMULTIPLIED_ALPHA_BLENDING to eliminate halo/fringe artifacts.
    let color_rgb = sampled.rgb * sampled.a * in.color.a;
    let base_rgb = mix(normal_rgb, color_rgb, is_color);
    let base_alpha = sampled.a * in.color.a;

    let rgb = mix(base_rgb, braille_rgb, is_braille);
    let alpha = mix(base_alpha, braille_alpha * in.color.a, is_braille);

    let decorations = in.flags.y;
    let is_solid = step(0.5, decorations) * step(decorations, 1.5);
    let is_curly = step(1.5, decorations) * step(decorations, 2.5);
    let is_dotted = step(2.5, decorations) * step(decorations, 3.5);
    let is_decorations = is_solid + is_curly + is_dotted;

    let decorations_alpha = is_solid
        + is_curly * curly_underline_mask(in.local_uv)
        + is_dotted * dotted_underline_mask(in.local_uv, in.flags.w);
    let decorations_rgb = in.color.rgb * decorations_alpha * in.color.a;

    let final_rgb = mix(rgb, decorations_rgb, is_decorations);
    let final_alpha = mix(alpha, decorations_alpha * in.color.a, is_decorations);

    return vec4(final_rgb, final_alpha);
}
