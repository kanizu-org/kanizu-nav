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
    // 0 in 3D), w = exploded world y clip plane for `fs_lit_clip`.
    params: vec4<f32>,
    // rgb = origin pin colour, w = screen-clamped ribbon half-width in metres.
    pin_origin: vec4<f32>,
    // rgb = destination pin colour, w = dark_remap scheme (0 light .. 1 dark).
    pin_destination: vec4<f32>,
    // rgb = route outer rim colour, w = slab thickness in metres (set with or without a route).
    route_rim: vec4<f32>,
    // x = walked metres of the next maneuver (< 0 for none), y = arrowhead
    // length in metres, z = upward-cutaway tip start (< 0 for none), w = cutaway arrowhead length.
    nav_cue: vec4<f32>,
    // xyz = accuracy halo centre on the walking surface, w = 1-sigma radius in metres.
    halo: vec4<f32>,
    // rgb = accuracy halo tint, w = its opacity.
    halo_tint: vec4<f32>,
    // xyz = camera-side cutback normal [nx, 0, nz], w = cut_y_min (> 1e5 disables) for `fs_lit_pip`.
    pip_cut_plane: vec4<f32>,
    // xyz = cutback plane origin in world space, w = section-cut edge highlight width in metres.
    pip_cut_origin: vec4<f32>,
    // xy = outdoor haze centre (cx, cz), zw = station indoor half-extents (inner_hx, inner_hz).
    haze_box: vec4<f32>,
    // xy = outdoor ground half-extents (outer_hx, outer_hz; <= 0 disables),
    // z = inner fade ratio (~0.65), w = LOD1 building rise factor (0..1).
    haze_params: vec4<f32>,
};

struct Draw {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    // x = opacity, y = stepped stack recession r (0 on the active storey; +2 on railway context),
    // z = highlighted feature id (or a value no id reaches), w = exploded world y of the storey's
    // walking surface (far below everything for geometry of no single storey: context with
    // no storey, +2 and far below, is the background streetscape).
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var<uniform> draw: Draw;

const CLASS_PAPER: u32 = 1u;
const CLASS_GLASS: u32 = 2u;
const CLASS_METAL: u32 = 3u;
const CLASS_AO: u32 = 4u;
const CLASS_EDGE: u32 = 5u;
const BUILDING_MAX_HEIGHT_M: f32 = 400.0;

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
    // Height above the storey's walking surface: the slab band is below 0.
    @location(4) h_rel: f32,
    // Exploded world-space position for metallic specular and `fs_lit_clip`.
    @location(5) world_pos: vec3<f32>,
};

fn finish(world: vec3<f32>, normal: vec3<f32>, in: VertexIn, h_rel: f32) -> Varyings {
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
    out.h_rel = h_rel;
    out.world_pos = world;
    return out;
}

@vertex
fn vs_mesh(in: VertexIn) -> Varyings {
    let world = (draw.model * vec4<f32>(in.position.xyz, 1.0)).xyz;
    let normal = (draw.normal * vec4<f32>(in.normal.xyz, 0.0)).xyz;
    return finish(world, normal, in, world.y - draw.params.w);
}

