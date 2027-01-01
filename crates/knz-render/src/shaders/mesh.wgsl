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
const BUILDING_MAX_RADIUS_M: f32 = 128.0;
// Building role flags encoded in `in.feature.y` (all < CLASS_AO so `finish()` never biases clip.z).
const BLDG_FLAG_NEIGHBOR: u32 = 0u;
const BLDG_FLAG_HOST_CROWN: u32 = 1u;
const BLDG_FLAG_HOST_SOFFIT: u32 = 2u;
// Outdoor prop material roles encoded in `in.feature.x` when `draw.params.z < -12.0`.
const OUTDOOR_ROLE_ARCH: u32 = 0u;
const OUTDOOR_ROLE_FOLIAGE: u32 = 1u;
const OUTDOOR_ROLE_LAMP_GLOW: u32 = 2u;
const OUTDOOR_ROLE_SIGNAL_LENS: u32 = 3u;
const OUTDOOR_ROLE_LAMP_POOL: u32 = 4u;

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
    var out = finish(world, normal, in, world.y - draw.params.w);
    if (draw.params.z == -24.0) {
        out.clip = vec4<f32>(in.position.xy, 0.0, 1.0);
    }
    return out;
}

fn dist_seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let d2 = dot(ab, ab);
    let t = select(0.0, clamp(dot(p - a, ab) / max(d2, 1e-6), 0.0, 1.0), d2 > 1e-6);
    return length(p - (a + ab * t));
}

// Ray-vs-AABB projection along (u, v) -> (lat_gap, s_near, s_far).
fn box_ray_span(e: vec2<f32>, u: vec2<f32>, v: vec2<f32>, c: vec2<f32>, h: vec2<f32>) -> vec3<f32> {
    let r = c - e;
    let sc0 = dot(r, u);
    let ps = dot(r, v);
    let wp = h.x * abs(v.x) + h.y * abs(v.y);
    let lp = h.x * abs(u.x) + h.y * abs(u.y);
    let lg = max(abs(ps) - wp, 0.0);
    let lo = sc0 - lp;
    let hi = sc0 + lp;
    let sx = abs(u.x) > 1e-4;
    let sy = abs(u.y) > 1e-4;
    let ix = select(0.0, 1.0 / select(1.0, u.x, sx), sx);
    let iy = select(0.0, 1.0 / select(1.0, u.y, sy), sy);
    let tx0 = select(lo, (r.x - h.x) * ix, sx);
    let tx1 = select(hi, (r.x + h.x) * ix, sx);
    let ty0 = select(lo, (r.y - h.y) * iy, sy);
    let ty1 = select(hi, (r.y + h.y) * iy, sy);
    let rsn = max(min(tx0, tx1), min(ty0, ty1));
    let rsf = min(max(tx0, tx1), max(ty0, ty1));
    let sn0 = clamp(rsn, lo, hi);
    let sf0 = clamp(rsf, lo, hi);
    let c0 = r - h;
    let c1 = r + vec2<f32>(h.x, -h.y);
    let c2 = r + vec2<f32>(-h.x, h.y);
    let c3 = r + h;
    let sc = vec4<f32>(dot(c0, u), dot(c1, u), dot(c2, u), dot(c3, u));
    let dl = abs(vec4<f32>(dot(c0, v), dot(c1, v), dot(c2, v), dot(c3, v)));
    let md = min(min(dl.x, dl.y), min(dl.z, dl.w));
    let wt = exp(-max(dl - vec4<f32>(md), vec4<f32>(0.0)) / 6.0);
    let ws = max(dot(wt, vec4<f32>(1.0)), 1e-4);
    let sa = dot(wt, sc) / ws;
    let ds = sc - vec4<f32>(sa);
    let sp = sqrt(max(dot(wt, ds * ds) / ws, 0.0));
    let ti = smoothstep(0.0, 2.0, rsf - rsn) * (1.0 - smoothstep(0.0, 2.0, lg));
    return vec3<f32>(lg, mix(clamp(sa - sp, lo, hi), sn0, ti), mix(clamp(sa + sp, lo, hi), sf0, ti));
}

