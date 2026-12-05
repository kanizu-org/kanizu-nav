// Sunlit maquette massing: floors, circulation, context and instanced props.
//
// WebGL2-safe: uniform buffers only, no storage buffers, no base vertex or
// first instance, every uniform member a 16-byte-aligned vec4 / mat4.

struct Globals {
    view_proj: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    // xyz = direction towards the sun, w = one shadow-map texel in world metres.
    sun_dir: vec4<f32>,
    // rgb = key light, w = ground shadow strength.
    sun_color: vec4<f32>,
    // rgb = sky fill, w = elevation AO strength.
    sky_color: vec4<f32>,
    // rgb = ground bounce, w = time in seconds.
    ground_color: vec4<f32>,
    // xyz = camera position, w = floor explosion factor.
    eye: vec4<f32>,
    // rgb = selection tint, w = tint strength.
    highlight: vec4<f32>,
    // rgb = backdrop, w = 1 when the target does not encode sRGB itself.
    backdrop: vec4<f32>,
    // rgb = route colour, w = x-ray alpha.
    route_color: vec4<f32>,
    // rgb = walked colour, w = walked metres.
    route_done: vec4<f32>,
    // rgb = casing colour, w = chevron spacing in metres.
    route_casing: vec4<f32>,
    // x = chevron speed in m/s, y = shadow strength, z = plan ink (1 in plan,
    // 0 in 3D), w = light-space depth per world metre.
    params: vec4<f32>,
    // x, y = centre (world x, z), z = half extent, w = world y.
    ground: vec4<f32>,
    // rgb = origin pin colour.
    pin_origin: vec4<f32>,
    // rgb = destination pin colour.
    pin_destination: vec4<f32>,
};

struct Draw {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    // x = opacity, y = world y of the slab the geometry stands on,
    // z = highlighted feature id (or a value no id reaches), w unused.
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(0) var<uniform> draw: Draw;

const CLASS_PAPER: u32 = 1u;
const CLASS_GLASS: u32 = 2u;
const CLASS_METAL: u32 = 3u;
const CLASS_AO: u32 = 4u;
const CLASS_EDGE: u32 = 5u;

struct VertexIn {
    @location(0) position: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) color: vec4<f32>,
    // x = feature id, y = material class.
    @location(3) feature: vec2<u32>,
};

struct InstanceIn {
    // xyz = position, w = yaw about +Y.
    @location(4) place: vec4<f32>,
    // xyz = scale, w = world y of the floor the prop stands on.
    @location(5) size: vec4<f32>,
};

struct Varyings {
    // The ghost colour pass tests depth with Equal against the prepass.
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) feature: vec2<u32>,
    // x = height above the slab, y = opacity.
    @location(4) extra: vec2<f32>,
};

fn finish(world: vec3<f32>, normal: vec3<f32>, in: VertexIn, base_y: f32) -> Varyings {
    var out: Varyings;
    var clip = globals.view_proj * vec4<f32>(world, 1.0);
    // Baked AO strips and hairlines lie on the surface they decorate.
    if (in.feature.y == CLASS_AO || in.feature.y == CLASS_EDGE) {
        clip.z = clip.z - 0.00003 * clip.w;
    }
    out.clip = clip;
    out.world = world;
    out.normal = normal;
    out.color = in.color;
    out.feature = in.feature;
    out.extra = vec2<f32>(world.y - base_y, draw.params.x);
    return out;
}

@vertex
fn vs_mesh(in: VertexIn) -> Varyings {
    let world = (draw.model * vec4<f32>(in.position.xyz, 1.0)).xyz;
    let normal = (draw.normal * vec4<f32>(in.normal.xyz, 0.0)).xyz;
    return finish(world, normal, in, draw.params.y);
}

