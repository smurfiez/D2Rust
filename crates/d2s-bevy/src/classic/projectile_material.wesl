// Classic projectile additive body fragment shader (Bevy 0.20.1 WESL).
//
// This samples the prepared source page directly and returns the raw RGBA
// sample. It deliberately does not apply a tint, time-driven effect, gamma
// conversion, tone mapping, dithering, alpha clamping or opaque override:
// frame selection, source rect selection and premultiplication policy belong
// upstream. The pipeline specialization supplies MATERIAL_BIND_GROUP = 2,
// matching `ClassicProjectileMaterial`'s `#[texture(1)]` / `#[sampler(2)]`
// bindings.
//
// `VertexOutput` is the built-in `bevy_sprite_render` Mesh2d vertex output
// module registered by `Mesh2dRenderPlugin` (the default Mesh2d vertex shader
// remains in use because the material does not override `vertex_shader`).

import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

@group(constants::MATERIAL_BIND_GROUP) @binding(1) var projectile_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var projectile_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(projectile_texture, projectile_sampler, in.uv);
}