// Conservative per-building Slot A / Slot B router (building-constant inputs only).
fn building_in_sightline(bc: vec3<f32>, fh: f32, rb: f32) -> bool {
    let p = globals.bldg_protect_params;
    let yt = p.x;
    let fm = max(p.y, 1.0);
    let cm = p.z;
    let cr = p.w;
    let hb = globals.bldg_protect_box.z > 0.0 && globals.bldg_protect_box.w > 0.0;
    let hc = cr > 0.0;
    if (!hb && !hc) { return false; }
    let eye = globals.eye.xyz;
    let e = eye.xz;
    let tb = bc.xz - e;
    let db = length(tb);
    let top = bc.y + fh;
    if (hc) {
        let ro = cr + fm;
        if (db <= rb + ro + 4.0) { return true; }
        let r0 = globals.bldg_corridor.xy - e;
        let r1 = globals.bldg_corridor.zw - e;
        let l0 = length(r0);
        let l1 = length(r1);
        let in_f = dot(tb, r0) <= l0 * (l0 + rb + 4.0) || dot(tb, r1) <= l1 * (l1 + rb + 4.0);
        if (in_f) {
            let c0 = r0.x * tb.y - r0.y * tb.x;
            let e1 = r1 - r0;
            let t1 = tb - r0;
            let c1 = e1.x * t1.y - e1.y * t1.x;
            let c2 = r1.y * tb.x - r1.x * tb.y;
            let in_t = abs(r0.x * r1.y - r0.y * r1.x) > 1e-4
                && ((c0 >= 0.0 && c1 >= 0.0 && c2 >= 0.0) || (c0 <= 0.0 && c1 <= 0.0 && c2 <= 0.0));
            let dt = select(min(min(dist_seg(tb, vec2<f32>(0.0), r0), dist_seg(tb, vec2<f32>(0.0), r1)), dist_seg(tb, r0, r1)), 0.0, in_t);
            if (dt <= ro + rb + 4.0) {
                let sm = dist_seg(vec2<f32>(0.0), r0, r1);
                let rl = min(eye.y, mix(eye.y, yt, clamp((db + rb) / max(sm, 1.0), 0.0, 1.0)));
                if (top + ro + cm + 12.0 >= rl) { return true; }
            }
        }
    }
    if (hb) {
        if (db <= rb + 1.0) { return true; }
        let bcx = globals.bldg_protect_box.xy;
        let bh = globals.bldg_protect_box.zw;
        let u = tb / db;
        let v = vec2<f32>(-u.y, u.x);
        let sa = clamp(rb / db, 0.0, 0.999);
        let ca = sqrt(max(1.0 - sa * sa, 0.0));
        let ul = u * ca + v * sa;
        let ur = u * ca - v * sa;
        let sp = box_ray_span(e, u, v, bcx, bh);
        let spl = box_ray_span(e, ul, vec2<f32>(-ul.y, ul.x), bcx, bh);
        let spr = box_ray_span(e, ur, vec2<f32>(-ur.y, ur.x), bcx, bh);
        var lg = min(sp.x, min(spl.x, spr.x));
        var sn = min(sp.y, min(spl.y, spr.y));
        var snx = max(sp.y, max(spl.y, spr.y));
        var sf = max(sp.z, max(spl.z, spr.z));
        var dmin = min(sp.z - sp.y, min(spl.z - spl.y, spr.z - spr.y));
        for (var ci: u32 = 0u; ci < 4u; ci = ci + 1u) {
            let sx = select(-1.0, 1.0, (ci & 1u) != 0u);
            let sy = select(-1.0, 1.0, (ci & 2u) != 0u);
            let tc = bcx + vec2<f32>(sx * bh.x, sy * bh.y) - e;
            let lc = length(tc);
            if (lc > 1e-3 && (ur.x * tc.y - ur.y * tc.x) >= 0.0 && (tc.x * ul.y - tc.y * ul.x) >= 0.0) {
                let ub = tc / lc;
                let spc = box_ray_span(e, ub, vec2<f32>(-ub.y, ub.x), bcx, bh);
                lg = 0.0;
                sn = min(sn, spc.y);
                snx = max(snx, spc.y);
                sf = max(sf, spc.z);
                dmin = min(dmin, spc.z - spc.y);
            }
        }
        if (lg <= fm + 4.0 && db - rb <= sf + 8.0 && sf > -rb) {
            let dm = db + rb;
            let ng = clamp(dmin * 0.25, 24.0, 125.0);
            let so = max(sn, dm + ng * smoothstep(0.0, 24.0, max(db - rb, 0.0) - snx));
            let rl = min(eye.y, mix(eye.y, yt, clamp(dm / max(so, 1.0), 0.0, 1.0)));
            if (top + fm + cm + 12.0 >= rl) { return true; }
        }
    }
    return false;
}

