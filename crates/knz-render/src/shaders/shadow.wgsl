// Sun shadow map: depth only, massing and instanced props.

struct ShadowGlobals {
    light_view_proj: mat4x4<f32>,
    // x = floor explosion factor.
    params: vec4<f32>,
};

struct Draw {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: ShadowGlobals;
@group(1) @binding(0) var<uniform> draw: Draw;

@vertex
fn vs_mesh(@location(0) position: vec4<f32>) -> @builtin(position) vec4<f32> {
    return globals.light_view_proj * (draw.model * vec4<f32>(position.xyz, 1.0));
}

@vertex
fn vs_prop(@location(0) position: vec4<f32>, @location(4) place: vec4<f32>, @location(5) size: vec4<f32>) -> @builtin(position) vec4<f32> {
    let local = (draw.model * vec4<f32>(position.xyz, 1.0)).xyz * size.xyz;
    let s = sin(place.w);
    let c = cos(place.w);
    let rotated = vec3<f32>(c * local.x + s * local.z, local.y, -s * local.x + c * local.z);
    let lift = size.w * (globals.params.x - 1.0);
    return globals.light_view_proj * vec4<f32>(rotated + place.xyz + vec3<f32>(0.0, lift, 0.0), 1.0);
}
