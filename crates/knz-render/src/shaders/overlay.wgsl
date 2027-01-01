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
    // rgb = route outer rim colour, w = slab thickness in metres.
    route_rim: vec4<f32>,
    // x = walked metres of the next maneuver (< 0 for none), y = arrowhead
    // length in metres, z = upward-cutaway tip start (< 0 for none), w = cutaway arrowhead length.
    nav_cue: vec4<f32>,
    // xyz = accuracy halo centre on the walking surface, w = 1-sigma radius in metres.
    halo: vec4<f32>,
    // rgb = accuracy halo tint, w = its opacity.
    halo_tint: vec4<f32>,
    // xyz = camera-side cutback normal [nx, 0, nz], w = cut_y_min for `fs_lit_pip`.
    pip_cut_plane: vec4<f32>,
    // xyz = cutback plane origin in world space, w = section-cut edge highlight width.
    pip_cut_origin: vec4<f32>,
    // xy = outdoor haze centre (cx, cz), zw = station indoor half-extents (inner_hx, inner_hz).
    haze_box: vec4<f32>,
    // xy = outdoor ground half-extents, z = inner fade ratio, w = LOD1 building rise factor.
    haze_params: vec4<f32>,
    // xy = visible station protect box centre (cx, cz), zw = half-extents (hx, hz; <= 0 disables).
    bldg_protect_box: vec4<f32>,
    // x = y_target, y = feather_m, z = clearance_m, w = corridor_r_m (<= 0 disables corridor).
    bldg_protect_params: vec4<f32>,
    // xy = corridor P0.xz, zw = corridor P1.xz.
    bldg_corridor: vec4<f32>,
    // xy = landing world (x, z), z = inner radius (18 m), w = outer radius (26 m; <= 0 disables).
    landing_portal: vec4<f32>,
    // x = ghost strength (0..1), y = xray window dip (0..0.60 when going DOWN, 0 when going UP),
    // z = continuation start_m (< 0 disables), w = continuation end_m.
    landing_params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct RouteIn {
    @location(0) position: vec3<f32>,
    // World-space unit offset direction (including miter scale) per unit half-width; zero on pins.
    @location(1) offset: vec3<f32>,
    // Real metres walked from the origin.
    @location(2) along: f32,
    // -1 .. 1 across the ribbon. On an endpoint pin: 2 (centre) .. 3 (rim),
    // positive for the origin and negative for the destination. On an upright
    // flight (a lift ride): 4 .. 6, its middle at 5. On an off-route tether:
    // 7 .. 8, its middle at 7.5.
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

const FLIGHT_CENTER: f32 = 5.0;
const TETHER_CENTER: f32 = 7.5;
const TETHER_DASH_CYCLE_M: f32 = 0.90;
// X-ray opacity of a flight hidden in its shaft: one continuous line, not dashes.
const FLIGHT_GLOW_ALPHA: f32 = 0.85;
// Opacity of the stretches on other storeys in a single-floor view.
const OFF_FLOOR_ALPHA: f32 = 0.26;
// Slightly softer opacity for off-floor upright elevator flights so crossed
// quads stay sleek inside the hoistway instead of harsh translucent X-fins.
const OFF_FLOOR_FLIGHT_ALPHA: f32 = 0.16;

fn is_tether(across: f32) -> bool {
    return abs(across) > 6.5;
}

fn is_flight(across: f32) -> bool {
    let a = abs(across);
    return a > 3.5 && a <= 6.5;
}

// -1 .. 1 across the ribbon, a flight's included; a pin's `across` as it is.
fn ribbon_across(across: f32) -> f32 {
    return select(across, across - FLIGHT_CENTER, is_flight(across));
}

fn is_pin(across: f32) -> bool {
    let a = abs(across);
    return a > 1.5 && a <= 3.5;
}

// A negative chevron speed marks a solid world line. Its constant along
// value selects the line's colour in both passes, independent of route time.
fn world_line(along: f32, alpha: f32) -> vec4<f32> {
    let color = select(globals.route_color.rgb, globals.route_done.rgb, along > 0.5);
    return vec4<f32>(display(color), alpha);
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
    if (globals.params.x < 0.0) {
        return world_line(in.along, 1.0);
    }
    let across = ribbon_across(in.across);
    let edge = abs(across);
    let aa = clamp(fwidth(in.across) * 1.25, 0.0001, 0.25);
    let tether = is_tether(in.across);
    let tether_edge = abs(abs(in.across) - TETHER_CENTER) * 2.0;
    let tether_aa = clamp(fwidth(in.across) * 2.5, 0.0001, 0.25);
    let tether_phase = fract(in.along / TETHER_DASH_CYCLE_M);
    let ahead = step(globals.route_done.w, in.along);
    var core_col = mix(globals.route_done.rgb, globals.route_color.rgb, ahead);
    let rim_col = mix(globals.route_done.rgb, globals.route_rim.rgb, ahead);

    let spacing = max(globals.route_casing.w, 0.5);
    let phase = fract((in.along - globals.params.y * globals.params.x) / spacing + edge * 0.16);
    let aa_along = clamp(fwidth(in.along) / spacing * 1.5, 0.0001, 0.25);
    // The next maneuver: a white arrowhead on the leg leaving it, as wide as
    // the core at its base and pointing on along the route, so the ribbon
    // bends on screen the way the banner's arrow does. Walked stretches and
    // flights never carry it; the flowing chevrons stand aside where it is.
    let arrow_len = max(globals.nav_cue.y, 0.01);
    let t = (in.along - globals.nav_cue.x) / arrow_len;
    let at = clamp(fwidth(in.along) / arrow_len * 1.5, 0.0001, 0.25);
    let arrow_on = select(0.0, 1.0, globals.nav_cue.x >= 0.0 && !is_flight(in.across)) * ahead;
    let along_arrow = arrow_on * smoothstep(-at, 0.0, t) * (1.0 - smoothstep(1.0, 1.0 + at, t));
    let arrow_half = 0.66 * clamp(1.0 - t, 0.0, 1.0);
    let arrow = along_arrow * (1.0 - smoothstep(arrow_half - aa, arrow_half + aa, edge));

    // Upward-leaving connector cutaway (+1.8 m): white arrowhead terminating cleanly at the clip tip.
    let cut_len = max(globals.nav_cue.w, 0.01);
    let tc = (in.along - globals.nav_cue.z) / cut_len;
    let atc = clamp(fwidth(in.along) / cut_len * 1.5, 0.0001, 0.25);
    let cut_on = select(0.0, 1.0, globals.nav_cue.z >= 0.0 && !is_flight(in.across)) * ahead;
    let along_cut = cut_on * smoothstep(-atc, 0.0, tc) * (1.0 - smoothstep(1.0, 1.0 + atc, tc));
    let cut_half = 0.66 * clamp(1.0 - tc, 0.0, 1.0);
    let cut_arrow = along_cut * (1.0 - smoothstep(cut_half - aa, cut_half + aa, edge));

    let any_along = max(along_arrow, along_cut);
    let any_arrow = max(arrow, cut_arrow);
    let chevron = smoothstep(0.0, aa_along, phase) * (1.0 - smoothstep(0.17, 0.17 + aa_along, phase)) * (1.0 - any_along);
    let in_core = 1.0 - smoothstep(0.58 - aa, 0.58 + aa, edge);
    core_col = mix(core_col, vec3<f32>(1.0, 1.0, 1.0), chevron * in_core * ahead * 0.62);

    let hairline_ink = mix(vec3<f32>(0.0), vec3<f32>(0.35), globals.pin_destination.w);
    let hairline = mix(globals.route_casing.rgb, hairline_ink, 0.18);
    let in_casing = 1.0 - smoothstep(0.94 - aa, 0.94 + aa, edge);
    let in_rim = 1.0 - smoothstep(0.70 - aa, 0.70 + aa, edge);
    var color = mix(hairline, globals.route_casing.rgb, in_casing);
    color = mix(color, rim_col, in_rim);
    color = mix(color, core_col, in_core);

    color = mix(color, vec3<f32>(1.0, 1.0, 1.0), any_arrow);

    let radius = edge - 2.0;
    let disc = 1.0 - smoothstep(0.78 - aa, 0.78 + aa, radius);
    let dot = 1.0 - smoothstep(0.26 - aa, 0.26 + aa, radius);
    let pin = mix(globals.route_casing.rgb, mix(pin_tint(in.across), globals.route_casing.rgb, dot), disc);

    // Subtle dashed off-route tether (`|across| ∈ 7..=8`): discard gaps in the opaque pass
    // after all derivatives (`fwidth`) have been computed uniformly above.
    if (tether && (tether_phase > 0.52 || tether_edge > 0.92)) {
        discard;
    }
    let tether_in_core = 1.0 - smoothstep(0.62 - tether_aa, 0.62 + tether_aa, tether_edge);
    let tether_col = mix(globals.route_casing.rgb, mix(globals.route_done.rgb, globals.route_color.rgb, 0.55), tether_in_core);
    let base = select(color, pin, is_pin(in.across));
    return vec4<f32>(display(select(base, tether_col, tether)), 1.0);
}

// Pass 1: the ribbon where a slab or wall hides it, as a dashed faint tint.
// A flight inside its opaque shaft glows through it as one continuous line.
@fragment
fn fs_route_xray(in: RouteVaryings) -> @location(0) vec4<f32> {
    if (globals.params.x < 0.0) {
        return world_line(in.along, globals.route_color.w);
    }
    let tether = is_tether(in.across);
    let across = ribbon_across(in.across);
    let edge = select(abs(across), abs(abs(in.across) - TETHER_CENTER) * 2.0, tether);
    let aa = clamp(fwidth(in.across) * select(1.25, 2.5, tether), 0.0001, 0.25);
    let pin = is_pin(in.across);
    let flight = is_flight(in.across);
    let body = select(1.0 - smoothstep(0.86 - aa, 0.86 + aa, edge), 1.0, pin);
    let spacing = select(max(globals.route_casing.w, 0.5), TETHER_DASH_CYCLE_M, tether);
    let dash_phase = fract(in.along / spacing);
    let da = clamp(fwidth(in.along) / spacing * 1.5, 0.0001, 0.25);
    let duty = select(0.60, 0.52, tether);
    let dash = select(smoothstep(0.0, da, dash_phase) * (1.0 - smoothstep(duty - da, duty, dash_phase)), 1.0, pin || flight);
    let ahead = step(globals.route_done.w, in.along);
    let ribbon_col = select(mix(globals.route_done.rgb, globals.route_color.rgb, ahead), pin_tint(in.across), pin);
    let tether_col = mix(globals.route_done.rgb, globals.route_color.rgb, 0.55);
    let color = select(ribbon_col, tether_col, tether);
    let alpha = select(select(globals.route_color.w, FLIGHT_GLOW_ALPHA, flight), globals.route_color.w * 0.75, tether);
    return vec4<f32>(display(color), alpha * body * dash);
}

// Pass 0 (single floor): the stretches on other storeys, a faint continuous
// tint that hints where the route goes without hiding the active storey.
@fragment
fn fs_route_offfloor(in: RouteVaryings) -> @location(0) vec4<f32> {
    let across = ribbon_across(in.across);
    let edge = abs(across);
    let aa = clamp(fwidth(in.across) * 1.25, 0.0001, 0.25);
    let body = 1.0 - smoothstep(0.86 - aa, 0.86 + aa, edge);
    let ahead = step(globals.route_done.w, in.along);
    let start_m = globals.landing_params.z;
    let end_m = globals.landing_params.w;
    let lg_strength = globals.landing_params.x;
    let flight = is_flight(in.across);
    let base_alpha = select(select(OFF_FLOOR_ALPHA, OFF_FLOOR_FLIGHT_ALPHA, flight), 0.0, globals.params.z > 0.5);
    var color = mix(globals.route_done.rgb, globals.route_color.rgb, ahead);
    var alpha = base_alpha;
    let dash_cycle = 1.4;
    let dash_phase = fract((in.along - max(start_m, 0.0)) / dash_cycle);
    let da = clamp(fwidth(in.along) / dash_cycle * 1.5, 0.0001, 0.25);
    let dash = smoothstep(0.0, da, dash_phase) * (1.0 - smoothstep(0.58 - da, 0.58, dash_phase));
    if (start_m >= 0.0 && lg_strength > 0.001 && in.along >= start_m && in.along <= end_m && !flight) {
        let fade_start = max(start_m, end_m - 6.0);
        let tail_fade = 1.0 - smoothstep(fade_start, max(end_m, fade_start + 0.01), in.along);
        let cont_weight = lg_strength * tail_fade;
        let in_core = 1.0 - smoothstep(0.62 - aa, 0.62 + aa, edge);
        let cont_col = mix(globals.route_casing.rgb, globals.route_color.rgb, in_core);
        color = mix(color, cont_col, cont_weight);
        alpha = mix(base_alpha, 0.78 * dash, cont_weight);
    }
    return vec4<f32>(display(color), alpha * body);
}

// The traveller's accuracy halo: a soft route-tinted disc on the walking
// surface around the raw estimate, its edge at one sigma. Six vertices from
// `vertex_index`, no buffer; its opacity fades as confidence rises.
struct HaloVaryings {
    @builtin(position) clip: vec4<f32>,
    // Position in sigmas from the centre.
    @location(0) local: vec2<f32>,
};

// The quad reaches a little past one sigma, for the edge's anti-aliasing.
const HALO_REACH: f32 = 1.15;

@vertex
fn vs_halo(@builtin(vertex_index) index: u32) -> HaloVaryings {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let local = corners[index] * HALO_REACH;
    let world = globals.halo.xyz + vec3<f32>(local.x, 0.0, local.y) * globals.halo.w;
    var out: HaloVaryings;
    out.clip = globals.view_proj * vec4<f32>(world, 1.0);
    out.local = local;
    return out;
}

@fragment
fn fs_halo(in: HaloVaryings) -> @location(0) vec4<f32> {
    let d = length(in.local);
    let aa = clamp(fwidth(d) * 1.25, 0.0001, 0.25);
    // Fuller towards the rim than at the dot, with a crisper ring at one sigma.
    let fill = (1.0 - smoothstep(1.0 - aa, 1.0 + aa, d)) * mix(0.55, 1.0, clamp(d, 0.0, 1.0));
    let ring = 1.0 - smoothstep(0.0, 2.0 * aa + 0.02, abs(d - 1.0 + aa));
    let alpha = globals.halo_tint.w * clamp(max(fill, ring * 1.6), 0.0, 1.0);
    return vec4<f32>(display(globals.halo_tint.rgb), alpha);
}