// Per-fragment soft camera-to-focus/corridor + station-box sightline capsule fade.
fn eval_sightline_ghost(wp: vec3<f32>) -> f32 {
    let eye = globals.eye.xyz;
    let p = globals.bldg_protect_params;
    let yt = p.x;
    let fm = max(p.y, 1.0);
    let cm = p.z;
    let cr = p.w;
    var fg = 0.0;
    if (cr > 0.0) {
        let f0 = vec3<f32>(globals.bldg_corridor.x, yt, globals.bldg_corridor.y);
        let f1 = vec3<f32>(globals.bldg_corridor.z, yt, globals.bldg_corridor.w);
        let rel = wp - eye;
        let ray = rel / max(length(rel), 1e-3);
        let a = f0 - eye;
        let b = f1 - f0;
        let ap = a - ray * dot(a, ray);
        let bp = b - ray * dot(b, ray);
        let bb = dot(bp, bp);
        let foc = f0 + b * select(0.0, clamp(-dot(ap, bp) / max(bb, 1e-4), 0.0, 1.0), bb > 1e-4);
        let sxz = foc.xz - eye.xz;
        let sl = length(sxz);
        let fwd = select(vec2<f32>(0.0, -1.0), sxz / max(sl, 1e-2), sl > 1e-2);
        let rxz = wp.xz - eye.xz;
        let s = dot(rxz, fwd);
        let dl = length(rxz - fwd * clamp(s, 0.0, max(sl, 0.0)));
        let bl = max(mix(eye.y, yt, clamp(s / max(sl, 1.0), 0.0, 1.0)) - cm - wp.y, 0.0);
        fg = max(fg, (1.0 - smoothstep(cr, cr + fm, length(vec2<f32>(dl, bl)))) * (1.0 - smoothstep(sl - 10.0, sl + 2.0, s)));
    }
    if (globals.bldg_protect_box.z > 0.0 && globals.bldg_protect_box.w > 0.0) {
        let tp = wp.xz - eye.xz;
        let dp = length(tp);
        let u = select(vec2<f32>(0.0, 1.0), tp / max(dp, 1e-3), dp > 1e-3);
        let sp = box_ray_span(eye.xz, u, vec2<f32>(-u.y, u.x), globals.bldg_protect_box.xy, globals.bldg_protect_box.zw);
        let wf = 1.0 - smoothstep(sp.z - 10.0, sp.z + 2.0, dp);
        if (wf > 0.001) {
            let ng = clamp((sp.z - sp.y) * 0.25, 24.0, 125.0);
            let so = max(sp.y, dp + ng * smoothstep(0.0, 24.0, dp - sp.y));
            let bl = max(mix(eye.y, yt, clamp(dp / max(so, 1.0), 0.0, 1.0)) - cm - wp.y, 0.0);
            fg = max(fg, (1.0 - smoothstep(0.0, fm, length(vec2<f32>(sp.x, bl)))) * wf);
        }
    }
    return fg;
}

