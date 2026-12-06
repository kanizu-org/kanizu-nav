// Route ribbon with its endpoint pins, in two passes.
//
// `Globals` is the block of mesh.wgsl, member for member.

struct Globals {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    sky_color: vec4<f32>,
    ground_color: vec4<f32>,
    eye: vec4<f32>,
    highlight: vec4<f32>,
    backdrop: vec4<f32>,
    route_color: vec4<f32>,
    route_done: vec4<f32>,
    route_casing: vec4<f32>,
    params: vec4<f32>,
    // rgb = origin pin colour, w = screen-clamped ribbon half-width in metres.
    pin_origin: vec4<f32>,
    // rgb = destination pin colour, w = dark_remap scheme (0 light .. 1 dark).
    pin_destination: vec4<f32>,
    // rgb = route outer rim colour, w unused.
    route_rim: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct RouteIn {
    @location(0) position: vec3<f32>,
    // World-space unit offset direction (including miter scale) per unit half-width; zero on pins.
    @location(1) offset: vec3<f32>,
    // Real metres walked from the origin.
    @location(2) along: f32,
    // -1 .. 1 across the ribbon. On an endpoint pin: 2 (centre) .. 3 (rim),
    // positive for the origin and negative for the destination.
    @location(3) across: f32,
};

struct RouteVaryings {
    @builtin(position) clip: vec4<f32>,
    @location(0) along: f32,
    @location(1) across: f32,
};

@vertex
fn vs_route(in: RouteIn) -> RouteVaryings {
    var out: RouteVaryings;
    let world = in.position + in.offset * globals.pin_origin.w;
    out.clip = globals.view_proj * vec4<f32>(world, 1.0);
    out.along = in.along;
    out.across = in.across;
    return out;
}

// What reaches the target. An sRGB target encodes linear light in hardware;
// a linear one (backdrop.w = 1) stores what it is given, so it is encoded here.
fn display(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3<f32>(0.0));
    let encoded = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
    return mix(color, encoded, globals.backdrop.w);
}

fn pin_tint(across: f32) -> vec3<f32> {
    return select(globals.pin_destination.rgb, globals.pin_origin.rgb, across > 0.0);
}

// Pass 2: the ribbon where it is in view (opaque, depth-writing).
// Bands across `abs(across)`:
//   0.00 .. 0.58  core (with chevrons flowing towards the destination)
//   0.58 .. 0.70  crisp outer rim
//   0.70 .. 0.94  casing
//   0.94 .. 1.00  hairline darkening casing 18% toward ink
// A pin is a disc of its end's colour inside a casing rim, with a casing dot at its centre.
@fragment
fn fs_route_visible(in: RouteVaryings) -> @location(0) vec4<f32> {
    let edge = abs(in.across);
    let aa = clamp(fwidth(in.across) * 1.25, 0.0001, 0.25);
    let ahead = step(globals.route_done.w, in.along);
    var core_col = mix(globals.route_done.rgb, globals.route_color.rgb, ahead);
    let rim_col = mix(globals.route_done.rgb, globals.route_rim.rgb, ahead);

    let spacing = max(globals.route_casing.w, 0.5);
    let phase = fract((in.along - globals.params.y * globals.params.x) / spacing + edge * 0.16);
    let aa_along = clamp(fwidth(in.along) / spacing * 1.5, 0.0001, 0.25);
    let chevron = smoothstep(0.0, aa_along, phase) * (1.0 - smoothstep(0.17, 0.17 + aa_along, phase));
    let in_core = 1.0 - smoothstep(0.58 - aa, 0.58 + aa, edge);
    core_col = mix(core_col, vec3<f32>(1.0, 1.0, 1.0), chevron * in_core * ahead * 0.62);

    let hairline_ink = mix(vec3<f32>(0.0), vec3<f32>(0.35), globals.pin_destination.w);
    let hairline = mix(globals.route_casing.rgb, hairline_ink, 0.18);
    let in_casing = 1.0 - smoothstep(0.94 - aa, 0.94 + aa, edge);
    let in_rim = 1.0 - smoothstep(0.70 - aa, 0.70 + aa, edge);
    var color = mix(hairline, globals.route_casing.rgb, in_casing);
    color = mix(color, rim_col, in_rim);
    color = mix(color, core_col, in_core);

    let radius = edge - 2.0;
    let disc = 1.0 - smoothstep(0.78 - aa, 0.78 + aa, radius);
    let dot = 1.0 - smoothstep(0.26 - aa, 0.26 + aa, radius);
    let pin = mix(globals.route_casing.rgb, mix(pin_tint(in.across), globals.route_casing.rgb, dot), disc);
    return vec4<f32>(display(select(color, pin, edge > 1.5)), 1.0);
}

// Pass 1: the ribbon where a slab or wall hides it, as a dashed faint tint.
@fragment
fn fs_route_xray(in: RouteVaryings) -> @location(0) vec4<f32> {
    let edge = abs(in.across);
    let aa = clamp(fwidth(in.across) * 1.25, 0.0001, 0.25);
    let is_pin = edge > 1.5;
    let body = select(1.0 - smoothstep(0.86 - aa, 0.86 + aa, edge), 1.0, is_pin);
    let spacing = max(globals.route_casing.w, 0.5);
    let dash_phase = fract(in.along / spacing);
    let da = clamp(fwidth(in.along) / spacing * 1.5, 0.0001, 0.25);
    let dash = select(smoothstep(0.0, da, dash_phase) * (1.0 - smoothstep(0.60 - da, 0.60, dash_phase)), 1.0, is_pin);
    let ahead = step(globals.route_done.w, in.along);
    let color = select(mix(globals.route_done.rgb, globals.route_color.rgb, ahead), pin_tint(in.across), is_pin);
    return vec4<f32>(display(color), globals.route_color.w * body * dash);
}
