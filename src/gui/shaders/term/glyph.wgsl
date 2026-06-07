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
    return VertexOutput(vec4(ndc, 0.0, 1.0), uv, in.color, in.flags);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let sampled = textureSample(font_texture, font_sampler, in.uv);
    let is_color = step(0.5, in.flags.x);
    let normal_rgb = in.color.rgb * sampled.a;
    let color_rgb = sampled.rgb * in.color.a;
    let rgb = mix(normal_rgb, color_rgb, is_color);
    let alpha = sampled.a * in.color.a;
    return vec4(rgb, alpha);
}
