struct ScreenUniform {
    resolution: vec2<f32>,
    scale_factor: f32,
    _padding: f32,
};

struct VertexInput {
    @location(0) dst_origin: vec2<f32>,
    @location(1) dst_size: vec2<f32>,
    @location(2) src_uv_origin: vec2<f32>,
    @location(3) src_uv_size: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: ScreenUniform;
@group(1) @binding(0) var accum_texture: texture_2d<f32>;
@group(1) @binding(1) var accum_sampler: sampler;

const QUAD: array<vec2<f32>, 6> = array(
    vec2(0.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0),
    vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(1.0, 0.0),
);

@vertex
fn vs_main(in: VertexInput, @builtin(vertex_index) vid: u32) -> VertexOutput {
    let corner = QUAD[vid];
    let pos = in.dst_origin + corner * in.dst_size;
    let ndc = (pos / screen.resolution) * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let uv = in.src_uv_origin + corner.xy * in.src_uv_size;
    return VertexOutput(vec4(ndc, 0.0, 1.0), uv);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(accum_texture, accum_sampler, in.uv);
}
