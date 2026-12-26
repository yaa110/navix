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
    let wave_center = 0.65 + wave_offset;
    let dist = abs(local_uv.y - wave_center);
    let edge = fwidth(dist);
    return 1.0 - smoothstep(0.10 - edge, 0.10 + edge, dist);
}

fn dotted_underline_mask(local_uv: vec2<f32>) -> f32 {
    let period = 0.25;
    let x_phase = fract(local_uv.x / period);
    let dist = length(vec2((x_phase - 0.5) * 2.0, (local_uv.y - 0.5) * 2.0));
    let edge = fwidth(dist);
    let dot = 1.0 - smoothstep(0.4 - edge, 0.4 + edge, dist);
    let in_dot = step(0.35, x_phase) * step(x_phase, 0.65);
    let in_line = step(0.35, local_uv.y) * step(local_uv.y, 0.65);
    return dot * in_dot * in_line;
}

fn dashed_underline_mask(local_uv: vec2<f32>) -> f32 {
    let period = 2.0;
    let x_phase = fract(local_uv.x / period);
    let in_dash = step(0.1, x_phase) * step(x_phase, 0.9);
    let in_line = step(0.375, local_uv.y) * step(local_uv.y, 0.625);
    return in_dash * in_line;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let sampled = textureSample(font_texture, font_sampler, in.uv);
    let is_color = step(0.5, in.flags.x);
    let is_braille = step(0.5, in.flags.z);

    let braille_dist = length(in.local_uv - vec2(0.5, 0.5));
    let braille_alpha = 1.0 - smoothstep(0.40, 0.45, braille_dist);
    let braille_rgb = in.color.rgb * braille_alpha * in.color.a;

    let normal_rgb = in.color.rgb * sampled.a;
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
    let is_dashed = step(3.5, decorations) * step(decorations, 4.5);
    let is_decorations = is_solid + is_curly + is_dotted + is_dashed;

    let decorations_alpha = is_solid
        + is_curly * curly_underline_mask(in.local_uv)
        + is_dotted * dotted_underline_mask(in.local_uv)
        + is_dashed * dashed_underline_mask(in.local_uv);
    let decorations_rgb = in.color.rgb * decorations_alpha * in.color.a;

    let final_rgb = mix(rgb, decorations_rgb, is_decorations);
    let final_alpha = mix(alpha, decorations_alpha * in.color.a, is_decorations);

    return vec4(final_rgb, final_alpha);
}