fn place_prop(local: vec3<f32>, inst: InstanceIn) -> vec3<f32> {
    let s = sin(inst.place.w);
    let c = cos(inst.place.w);
    let p = local * inst.size.xyz;
    // Counter-clockwise about +Y; yaw 0 faces +X.
    let rotated = vec3<f32>(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
    let lift = inst.size.w * (globals.eye.w - 1.0);
    return rotated + inst.place.xyz + vec3<f32>(0.0, lift, 0.0);
}

@vertex
fn vs_prop(in: VertexIn, inst: InstanceIn) -> Varyings {
    let local = (draw.model * vec4<f32>(in.position.xyz, 1.0)).xyz;
    let world = place_prop(local, inst);
    let s = sin(inst.place.w);
    let c = cos(inst.place.w);
    let n = in.normal.xyz / inst.size.xyz;
    let normal = vec3<f32>(c * n.x + s * n.z, n.y, -s * n.x + c * n.z);
    return finish(world, normal, in, inst.size.w * globals.eye.w);
}

// 9-tap percentage-closer filter over hardware 2x2 comparisons.
fn sun_visibility(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    // Biases scale with the world size of a shadow texel (sun_dir.w, metres).
    let texel_m = globals.sun_dir.w;
    let p = globals.shadow_view_proj * vec4<f32>(world + normal * (0.03 + 0.7 * texel_m), 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    let depth = p.z - (0.04 + 1.2 * texel_m) * globals.params.w;
    let t = 1.35 / f32(textureDimensions(shadow_map).x);
    var lit = textureSampleCompare(shadow_map, shadow_sampler, uv, depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(t, 0.0), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(-t, 0.0), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(0.0, t), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(0.0, -t), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(t, t), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(-t, t), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(t, -t), depth);
    lit += textureSampleCompare(shadow_map, shadow_sampler, uv + vec2<f32>(-t, -t), depth);
    lit = lit / 9.0;
    let inside = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0) * step(0.0, p.z) * step(p.z, 1.0);
    return mix(1.0, lit, inside);
}

// What reaches the target. An sRGB target encodes linear light in hardware;
// a linear one (backdrop.w = 1) stores what it is given, so it is encoded here.
fn display(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3<f32>(0.0));
    let encoded = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
    return mix(color, encoded, globals.backdrop.w);
}

@fragment
fn fs_lit(in: Varyings) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let sun = globals.sun_dir.xyz;
    // Sampled first: comparison sampling needs uniform control flow.
    let visibility = mix(1.0, sun_visibility(in.world, n), globals.params.y);

    let material = in.feature.y;
    let opacity = in.extra.y;
    let selected = abs(f32(in.feature.x) - draw.params.z) < 0.5;
    var albedo = in.color.rgb;
    if (selected) {
        albedo = mix(albedo, globals.highlight.rgb, globals.highlight.w);
    }
    if (material == CLASS_EDGE) {
        // Wall-top hairlines stay crisp whatever the light does.
        return vec4<f32>(display(albedo), opacity);
    }

    let ndl = max(dot(n, sun), 0.0);
    let up = n.y * 0.5 + 0.5;
    // Warm key light, cool sky fill from above, warm bounce from below.
    let hemisphere = mix(globals.ground_color.rgb, globals.sky_color.rgb, up);
    // A shadow keeps a third of the sun: the open sky of a maquette studio fills it in.
    var light = globals.sun_color.rgb * (ndl * mix(0.36, 1.0, visibility)) + hemisphere * mix(0.88, 1.0, visibility);
    let vertical = 1.0 - abs(n.y);
    if (material == CLASS_PAPER && !selected) {
        // In plan, wall tops are inked in so walls read as drawn lines.
        albedo *= 1.0 - 0.5 * globals.params.z * smoothstep(0.6, 0.9, n.y);
    }
    if (material == CLASS_PAPER) {
        // Paper walls catch the light bouncing off the floor: they shade, but never go grey.
        light += vec3<f32>(0.27, 0.26, 0.24) * vertical;
    }
    // Elevation AO: upright faces darken towards the slab they stand on.
    let contact = 1.0 - smoothstep(0.0, 1.5, in.extra.x);
    light *= 1.0 - globals.sky_color.w * contact * vertical;

    var color = albedo * light;
    if (material == CLASS_METAL) {
        let view = normalize(globals.eye.xyz - in.world);
        let glint = pow(max(dot(reflect(-sun, n), view), 0.0), 28.0);
        color += globals.sun_color.rgb * (glint * 0.22 * visibility);
    }
    var alpha = opacity;
    if (material == CLASS_GLASS) {
        alpha = opacity * in.color.a;
    }
    if (selected) {
        color = mix(color, globals.highlight.rgb, 0.10);
    }
    return vec4<f32>(display(color), alpha);
}

// Depth prepass of the ghost layer: colour writes are masked off.
@fragment
fn fs_depth_only(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