// Rising LOD1 surrounding neighbor buildings: `in.position.xyz` is the base
// footprint position at `base_z_m` and `in.position.w` encodes `extrude_dy / 400.0`.
// `world_y = base_y + extrude_dy * building_rise + ground_y_offset` with zero CPU updates.
@vertex
fn vs_building(in: VertexIn) -> Varyings {
    let base_world = (draw.model * vec4<f32>(in.position.xyz, 1.0)).xyz;
    let extrude_dy = max(in.position.w, 0.0) * BUILDING_MAX_HEIGHT_M;
    let world = vec3<f32>(base_world.x, base_world.y + extrude_dy * globals.haze_params.w, base_world.z);
    let normal = (draw.normal * vec4<f32>(in.normal.xyz, 0.0)).xyz;
    return finish(world, normal, in, in.color.r);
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
    // A prop stands on its slab: none of it is in the slab band.
    return finish(world, normal, in, 1.0);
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

// The background streetscape on a dark canvas: Kanizu bakes it for daylight,
// so its luminance is compressed gently into the twilight indigo-slate band
// (#222936 to #364257) and its own hue kept only as a faint tint: no green or
// water accent glares.
const STREET_DARK_LO: vec3<f32> = vec3<f32>(0.0160, 0.0222, 0.0369); // #222936
const STREET_DARK_HI: vec3<f32> = vec3<f32>(0.0369, 0.0545, 0.0953); // #364257

fn street_dark(albedo: vec3<f32>) -> vec3<f32> {
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    let y = dot(albedo, luma);
    let base = mix(STREET_DARK_LO, STREET_DARK_HI, smoothstep(0.05, 0.9, y));
    let hue = albedo * (dot(base, luma) / max(y, 1e-4));
    return mix(base, hue, 0.25);
}

// Stepped stack recession, mirroring `knz_scene::recede`. A storey `s` ranks
// below the active one recedes by r = clamp(1 - 0.62^s, 0, 0.82): its chroma
// drains towards its own luminance and the lit colour veils towards cool
// slate. High-chroma wayfinding accents (lift caps, tactile strips, fare
// gates) keep more of both; railway context past r = 0.5 keeps none.
const VEIL_LIGHT: vec3<f32> = vec3<f32>(0.6867, 0.7157, 0.7454); // #D8DCE0
const VEIL_DARK: vec3<f32> = vec3<f32>(0.0176, 0.0232, 0.0296); // #242A30

fn saturation(c: vec3<f32>) -> f32 {
    let cmax = max(c.r, max(c.g, c.b));
    let cmin = min(c.r, min(c.g, c.b));
    return (cmax - cmin) / max(cmax, 1e-5);
}

fn accent_keep(albedo: vec3<f32>, r: f32, rail: bool) -> f32 {
    let tamed = rail && r >= 0.5;
    return select(smoothstep(0.35, 0.55, saturation(albedo)), 0.0, tamed);
}

fn recede_albedo(albedo: vec3<f32>, r: f32, rail: bool, keep: f32) -> vec3<f32> {
    let y = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
    var k = r * mix(1.0, 0.45, keep);
    if (rail && r >= 0.5) {
        k = min(1.0, r + 0.25);
    }
    return mix(albedo, vec3<f32>(y), k);
}

fn veil(color: vec3<f32>, r: f32, keep: f32) -> vec3<f32> {
    let slate = mix(VEIL_LIGHT, VEIL_DARK, globals.pin_destination.w);
    return mix(color, slate, r * mix(0.75, 0.35, keep));
}

// Soft radial distance haze outside the station's indoor `slab_bounds` AABB:
// 0.0 across the indoor station and immediate apron, smoothstepping to 1.0 at
// the outer outdoor-ground boundary so streetscape, buildings, and tracks
// dissolve seamlessly into the backdrop with no rectangular cutoff.
fn outdoor_haze(world_xz: vec2<f32>) -> f32 {
    let outer_half = globals.haze_params.xy;
    if (outer_half.x <= 0.0 || outer_half.y <= 0.0) {
        return 0.0;
    }
    let inner_half = globals.haze_box.zw;
    let rel = abs(world_xz - globals.haze_box.xy);
    let margin = max(outer_half - inner_half, vec2<f32>(1.0, 1.0));
    let norm = max(rel - inner_half, vec2<f32>(0.0, 0.0)) / margin;
    let r = length(norm);
    return smoothstep(globals.haze_params.z, 1.0, r);
}

// The sides and underside of a storey's slab, `h` below its walking surface
// (`h < -0.02` relative to the floor datum): a skirt that darkens towards its
// foot and a crisp shaded soffit so suspended slabs read cleanly.
fn slab_shade(h: f32, n: vec3<f32>) -> f32 {
    let t = max(globals.route_rim.w, 0.01);
    if (h >= -0.02 || h < -2.0) {
        return 1.0;
    }
    if (n.y < -0.5) {
        return 0.70;
    }
    if (n.y < 0.5) {
        return mix(0.74, 0.92, clamp((h + t) / t, 0.0, 1.0));
    }
    return 1.0;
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

fn shade_fragment(in: Varyings) -> vec4<f32> {
    let len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / len, len > 1e-5);
    let material = in.feature.y;
    let selected = abs(f32(in.feature.x) - draw.params.z) < 0.5;
    var albedo = in.color.rgb;
    let scheme = globals.pin_destination.w;
    let rail = draw.params.y > 1.5;
    // Context of no storey (no slab under it) is the background streetscape.
    let street = rail && draw.params.w < -1.0e5;
    if (scheme > 0.0) {
        let dark = select(dark_remap(albedo, material == CLASS_PAPER), street_dark(albedo), street);
        albedo = mix(albedo, dark, scheme);
    }
    if (selected) {
        albedo = mix(albedo, globals.highlight.rgb, globals.highlight.w);
    }
    let r = clamp(draw.params.y - select(0.0, 2.0, rail), 0.0, 1.0);
    let keep = accent_keep(albedo, r, rail);
    albedo = recede_albedo(albedo, r, rail, keep);
    if (material == CLASS_EDGE) {
        // Wall-top hairlines stay crisp whatever the light does, and recede with their storey.
        var edge_col = veil(albedo, r, keep);
        if (rail) {
            edge_col = mix(edge_col, globals.backdrop.rgb, outdoor_haze(in.world_pos.xz));
        }
        return vec4<f32>(display(edge_col), in.opacity);
    }
    if (material == CLASS_PAPER && !selected) {
        // In plan, wall tops are inked in so walls read as drawn lines.
        albedo *= 1.0 - 0.5 * globals.params.z * smoothstep(0.6, 0.9, n.y);
    }
    // A receded storey's relief is compressed: its faces turn towards the sky together.
    let relief = normalize(mix(n, vec3<f32>(0.0, 1.0, 0.0), 0.6 * r));
    var color = shade(relief, albedo) * slab_shade(in.h_rel, n);
    if (material == CLASS_METAL) {
        // Subtle Blinn-Phong metallic sheen on escalators, comb plates, gates and handrails.
        let v_raw = globals.eye.xyz - in.world_pos;
        let v_len = length(v_raw);
        if (v_len > 1e-5) {
            let v = v_raw / v_len;
            let h_raw = globals.sun_dir.xyz + v;
            let h_len = length(h_raw);
            if (h_len > 1e-5) {
                let half_vec = h_raw / h_len;
                let ndoth = max(dot(relief, half_vec), 0.0);
                let spec = pow(ndoth, 32.0) * 0.22 * (1.0 - 0.7 * r);
                color = clamp(color + vec3<f32>(spec), vec3<f32>(0.0), vec3<f32>(1.0));
            }
        }
    }
    color = veil(color, r, keep);
    var alpha = in.opacity;
    if (material == CLASS_GLASS) {
        alpha = in.opacity * in.color.a;
    }
    if (selected) {
        color = mix(color, globals.highlight.rgb, 0.10);
    }
    if (rail) {
        color = mix(color, globals.backdrop.rgb, outdoor_haze(in.world_pos.xz));
    }
    return vec4<f32>(display(color), alpha);
}

// Main opaque/ghost/glass fragment shader: 100% free of `discard` so mobile
// TBDR Early-Z hidden surface removal stays active across every floor slab.
@fragment
fn fs_lit(in: Varyings) -> @location(0) vec4<f32> {
    return shade_fragment(in);
}

// Dedicated cutaway-clip fragment shader used ONLY for upward-leaving connectors
// clipped at head height (`globals.params.w`).
@fragment
fn fs_lit_clip(in: Varyings) -> @location(0) vec4<f32> {
    if (in.world_pos.y > globals.params.w) {
        discard;
    }
    return shade_fragment(in);
}

// Dedicated cutaway PiP fragment shader: cuts back camera-side overhanging upper slabs
// and walls above `globals.pip_cut_plane.w` while keeping `fs_lit` 100% discard-free
// for TBDR Early-Z HSR on the main pass.
@fragment
fn fs_lit_pip(in: Varyings) -> @location(0) vec4<f32> {
    if (in.world_pos.y >= globals.pip_cut_plane.w) {
        let d = dot(in.world_pos.xz - globals.pip_cut_origin.xz, globals.pip_cut_plane.xz);
        if (d > 0.0) {
            discard;
        }
        let base = shade_fragment(in);
        let edge_w = max(globals.pip_cut_origin.w, 0.001);
        let edge = 1.0 - smoothstep(0.0, edge_w, -d);
        let rim = mix(vec3<f32>(0.88, 0.90, 0.93), vec3<f32>(0.36, 0.42, 0.48), globals.pin_destination.w);
        return vec4<f32>(mix(base.rgb, display(rim), edge * 0.45), base.a);
    }
    return shade_fragment(in);
}

// Depth prepass of the ghost and rising-building layers: colour writes are masked off.
@fragment
fn fs_depth_only(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

// Apple Maps Light & Dark frosted translucent LOD1 architectural palette (linear RGB).
const BLDG_LIGHT_ROOF: vec3<f32> = vec3<f32>(0.8632, 0.8388, 0.7913);    // #EFECE6 sunlit warm alabaster
const BLDG_LIGHT_FACADE: vec3<f32> = vec3<f32>(0.7084, 0.6795, 0.6240);  // #DBD7CF cool warm-stone
const BLDG_LIGHT_RIM: vec3<f32> = vec3<f32>(0.9560, 0.9387, 0.9047);     // #FAF8F4 crisp roof-top rim
const BLDG_DARK_ROOF: vec3<f32> = vec3<f32>(0.0685, 0.1022, 0.1878);     // #4A5A78 luminous twilight slate-indigo
const BLDG_DARK_FACADE: vec3<f32> = vec3<f32>(0.0296, 0.0437, 0.0844);   // #303B52 deep twilight slate
const BLDG_DARK_RIM: vec3<f32> = vec3<f32>(0.1559, 0.2232, 0.3813);      // #6E82A6 cool moonlight rim
const BLDG_DARK_BASE_AO: vec3<f32> = vec3<f32>(0.0103, 0.0144, 0.0262);  // #1A202D ground-contact darkening

// Frosted translucent rising LOD1 neighbor buildings, rendered at `Equal` depth
// after `building_prepass` (`fs_depth_only`) so overlapping skyscrapers never
// double-blend. Completely free of `discard`.
@fragment
fn fs_building(in: Varyings) -> @location(0) vec4<f32> {
    let len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / len, len > 1e-5);
    let scheme = globals.pin_destination.w;
    let is_roof = max(in.color.g, smoothstep(0.65, 0.95, n.y));
    let h_t = clamp(in.h_rel, 0.0, 1.0);

    // Directional key + slight orthogonal separation so N/S/E/W facades read as crisp facets.
    let sun_len = length(globals.sun_dir.xyz);
    let key_dir = select(vec3<f32>(0.45, 0.78, 0.43), globals.sun_dir.xyz / sun_len, sun_len > 1e-5);
    let horiz_key = normalize(vec2<f32>(key_dir.x, key_dir.z) + vec2<f32>(1e-4, 0.0));
    let facade_key = dot(vec2<f32>(n.x, n.z), horiz_key) * 0.5 + 0.5;
    let facet = clamp(facade_key * 0.72 + abs(n.x) * 0.14 + 0.14, 0.0, 1.0);

    // Light mode: warm-alabaster roof, faceted stone walls, crisp roofline rim, ~0.88x base AO.
    let light_wall = mix(BLDG_LIGHT_FACADE * 0.90, BLDG_LIGHT_ROOF, facet * 0.55);
    let light_ao = mix(0.88, 1.0, smoothstep(0.0, 0.32, h_t));
    let light_rim = smoothstep(0.84, 1.0, h_t) * (1.0 - is_roof) * 0.38 + is_roof * 0.18;
    let light_col = mix(mix(light_wall * light_ao, BLDG_LIGHT_ROOF, is_roof), BLDG_LIGHT_RIM, light_rim);

    // Dark mode: twilight slate-indigo roof, moonlight-faceted deep slate walls, cool rim, #1A202D base AO.
    let dark_wall = mix(BLDG_DARK_FACADE * 0.88, BLDG_DARK_ROOF, facet * 0.52);
    let dark_wall_ao = mix(BLDG_DARK_BASE_AO, dark_wall, smoothstep(0.0, 0.35, h_t));
    let dark_rim = smoothstep(0.84, 1.0, h_t) * (1.0 - is_roof) * 0.36 + is_roof * 0.16;
    let dark_col = mix(mix(dark_wall_ao, BLDG_DARK_ROOF, is_roof), BLDG_DARK_RIM, dark_rim);

    var color = mix(light_col, dark_col, scheme);
    let base_alpha = mix(0.32, 0.36, scheme);
    let rise_fade = smoothstep(0.0, 0.15, globals.haze_params.w);
    let haze = outdoor_haze(in.world_pos.xz);
    color = mix(color, globals.backdrop.rgb, haze * 0.75);
    let alpha = base_alpha * in.opacity * rise_fade * (1.0 - haze);
    return vec4<f32>(display(color), alpha);
}
