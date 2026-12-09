// The 2D plan: flat IMDF fills and outlines of constant width on screen,
// unlit, so every pixel is its ink exactly (Kanizu's map/paint.rs).
//
// `Globals` and `Draw` are the blocks of mesh.wgsl, member for member.
// WebGL2-safe: uniform buffers only, no base vertex or first instance.

struct Globals {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    sky_color: vec4<f32>,
    ground_color: vec4<f32>,
    eye: vec4<f32>,
    // rgb = selection tint, w = tint strength.
    highlight: vec4<f32>,
    // rgb = backdrop, w = 1 when the target does not encode sRGB itself.
    backdrop: vec4<f32>,
    route_color: vec4<f32>,
    route_done: vec4<f32>,
    route_casing: vec4<f32>,
    params: vec4<f32>,
    pin_origin: vec4<f32>,
    pin_destination: vec4<f32>,
    route_rim: vec4<f32>,
    // x = walked metres of the next maneuver (< 0 for none), y = arrowhead
    // length in metres, zw unused.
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

struct Draw {
    // Lifts the plan to its storey's slab.
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    // x = plan opacity (1.0 in pure 2D; mid-tilt cross-fade alpha in `plan_color`),
    // y = outline width as a fraction of half the viewport's width,
    // z = selected unit (or a value no unit reaches),
    // w = the same width as a fraction of half the viewport's height.
    params: vec4<f32>,
};

// Linear RGBA of every ink, indexed by `knz_scene::plan::Ink`.
struct Inks {
    colors: array<vec4<f32>, 40>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var<uniform> draw: Draw;
@group(2) @binding(0) var<uniform> inks: Inks;

struct FillIn {
    // World (x, z).
    @location(0) position: vec2<f32>,
    // x = ink, y = unit.
    @location(1) ink: vec2<u32>,
};

struct SegmentIn {
    // World (x, z) of both ends.
    @location(0) ends: vec4<f32>,
    // x = ink, y = IMDF paint order (0..=8).
    @location(1) ink: vec2<u32>,
};

struct Varyings {
    // Mid-tilt plan colour pass tests depth with Equal against `plan_prepass`.
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) world_xz: vec2<f32>,
};

// Vertical separation per IMDF paint layer (2 mm) so `plan_prepass` resolves
// overlapping fills and outlines cleanly into the depth buffer without double-blending.
const PLAN_LAYER_LIFT_M: f32 = 0.002;

// Maps fill `Ink` indices (knz_scene::plan::Ink) to their IMDF paint order (0..=5).
fn fill_order(ink: u32) -> f32 {
    if (ink == 8u) { return 0.0; }  // Venue
    if (ink == 9u) { return 1.0; }  // Building
    if (ink == 10u) { return 2.0; } // Level
    if (ink == 11u) { return 3.0; } // Section
    if (ink == 12u) { return 5.0; } // Fixture
    return 4.0;                     // Units (0..=7)
}

fn on_slab(xz: vec2<f32>, lift_m: f32) -> vec4<f32> {
    return globals.view_proj * (draw.model * vec4<f32>(xz.x, lift_m, xz.y, 1.0));
}

@vertex
fn vs_plan_fill(in: FillIn) -> Varyings {
    var out: Varyings;
    let lift_m = (fill_order(in.ink.x) + 1.0) * PLAN_LAYER_LIFT_M;
    out.clip = on_slab(in.position, lift_m);
    var color = inks.colors[min(in.ink.x, 39u)].rgb;
    if (abs(f32(in.ink.y) - draw.params.z) < 0.5) {
        color = mix(color, globals.highlight.rgb, globals.highlight.w);
    }
    out.color = vec4<f32>(color, draw.params.x);
    out.world_xz = in.position;
    return out;
}

// One segment as two triangles, six vertices: the outline's width either
// side of it on screen, and half that past each end so corners close.
@vertex
fn vs_plan_segment(@builtin(vertex_index) corner: u32, in: SegmentIn) -> Varyings {
    var out: Varyings;
    let lift_m = (7.0 + f32(min(in.ink.y, 8u))) * PLAN_LAYER_LIFT_M;
    var a = on_slab(in.ends.xy, lift_m);
    var b = on_slab(in.ends.zw, lift_m);
    var xz_a = in.ends.xy;
    var xz_b = in.ends.zw;
    // Clip to the near plane before the divide: while the lens eases from
    // perspective to flat, a long segment can run behind the eye, and an end
    // with w <= 0 would flip or twist the quad. Under every blend of the
    // camera's lenses z >= 0 keeps w >= the near distance (at least 0.5).
    let behind = a.z < 0.0 && b.z < 0.0;
    if (!behind && a.z < 0.0) {
        let t_clip = a.z / (a.z - b.z);
        a = mix(a, b, t_clip);
        xz_a = mix(xz_a, xz_b, t_clip);
    } else if (!behind && b.z < 0.0) {
        let t_clip = b.z / (b.z - a.z);
        b = mix(b, a, t_clip);
        xz_b = mix(xz_b, xz_a, t_clip);
    }
    if (behind || a.w <= 0.0 || b.w <= 0.0) {
        out.clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
        out.color = vec4<f32>(0.0);
        out.world_xz = vec2<f32>(0.0);
        return out;
    }
    // Corners 0 1 2 / 3 4 5 of the quad a- b- b+ / a- b+ a+.
    let at_b = corner == 1u || corner == 2u || corner == 4u;
    let side = select(-0.5, 0.5, corner == 2u || corner == 4u || corner == 5u);
    let width = draw.params.yw;
    // The segment's direction on screen, in outline widths, so x and y agree.
    let d = (b.xy / b.w - a.xy / a.w) / width;
    let len = length(d);
    var t = vec2<f32>(0.0, 0.0);
    if (len > 1e-6) {
        t = d / len;
    }
    let n = vec2<f32>(-t.y, t.x);
    let offset = (n * side + t * select(-0.5, 0.5, at_b)) * width;
    let p = select(a, b, at_b);
    out.clip = vec4<f32>(p.xy + offset * p.w, p.zw);
    out.color = vec4<f32>(inks.colors[min(in.ink.x, 39u)].rgb, draw.params.x);
    out.world_xz = select(xz_a, xz_b, at_b);
    return out;
}

// What reaches the target. An sRGB target encodes linear light in hardware;
// a linear one (backdrop.w = 1) stores what it is given, so it is encoded here.
fn display(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3<f32>(0.0));
    let encoded = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
    return mix(color, encoded, globals.backdrop.w);
}

@fragment
fn fs_plan(in: Varyings) -> @location(0) vec4<f32> {
    var alpha = in.color.a;
    if (globals.landing_portal.w > 0.0) {
        let dist_xz = length(in.world_xz - globals.landing_portal.xy);
        if (draw.params.z < -100.0) {
            alpha *= 1.0 - smoothstep(globals.landing_portal.z, globals.landing_portal.w, dist_xz);
        } else if (globals.landing_params.y > 0.0 && draw.params.z > -50.0) {
            let win = 1.0 - smoothstep(12.0, 18.0, dist_xz);
            let dip_2d = min(globals.landing_params.y * 0.9167, 0.55);
            alpha = mix(alpha, alpha * (1.0 - dip_2d), win);
        }
    }
    return vec4<f32>(display(in.color.rgb), alpha);
}

// Depth prepass for mid-tilt plan cross-fade: colour writes are masked off so
// `plan_color` (`CompareFunction::Equal`) blends only the single topmost IMDF
// layer at every pixel with zero double-darkening.
@fragment
fn fs_plan_depth_only(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
