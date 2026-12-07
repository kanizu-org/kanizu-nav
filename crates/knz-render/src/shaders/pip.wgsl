// Live 3D cutaway PiP composite quad (WebGL2-safe SDF rounded rect + shadow).
struct PipQuad {
    rect_pt: vec4<f32>,
    viewport_radius: vec4<f32>,
    style: vec4<f32>,
    border_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> quad: PipQuad;
@group(0) @binding(1) var pip_tex: texture_2d<f32>;
@group(0) @binding(2) var pip_sampler: sampler;

struct PipVaryings {
    @builtin(position) clip: vec4<f32>,
    @location(0) local_pt: vec2<f32>,
    @location(1) uv: vec2<f32>,
};

fn display(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3<f32>(0.0));
    let encoded = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
    return mix(color, encoded, quad.style.z);
}

fn sd_round_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(half_size.x, half_size.y));
    let q = abs(p) - (half_size - vec2<f32>(r));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@vertex
fn vs_pip_quad(@builtin(vertex_index) index: u32) -> PipVaryings {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let pad = max(quad.style.x, 0.0);
    let size = max(quad.rect_pt.zw, vec2<f32>(1.0));
    let outer_min = quad.rect_pt.xy - vec2<f32>(pad, pad);
    let outer_size = size + vec2<f32>(pad * 2.0, pad * 2.0 + max(quad.style.w, 0.0));
    let p_pt = outer_min + corners[index] * outer_size;
    let vp = max(quad.viewport_radius.xy, vec2<f32>(1.0));
    let ndc = vec2<f32>(p_pt.x / vp.x * 2.0 - 1.0, 1.0 - p_pt.y / vp.y * 2.0);
    let center_pt = quad.rect_pt.xy + size * 0.5;
    var out: PipVaryings;
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.local_pt = p_pt - center_pt;
    out.uv = (p_pt - quad.rect_pt.xy) / size;
    return out;
}

@fragment
fn fs_pip_quad(in: PipVaryings) -> @location(0) vec4<f32> {
    let half_size = max(quad.rect_pt.zw * 0.5, vec2<f32>(0.5));
    let radius = max(quad.viewport_radius.z, 0.0);
    let dist = sd_round_box(in.local_pt, half_size, radius);
    let aa = clamp(fwidth(dist), 0.35, 1.5);
    let inside = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, dist);

    // Sample `pip_tex` unconditionally (uniform control flow for WebGL2 / derivative safety).
    let tex = textureSample(pip_tex, pip_sampler, clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0)));

    let border_w = max(quad.style.y, 0.5);
    let border_mask = smoothstep(-border_w - aa * 0.5, -border_w + aa * 0.5, dist);
    let border_rgb = display(quad.border_color.rgb);
    let content_rgb = mix(tex.rgb, border_rgb, border_mask * quad.border_color.w);

    let shadow_pad = max(quad.style.x, 1.0);
    let sd_shadow = sd_round_box(in.local_pt - vec2<f32>(0.0, quad.style.w), half_size, radius);
    let shadow_strength = mix(0.20, 0.40, quad.viewport_radius.w);
    let shadow_alpha = (1.0 - smoothstep(-1.0, shadow_pad, sd_shadow)) * shadow_strength;

    let out_alpha = inside + shadow_alpha * (1.0 - inside);
    let rgb_scale = inside / max(out_alpha, 0.0001);
    return vec4<f32>(content_rgb * rgb_scale, out_alpha);
}
