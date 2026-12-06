// Vertex-coloured massing under Kanizu's shadowless hemisphere light:
// floors, circulation, context and instanced props.
//
// WebGL2-safe: uniform buffers only, no storage buffers, no base vertex or
// first instance, every uniform member a 16-byte-aligned vec4 / mat4.

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz = direction towards the sun, w = weight of the sky / ground hemisphere.
    sun_dir: vec4<f32>,
    // rgb = light from straight up, w = sun weight on faces turned towards it.
    sky_color: vec4<f32>,
    // rgb = light from straight down, w = sun weight on faces turned either way.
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
    // x = chevron speed in m/s, y = time in seconds, z = plan ink (1 in plan,
    // 0 in 3D), w unused.
    params: vec4<f32>,
    // rgb = origin pin colour, w = screen-clamped ribbon half-width in metres.
    pin_origin: vec4<f32>,
    // rgb = destination pin colour, w = dark_remap scheme (0 light .. 1 dark).
    pin_destination: vec4<f32>,
    // rgb = route outer rim colour, w unused.
    route_rim: vec4<f32>,
};

struct Draw {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    // x = opacity, y unused,
    // z = highlighted feature id (or a value no id reaches), w unused.
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var<uniform> draw: Draw;

const CLASS_PAPER: u32 = 1u;
const CLASS_GLASS: u32 = 2u;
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
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) feature: vec2<u32>,
    @location(3) opacity: f32,
};

fn finish(world: vec3<f32>, normal: vec3<f32>, in: VertexIn) -> Varyings {
    var out: Varyings;
    var clip = globals.view_proj * vec4<f32>(world, 1.0);
    // Baked AO strips and hairlines lie on the surface they decorate.
    if (in.feature.y == CLASS_AO || in.feature.y == CLASS_EDGE) {
        clip.z = clip.z - 0.00003 * clip.w;
    }
    out.clip = clip;
    out.normal = normal;
    out.color = in.color;
    out.feature = in.feature;
    out.opacity = draw.params.x;
    return out;
}

@vertex
fn vs_mesh(in: VertexIn) -> Varyings {
    let world = (draw.model * vec4<f32>(in.position.xyz, 1.0)).xyz;
    let normal = (draw.normal * vec4<f32>(in.normal.xyz, 0.0)).xyz;
    return finish(world, normal, in);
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
    return finish(world, normal, in);
}

// What reaches the target. An sRGB target encodes linear light in hardware;
// a linear one (backdrop.w = 1) stores what it is given, so it is encoded here.
fn display(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3<f32>(0.0));
    let encoded = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
    return mix(color, encoded, globals.backdrop.w);
}

// Maps baked daylight linear RGB to dark mode without re-exporting station
// geometry, mirroring `knz_scene::theme::dark_remap`. High-chroma accents
// (sat > 0.35, smoothstep to 0.55) pass through so yellow tactile strips,
// teal lift lids and green fare gates stay vivid.
fn dark_remap(albedo: vec3<f32>, is_paper: bool) -> vec3<f32> {
    let y = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
    var yd = mix(0.20, 0.028, smoothstep(0.1, 0.8, y));
    yd += 0.055 * f32(is_paper);
    let remapped = max(vec3<f32>(yd) + (albedo - vec3<f32>(y)) * (yd / max(y, 0.05)) * 1.8, vec3<f32>(0.0));
    let cmax = max(albedo.r, max(albedo.g, albedo.b));
    let cmin = min(albedo.r, min(albedo.g, albedo.b));
    let sat = (cmax - cmin) / max(cmax, 1e-5);
    let keep = smoothstep(0.35, 0.55, sat);
    return mix(remapped, albedo, keep);
}

// Kanizu's `shade_color` with exposure normalisation: a sky / ground hemisphere,
// the sun on faces turned to it, and a little of it on faces turned away.
// Up-facing light is scaled so its brightest channel is at most 1.0, keeping
// the baked wall-vs-floor luminance gap intact instead of clipping near white.
fn shade(n: vec3<f32>, albedo: vec3<f32>) -> vec3<f32> {
    let hemisphere = mix(globals.ground_color.rgb, globals.sky_color.rgb, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let sun = dot(n, globals.sun_dir.xyz);
    let raw = hemisphere * globals.sun_dir.w + vec3<f32>(max(sun, 0.0) * globals.sky_color.w + abs(sun) * globals.ground_color.w);
    let up_direct = max(globals.sun_dir.y, 0.0) * globals.sky_color.w + abs(globals.sun_dir.y) * globals.ground_color.w;
    let up = globals.sky_color.rgb * globals.sun_dir.w + vec3<f32>(up_direct);
    let exposure = 1.0 / max(max(up.r, max(up.g, up.b)), 1.0);
    return clamp(albedo * (raw * exposure), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_lit(in: Varyings) -> @location(0) vec4<f32> {
    let len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / len, len > 1e-5);
    let material = in.feature.y;
    let selected = abs(f32(in.feature.x) - draw.params.z) < 0.5;
    var albedo = in.color.rgb;
    let scheme = globals.pin_destination.w;
    if (scheme > 0.0) {
        albedo = mix(albedo, dark_remap(albedo, material == CLASS_PAPER), scheme);
    }
    if (selected) {
        albedo = mix(albedo, globals.highlight.rgb, globals.highlight.w);
    }
    if (material == CLASS_EDGE) {
        // Wall-top hairlines stay crisp whatever the light does.
        return vec4<f32>(display(albedo), in.opacity);
    }
    if (material == CLASS_PAPER && !selected) {
        // In plan, wall tops are inked in so walls read as drawn lines.
        albedo *= 1.0 - 0.5 * globals.params.z * smoothstep(0.6, 0.9, n.y);
    }
    var color = shade(n, albedo);
    var alpha = in.opacity;
    if (material == CLASS_GLASS) {
        alpha = in.opacity * in.color.a;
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
