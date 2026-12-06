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
    pin_origin: vec4<f32>,
    pin_destination: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct RouteIn {
    @location(0) position: vec3<f32>,
    // Real metres walked from the origin.
    @location(1) along: f32,
    // -1 .. 1 across the ribbon. On an endpoint pin: 2 (centre) .. 3 (rim),
    // positive for the origin and negative for the destination.
    @location(2) across: f32,
};

struct RouteVaryings {
    @builtin(position) clip: vec4<f32>,
    @location(0) along: f32,
    @location(1) across: f32,
};

@vertex
fn vs_route(in: RouteIn) -> RouteVaryings {
    var out: RouteVaryings;
    out.clip = globals.view_proj * vec4<f32>(in.position, 1.0);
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

// Pass 2: the ribbon where it is in view. White casing, blue core, chevrons
// flowing towards the destination, the walked part subdued. A pin is a disc
// of its end's colour inside a casing rim, with a casing dot at its centre.
@fragment
fn fs_route_visible(in: RouteVaryings) -> @location(0) vec4<f32> {
    let edge = abs(in.across);
    let aa = max(fwidth(in.across), 0.0001) * 1.25;
    let core = 1.0 - smoothstep(0.66 - aa, 0.66 + aa, edge);
    let ahead = step(globals.route_done.w, in.along);
    var body = mix(globals.route_done.rgb, globals.route_color.rgb, ahead);
    let spacing = max(globals.route_casing.w, 0.5);
    let phase = fract((in.along - globals.params.y * globals.params.x) / spacing + edge * 0.16);
    let aa_along = max(fwidth(in.along), 0.0001) / spacing * 1.5;
    let chevron = smoothstep(0.0, aa_along, phase) * (1.0 - smoothstep(0.17, 0.17 + aa_along, phase));
    body = mix(body, vec3<f32>(1.0, 1.0, 1.0), chevron * core * ahead * 0.62);
    let color = mix(globals.route_casing.rgb, body, core);

    let radius = edge - 2.0;
    let disc = 1.0 - smoothstep(0.78 - aa, 0.78 + aa, radius);
    let dot = 1.0 - smoothstep(0.26 - aa, 0.26 + aa, radius);
    let pin = mix(globals.route_casing.rgb, mix(pin_tint(in.across), globals.route_casing.rgb, dot), disc);
    return vec4<f32>(display(select(color, pin, edge > 1.5)), 1.0);
}

// Pass 1: the ribbon where a slab or wall hides it, as a faint tint.
@fragment
fn fs_route_xray(in: RouteVaryings) -> @location(0) vec4<f32> {
    let edge = abs(in.across);
    let aa = max(fwidth(in.across), 0.0001) * 1.25;
    let is_pin = edge > 1.5;
    let body = select(1.0 - smoothstep(0.86 - aa, 0.86 + aa, edge), 1.0, is_pin);
    let ahead = step(globals.route_done.w, in.along);
    let color = select(mix(globals.route_done.rgb, globals.route_color.rgb, ahead), pin_tint(in.across), is_pin);
    return vec4<f32>(display(color), globals.route_color.w * body);
}