@vertex
fn vs_building(in: VertexIn) -> Varyings {
    let base_world = (draw.model * vec4<f32>(in.position.xyz, 1.0)).xyz;
    let extrude_dy = max(in.position.w, 0.0) * BUILDING_MAX_HEIGHT_M;
    let is_host = draw.params.y > 0.5 || in.feature.y != BLDG_FLAG_NEIGHBOR;
    let packed = in.feature.x;
    let cx_n = f32(packed & 0xffu) * (2.0 / 255.0) - 1.0;
    let cz_n = f32((packed >> 8u) & 0xffu) * (2.0 / 255.0) - 1.0;
    let bldg_c = (draw.model * vec4<f32>(cx_n, in.position.y, cz_n, 1.0)).xyz;
    let full_bldg_h = (in.color.b * in.color.b) * BUILDING_MAX_HEIGHT_M;
    let r_bldg = in.color.a * BUILDING_MAX_RADIUS_M;
    let world_item = draw.params.z < -1.5;
    let rise = select(select(globals.haze_params.w, clamp(draw.params.w, 0.0, 1.0), is_host), 1.0, world_item);
    let full_h = max(full_bldg_h * rise, 0.0);

    var culled = select(full_h < 0.08 || rise <= 0.002 || draw.params.x <= 0.002, rise <= 0.002 || draw.params.x <= 0.002, is_host);
    if (world_item) {
        // All vertices carry the same packed building centroid. The package
        // is at identity, so test it once in render XZ, never per fragment.
        let rect = draw.normal[3];
        culled = draw.params.z == -2.0 && all(bldg_c.xz >= rect.xy) && all(bldg_c.xz <= rect.zw);
    } else if (!culled && !is_host) {
        let slot_a = draw.params.z < -0.5;
        let slot_b = draw.params.z > 0.5;
        if (slot_a || slot_b) {
            let is_fg = building_in_sightline(bldg_c, full_h, r_bldg);
            culled = (slot_a && is_fg) || (slot_b && !is_fg);
        }
    }

    if (culled) {
        var out: Varyings;
        out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        out.normal = vec3<f32>(0.0, 1.0, 0.0);
        out.color = vec4<f32>(0.0);
        out.feature = in.feature;
        out.opacity = 0.0;
        out.h_rel = 0.0;
        out.world_pos = base_world;
        return out;
    }

    // Permanent static real-world height: zero camera-driven vertical movement.
    let world = vec3<f32>(base_world.x, base_world.y + extrude_dy * rise + select(0.02, 0.0, is_host), base_world.z);
    let normal = (draw.normal * vec4<f32>(in.normal.xyz, 0.0)).xyz;
    var v_in = in;
    v_in.color = vec4<f32>(in.color.r, in.color.g, full_h, in.normal.w * 0.5 + 0.5);
    var out = finish(world, normal, v_in, rise);
    out.opacity = draw.params.x;
    return out;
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
    var out = finish(world, normal, in, 1.0);
    // The instance supplies the rotation; column 3 carries the chosen car tint.
    if (draw.params.z == -32.0) {
        out.color = vec4<f32>(mix(out.color.rgb, draw.normal[3].rgb, 0.72), out.color.a);
    }
    return out;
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

fn shade_outdoor_prop(in: Varyings, n: vec3<f32>) -> vec4<f32> {
    let scheme = globals.pin_destination.w;
    let role = in.feature.x;
    let haze = outdoor_haze(in.world_pos.xz);
    if (role == OUTDOOR_ROLE_LAMP_POOL) {
        let glow = vec3<f32>(0.96, 0.62, 0.16);
        let falloff = in.color.a * (0.35 + 0.65 * in.color.a);
        let alpha = falloff * 0.36 * in.opacity * scheme * (1.0 - haze);
        return vec4<f32>(display(glow), alpha);
    }
    let r = clamp(draw.params.y - 2.0, 0.0, 1.0);
    let albedo = in.color.rgb;
    var color = vec3<f32>(0.0);
    if (role == OUTDOOR_ROLE_LAMP_GLOW) {
        let day_col = shade(n, albedo);
        let night_col = vec3<f32>(1.0, 0.72, 0.22);
        color = mix(day_col, night_col, scheme);
    } else if (role == OUTDOOR_ROLE_SIGNAL_LENS) {
        let day_col = shade(n, albedo);
        let night_col = albedo * 0.65;
        color = mix(day_col, night_col, scheme);
    } else if (role == OUTDOOR_ROLE_FOLIAGE) {
        let up_lift = 0.88 + 0.16 * clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let sun_facet = max(dot(n, globals.sun_dir.xyz), 0.0) * 0.18;
        let day_col = clamp(shade(n, albedo) * up_lift + albedo * sun_facet, vec3<f32>(0.0), vec3<f32>(1.0));
        // Deep evening twilight pine/slate-emerald in Dark mode.
        let dark_albedo = vec3<f32>(albedo.r * 0.055, albedo.g * 0.115, albedo.b * 0.185);
        let dark_col = clamp(shade(n, dark_albedo) * (0.85 + 0.20 * clamp(n.y, 0.0, 1.0)), vec3<f32>(0.0), vec3<f32>(1.0));
        color = veil(mix(day_col, dark_col, scheme), r * 0.28, 0.35);
    } else {
        let dark_matte = street_dark(albedo) * 0.92;
        let dark_metal = mix(street_dark(albedo) * 1.25, dark_remap(albedo, false), 0.25);
        let dark_albedo = select(dark_matte, dark_metal, in.feature.y == CLASS_METAL);
        color = shade(n, mix(albedo, dark_albedo, scheme));
        if (in.feature.y == CLASS_METAL) {
            let v_raw = globals.eye.xyz - in.world_pos;
            let v_len = length(v_raw);
            if (v_len > 1e-5) {
                let h_raw = globals.sun_dir.xyz + v_raw / v_len;
                let h_len = length(h_raw);
                if (h_len > 1e-5) {
                    let spec = pow(max(dot(n, h_raw / h_len), 0.0), 28.0) * mix(0.20, 0.14, scheme);
                    color = clamp(color + vec3<f32>(spec), vec3<f32>(0.0), vec3<f32>(1.0));
                }
            }
        }
        color = veil(color, r * 0.35, 0.25);
    }
    color = mix(color, globals.backdrop.rgb, haze);
    return vec4<f32>(display(color), in.opacity);
}

fn portal_alpha(base_alpha: f32, world_xz: vec2<f32>, portal_bits: u32) -> f32 {
    if (portal_bits == 0u || globals.landing_portal.w <= 0.0) {
        return base_alpha;
    }
    let dist_xz = length(world_xz - globals.landing_portal.xy);
    if (portal_bits == 1u) {
        return base_alpha * (1.0 - smoothstep(globals.landing_portal.z, globals.landing_portal.w, dist_xz));
    }
    let win = 1.0 - smoothstep(12.0, 18.0, dist_xz);
    return mix(base_alpha, base_alpha * (1.0 - globals.landing_params.y), win);
}

fn shade_fragment(in: Varyings) -> vec4<f32> {
    let len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / max(len, 1e-5), len > 1e-5);
    if (draw.params.z < -12.0) {
        return shade_outdoor_prop(in, n);
    }
    let material = in.feature.y;
    let selected = abs(f32(in.feature.x) - draw.params.z) < 0.5;
    var albedo = in.color.rgb;
    let scheme = globals.pin_destination.w;
    let portal_bits = u32(floor(max(draw.params.y, 0.0) / 4.0));
    let base_y = draw.params.y - f32(portal_bits) * 4.0;
    let rail = base_y > 1.5;
    // Context of no storey (no slab under it) is the background streetscape.
    let street = rail && draw.params.w < -1.0e5;
    if (scheme > 0.0) {
        let dark = select(dark_remap(albedo, material == CLASS_PAPER), street_dark(albedo), street);
        albedo = mix(albedo, dark, scheme);
    }
    if (selected) {
        albedo = mix(albedo, globals.highlight.rgb, globals.highlight.w);
    }
    let r = clamp(base_y - select(0.0, 2.0, rail), 0.0, 1.0);
    let keep = accent_keep(albedo, r, rail);
    albedo = recede_albedo(albedo, r, rail, keep);
    if (material == CLASS_EDGE) {
        // Wall-top hairlines stay crisp whatever the light does, and recede with their storey.
        var edge_col = veil(albedo, r, keep);
        if (rail) {
            edge_col = mix(edge_col, globals.backdrop.rgb, outdoor_haze(in.world_pos.xz));
        }
        return vec4<f32>(display(edge_col), portal_alpha(in.opacity, in.world_pos.xz, portal_bits));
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
    if (material != CLASS_GLASS) {
        // Baked linear vertex AO packed in COLOR_0.a, applied post-dark_remap so creases
        // darken identically in Light and Dark mode (existing alpha=1.0 bundles stay untouched).
        color *= mix(0.42, 1.0, clamp(in.color.a, 0.0, 1.0));
    }
    color = veil(color, r, keep);
    var alpha = in.opacity;
    if (material == CLASS_GLASS) {
        alpha = in.opacity * in.color.a;
    } else if (in.opacity < 0.70) {
        // Fresnel grazing-angle silhouette boost on translucent ghost storeys,
        // C¹-blended out across [0.35, 0.70] so fade-ins and tilt cross-fades never pop.
        let v_raw = globals.eye.xyz - in.world_pos;
        let v_len = length(v_raw);
        let v = select(vec3<f32>(0.0, 1.0, 0.0), v_raw / max(v_len, 1e-5), v_len > 1e-5);
        let ndotv = abs(dot(n, v));
        let fresnel_base = max(1.0 - ndotv, 0.0);
        let fresnel = fresnel_base * fresnel_base;
        let fresnel_alpha = clamp(in.opacity * (0.70 + 1.40 * fresnel), 0.0, 0.48);
        let ghost_weight = 1.0 - smoothstep(0.35, 0.70, in.opacity);
        alpha = mix(in.opacity, fresnel_alpha, ghost_weight);
    }
    if (selected) {
        color = mix(color, globals.highlight.rgb, 0.10);
    }
    if (rail) {
        color = mix(color, globals.backdrop.rgb, outdoor_haze(in.world_pos.xz));
    }
    return vec4<f32>(display(color), portal_alpha(alpha, in.world_pos.xz, portal_bits));
}

// Main opaque/ghost/glass fragment shader: 100% free of `discard` so mobile
// TBDR Early-Z hidden surface removal stays active across every floor slab.
@fragment
fn fs_lit(in: Varyings) -> @location(0) vec4<f32> {
    if (draw.params.z == -24.0) {
        return vec4<f32>(display(globals.backdrop.rgb), in.opacity);
    }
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

// Depth prepass of the localized destination-floor landing ghost: discards outside
// the outer portal radius (`globals.landing_portal.w`) so outer fragments write zero
// depth and never occlude glass, buildings, or props outside the portal.
@fragment
fn fs_depth_portal(in: Varyings) -> @location(0) vec4<f32> {
    if (globals.landing_portal.w > 0.0 && length(in.world_pos.xz - globals.landing_portal.xy) > globals.landing_portal.w) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

const BLDG_LIGHT_ROOF: vec3<f32>   = vec3<f32>(0.9047, 0.8879, 0.8469);
const BLDG_LIGHT_KEY: vec3<f32>    = vec3<f32>(0.7682, 0.7379, 0.6795);
const BLDG_LIGHT_MID: vec3<f32>    = vec3<f32>(0.6654, 0.6376, 0.5841);
const BLDG_LIGHT_SHAD: vec3<f32>   = vec3<f32>(0.5583, 0.5395, 0.5029);
const BLDG_LIGHT_AO: vec3<f32>     = vec3<f32>(0.4508, 0.4342, 0.3916);
const BLDG_LIGHT_RIM: vec3<f32>    = vec3<f32>(0.9734, 0.9647, 0.9387);
const BLDG_LIGHT_SOFFIT: vec3<f32> = vec3<f32>(0.6445, 0.6172, 0.5583);

const BLDG_DARK_ROOF: vec3<f32>    = vec3<f32>(0.0561, 0.0823, 0.1470);
const BLDG_DARK_KEY: vec3<f32>     = vec3<f32>(0.0319, 0.0482, 0.0931);
const BLDG_DARK_MID: vec3<f32>     = vec3<f32>(0.0194, 0.0296, 0.0578);
const BLDG_DARK_SHAD: vec3<f32>    = vec3<f32>(0.0123, 0.0185, 0.0369);
const BLDG_DARK_AO: vec3<f32>      = vec3<f32>(0.0080, 0.0110, 0.0194);
const BLDG_DARK_RIM: vec3<f32>     = vec3<f32>(0.1559, 0.2232, 0.3813);
const BLDG_DARK_SOFFIT: vec3<f32>  = vec3<f32>(0.0203, 0.0307, 0.0545);

// Sculpted static LOD1 buildings (Slot A solid + Slot B foreground sightline ghost)
// and frosted host crowns (Slot B); 100% discard-free.
@fragment
fn fs_building(in: Varyings) -> @location(0) vec4<f32> {
    let dy_px = clamp(fwidth(in.world_pos.y), 0.08, 3.0);
    let du = fwidth(in.color.g);

    let len = length(in.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), in.normal / max(len, 1e-5), len > 1e-5);
    let scheme = globals.pin_destination.w;
    let is_host = draw.params.y > 0.5 || in.feature.y != BLDG_FLAG_NEIGHBOR;
    let is_roof = smoothstep(0.65, 0.95, n.y);
    let is_soffit = max(select(0.0, 1.0, in.feature.y == BLDG_FLAG_HOST_SOFFIT), smoothstep(0.55, 0.85, -n.y));
    let wall_mask = clamp(1.0 - is_roof - is_soffit, 0.0, 1.0);

    let full_h_m = max(in.color.b, 0.01);
    let y_base = clamp(in.color.r, 0.0, 1.0) * full_h_m;
    let d_top = max(full_h_m - y_base, 0.0);
    let jitter = in.color.a * 2.0 - 1.0;

    let sun_len = length(globals.sun_dir.xyz);
    let kd = select(vec3<f32>(-0.35, 0.82, 0.45), globals.sun_dir.xyz / max(sun_len, 1e-5), sun_len > 1e-5);
    let hk = normalize(vec2<f32>(kd.x, kd.z) + vec2<f32>(1e-4, 0.0));
    let ho = vec2<f32>(-hk.y, hk.x);
    let facet = clamp((dot(n.xz, hk) * 0.5 + 0.5) * 0.84 + dot(n.xz, ho) * 0.09 + 0.08, 0.0, 1.0);

    let roof = mix(BLDG_LIGHT_ROOF, BLDG_DARK_ROOF, scheme);
    let w_key = mix(BLDG_LIGHT_KEY, BLDG_DARK_KEY, scheme);
    let w_mid = mix(BLDG_LIGHT_MID, BLDG_DARK_MID, scheme);
    let w_shd = mix(BLDG_LIGHT_SHAD, BLDG_DARK_SHAD, scheme);
    let w_ao = mix(BLDG_LIGHT_AO, BLDG_DARK_AO, scheme);
    let rim = mix(BLDG_LIGHT_RIM, BLDG_DARK_RIM, scheme);
    let sof = mix(BLDG_LIGHT_SOFFIT, BLDG_DARK_SOFFIT, scheme);

    let w_base = select(mix(w_shd, w_mid, facet * 2.0), mix(w_mid, w_key, (facet - 0.5) * 2.0), facet >= 0.5);
    let ao_t = select(smoothstep(0.0, clamp(full_h_m * 0.45, 2.0, 12.0), y_base), 1.0, is_host);
    let sky = smoothstep(20.0, 150.0, y_base) * mix(0.06, 0.10, scheme);

    let pw_hi = max(0.05, min(2.2, full_h_m * 0.18));
    let pw = min(max(0.75, dy_px * 1.35), pw_hi);
    let w_rim = (1.0 - smoothstep(0.0, pw, d_top)) * wall_mask;
    let crease = smoothstep(pw * 0.8, pw * 1.4, d_top) * (1.0 - smoothstep(pw * 1.4, pw * 2.6, d_top)) * wall_mask * 0.035;
    let c_px = min(in.color.g, 1.0 - in.color.g) / max(du, 1.0e-4);
    let c_bev = (1.0 - smoothstep(0.35, 1.45, c_px)) * wall_mask * (1.0 - smoothstep(0.12, 0.30, du));

    let wall = mix(w_ao, w_base, ao_t) * (1.0 - crease);
    let surf = mix(mix(mix(wall, roof, sky), roof, is_roof), sof, is_soffit);
    let edge = clamp(w_rim * mix(0.72, 0.65, scheme) + c_bev * mix(0.24, 0.22, scheme) + is_roof * mix(0.10, 0.08, scheme), 0.0, 1.0);
    var color = mix(surf, rim, edge) * (1.0 + jitter * select(mix(0.028, 0.030, scheme), 0.0, is_host));

    if (draw.params.z < -1.5) {
        if (draw.params.z == -3.0) {
            color = mix(vec3<f32>(0.03, 0.27, 0.37), vec3<f32>(0.14, 0.54, 0.65), is_roof);
        }
        return vec4<f32>(display(color), in.opacity);
    }
    let rise_fade = smoothstep(0.0, 0.18, clamp(in.h_rel, 0.0, 1.0));
    let haze = outdoor_haze(in.world_pos.xz);
    let v_rim = mix(vec3<f32>(0.98, 0.98, 0.99), vec3<f32>(0.26, 0.36, 0.58), scheme);
    if (is_host) {
        let cut_rim = (1.0 - smoothstep(0.0, clamp(max(0.55, dy_px * 1.3), 0.55, 1.8), y_base)) * wall_mask;
        color = mix(color, v_rim, max(cut_rim * 0.85, w_rim * 0.60));
        let to_p = 0.5 * (globals.bldg_corridor.xy + globals.bldg_corridor.zw) - globals.eye.xz;
        let sl = max(length(to_p), 1.0);
        let fwd = to_p / sl;
        let rel = in.world_pos.xz - globals.eye.xz;
        let along = dot(rel, fwd);
        let perp = length(rel - fwd * clamp(along, 0.0, sl));
        let keep = mix(1.0, mix(0.22, 1.0, smoothstep(8.0, 26.0, perp)), 1.0 - smoothstep(sl - 8.0, sl + 6.0, along));
        color = mix(color, globals.backdrop.rgb, haze * 0.80);
        return vec4<f32>(display(color), mix(0.15, 0.19, scheme) * in.opacity * rise_fade * keep * (1.0 - haze));
    }
    var fg_t = 0.0;
    if (draw.params.z > 0.5) {
        fg_t = eval_sightline_ghost(in.world_pos);
    }
    let frosted_rim = max(w_rim * 0.48, c_bev * 0.28) * fg_t;
    color = mix(color, v_rim, frosted_rim);
    color = mix(color, globals.backdrop.rgb, haze * 0.80);
    let base_alpha = mix(mix(0.90, 0.92, scheme), mix(0.20, 0.24, scheme), fg_t);
    let rim_alpha = max(w_rim * 0.08, c_bev * 0.04) * fg_t;
    let alpha = min(base_alpha + rim_alpha, 1.0) * in.opacity * rise_fade * smoothstep(0.08, 3.0, full_h_m) * (1.0 - haze);
    return vec4<f32>(display(color), alpha);
}
