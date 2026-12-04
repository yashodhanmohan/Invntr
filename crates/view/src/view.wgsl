// Provenance: SolidCraft crates/viewport-gpu/shaders/viewport.wgsl @ 476a0e6f (Apache-2.0), ported
// Lighting ported from SolidCraft `crates/viewport-gpu/shaders/viewport.wgsl` @ 476a0e6f
// (tangency-labs/solidcraft, Apache-2.0): the sky-fill studio light (`sky_lit`), the split-sum
// metal/dielectric mix and Khronos PBR Neutral tone mapping (`finished`, `pbr_neutral`), the
// shader-side silhouettes (`solid`) and the hemisphere ambient occlusion (`occlusion_term`).
// Upgraded for photorealistic studio product photography: high-contrast softbox + negative-fill
// HDRI, direct GGX key/fill/rim lighting with screen-space self-shadows, anisotropic brushed
// metals, dual-lobe clearcoat polymers, microfiber foam sheen, seamless cyclorama sweep floor
// with grounded contact + directional cast shadows, and HDR glint bloom + photographic vignette.

struct U {
    vp: mat4x4<f32>,
    back: vec4<f32>,      // towards the eye (world)
    eye: vec4<f32>,       // the eye's position (world)
    sky: vec4<f32>,       // the world's up; w = 1: the hologram style
    screen: vec4<f32>,    // width, height (px); z = 1: result colours (a legend); w: AO radius (world, 0 off)
    bg_top: vec4<f32>,    // linear
    bg_bot: vec4<f32>,
    inv_vp: mat4x4<f32>,  // a pixel's point in the world from its depth
    hl: array<vec4<u32>, 2>, // highlighted meshes: bit k set for the mesh numbered k + 1
    bounds_lo: vec4<f32>, // world AABB min; w = 1: studio PBR photography mode
    bounds_hi: vec4<f32>, // world AABB max; w = scene radius
    fx: vec4<f32>,        // hologram motion: x seconds, y seconds since the scene was shown, z = 1 animating
    peak: vec4<f32>,      // the result's peak (world); w = 1 when there is one
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var ao_depth: texture_depth_2d;
// The occlusion pass's result (visibility, 1 = open), before the blur.
@group(0) @binding(2) var ao_map: texture_2d<f32>;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) c: vec3<f32>,                       // sRGB base colour
    @location(1) n: vec3<f32>,
    @location(2) wp: vec3<f32>,
    @location(3) @interpolate(flat) f: vec4<f32>,    // metallic, roughness, finished (1), mesh number / 255 (0: a line)
    @location(4) @interpolate(flat) hi: u32,          // 1: a highlighted mesh
    @location(5) bc: vec3<f32>,                       // barycentric (the hologram's wireframe)
};

const PI: f32 = 3.14159265;

@vertex
fn vs(@builtin(vertex_index) vi: u32, @location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec4<f32>, @location(3) f: vec4<f32>) -> VOut {
    var o: VOut;
    // Faces are uploaded as a triangle list without sharing: the corner is the index mod 3.
    let corner = vi % 3u;
    o.bc = vec3<f32>(select(0.0, 1.0, corner == 0u), select(0.0, 1.0, corner == 1u), select(0.0, 1.0, corner == 2u));
    o.pos = u.vp * vec4<f32>(p, 1.0);
    let mesh = u32(round(f.w * 255.0));
    o.hi = 0u;
    if (mesh > 0u) {
        let k = mesh - 1u;
        o.hi = (u.hl[k / 128u][(k / 32u) % 4u] >> (k % 32u)) & 1u;
    }
    if (mesh == 0u) {
        // Lines sit just in front of the faces they outline.
        o.pos.z = o.pos.z - 0.0004 * o.pos.w;
    }
    o.c = c.rgb;
    o.n = n;
    o.wp = p;
    o.f = f;
    return o;
}

// The depth prepass the occlusion reads.
@vertex
fn vs_depth(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.vp * vec4<f32>(p, 1.0);
}

fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    return select(c / 12.92, pow((c + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4)), c > vec3<f32>(0.04045));
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let l = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(l * 12.92, 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055), l > vec3<f32>(0.0031308));
}

fn ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// Camera-level studio orthonormal basis: columns are (side = right, up = world Y, front = horizontal to eye).
fn studio_basis() -> mat3x3<f32> {
    let back = normalize(u.back.xyz);
    let up = normalize(u.sky.xyz);
    var front = back - up * dot(back, up);
    if (dot(front, front) < 1e-6) { front = vec3<f32>(0.0, 0.0, 1.0); }
    front = normalize(front);
    let side = cross(up, front);
    return mat3x3<f32>(side, up, front);
}

// Shared key light direction in world space (upper-right-front warm studio softbox).
fn studio_key_dir(sb: mat3x3<f32>) -> vec3<f32> {
    return normalize(sb[0] * 0.56 + sb[1] * 0.72 + sb[2] * 0.40);
}

// SolidCraft `sky_lit`: the key and the eye fill over a sky fill that grows as the face turns up,
// and the 4% a dielectric reflects of that sky (more toward grazing). sRGB out.
fn sky_lit(base: vec3<f32>, n: vec3<f32>, diff: f32, fill: f32, visibility: f32) -> vec3<f32> {
    let up = dot(n, normalize(u.sky.xyz)) * 0.5 + 0.5;
    let sky = mix(0.18, 0.42, up);
    let fresnel = 0.04 + 0.2 * pow(1.0 - fill, 5.0);
    let albedo = srgb_decode(base);
    let light = albedo * (0.41 * diff + (0.66 * sky + 0.2 * fill) * visibility) + vec3<f32>(fresnel * sky * visibility);
    return srgb_encode(light);
}

// High-contrast product-photography studio HDRI (linear radiance) in the level studio frame:
// x = right, y = up, z = toward camera.
// Combines bright HDR softboxes (energy 4-7+) with dark negative-fill flags (0.03-0.06) so
// brushed steel, machined brass, and mirror chrome exhibit crisp dark-to-bright metallic contrast.
fn studio(d: vec3<f32>) -> vec3<f32> {
    // Base studio cyclorama dome: dark neutral ceiling, clean soft-lit horizon wall.
    let horizon = exp(-abs(d.y) * 9.0);
    var c = mix(vec3<f32>(0.11, 0.115, 0.125), vec3<f32>(0.34, 0.345, 0.355), horizon);
    // Subtle dark studio ceiling directly above away from the key softbox.
    c = mix(c, vec3<f32>(0.055, 0.06, 0.07), smoothstep(0.45, 0.92, d.y));

    // Negative-fill black flags on the mid-sides: essential for realistic metallic contrast.
    let flag_l = smoothstep(-0.38, -0.65, d.x) * smoothstep(-0.06, 0.08, d.y) * smoothstep(0.46, 0.24, d.y) * smoothstep(0.45, 0.08, d.z);
    let flag_r = smoothstep(0.36, 0.64, d.x) * smoothstep(-0.06, 0.08, d.y) * smoothstep(0.44, 0.22, d.y) * smoothstep(-0.12, 0.30, d.z);
    c = mix(c, vec3<f32>(0.055, 0.058, 0.065), clamp(flag_l + flag_r, 0.0, 0.88));

    // 1. Primary Overhead-Right Key Softbox (warm-neutral 5400K, high HDR energy).
    let key_box = smoothstep(-0.26, -0.02, d.x) * smoothstep(0.86, 0.60, d.x)
                * smoothstep(0.28, 0.46, d.y) * smoothstep(0.96, 0.78, d.y)
                * smoothstep(-0.22, 0.04, d.z) * smoothstep(0.90, 0.62, d.z);
    c = c + vec3<f32>(6.6, 6.35, 5.95) * key_box;

    // 2. Left Vertical Fill Strip Softbox (cool 6800K, carves curved cylinders).
    let left_strip = smoothstep(-0.34, -0.56, d.x) * smoothstep(-0.98, -0.82, d.x)
                   * smoothstep(0.04, 0.16, d.y) * smoothstep(0.78, 0.58, d.y)
                   * smoothstep(-0.15, 0.12, d.z) * smoothstep(0.84, 0.56, d.z);
    c = c + vec3<f32>(3.6, 3.95, 4.45) * left_strip;

    // 3. Right-Rear Rim / Kicker Strip (crisp vertical highlight band on steel/brass/chrome).
    let rim_strip = smoothstep(0.40, 0.60, d.x) * smoothstep(0.95, 0.78, d.x)
                  * smoothstep(0.06, 0.20, d.y) * smoothstep(0.74, 0.52, d.y)
                  * smoothstep(0.12, -0.14, d.z) * smoothstep(-0.80, -0.52, d.z);
    c = c + vec3<f32>(5.0, 4.9, 4.75) * rim_strip;

    // 4. Overhead-Rear Hair/Edge Strip (separates top edges of dark anodized parts).
    let back_strip = smoothstep(-0.58, -0.25, d.x) * smoothstep(0.58, 0.25, d.x)
                   * smoothstep(0.26, 0.42, d.y) * smoothstep(0.76, 0.58, d.y)
                   * smoothstep(-0.20, -0.44, d.z);
    c = c + vec3<f32>(3.4, 3.55, 3.85) * back_strip;

    // 5. Seamless Studio Cyclorama Table Bounce below horizon.
    if (d.y < 0.0) {
        let floor_grad = mix(vec3<f32>(0.48, 0.475, 0.465), vec3<f32>(0.18, 0.182, 0.188), clamp(-d.y * 1.4, 0.0, 1.0));
        let under_shadow = 1.0 - 0.42 * smoothstep(-0.35, -0.85, d.y);
        c = mix(c, floor_grad * under_shadow, smoothstep(0.0, -0.08, d.y));
    }
    return c;
}

// Prefiltered-style cone blur of the studio HDRI (16 taps in 2 rings + center).
fn studio_blurred(r: vec3<f32>, spread: f32) -> vec3<f32> {
    if (spread < 0.025) {
        return studio(r);
    }
    let axis = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(r.y) > 0.9);
    let t = normalize(cross(axis, r));
    let b = cross(r, t);
    var acc = studio(r) * 2.5;
    var w = 2.5;
    let max_t = tan(min(spread, 1.28));
    for (var k = 0u; k < 16u; k = k + 1u) {
        let fk = f32(k);
        let ring = select(0.45, 1.0, k >= 6u);
        let a = select(fk * 1.0471976, (fk - 6.0) * 0.6283185 + 0.314159, k >= 6u);
        let d = normalize(r + (t * cos(a) + b * sin(a)) * (max_t * ring));
        let wt = select(1.1, 0.85, k >= 6u);
        acc = acc + studio(d) * wt;
        w = w + wt;
    }
    return acc / w;
}

// Khronos PBR Neutral tone mapping with natural highlight desaturation.
fn pbr_neutral(light: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.16;
    let x = min(light.r, min(light.g, light.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var c = max(light - offset, vec3<f32>(0.0));
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start_compression) { return c; }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    c = c * (new_peak / peak);
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(c, vec3<f32>(new_peak), g);
}

// Karis's analytic fit of the GGX environment BRDF.
fn env_brdf(f0: vec3<f32>, roughness: f32, nv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

// Deterministic 3D hash & smooth value noise for triplanar procedural micro-surface finishes.
fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q = q + vec3<f32>(dot(q, q.yzx + vec3<f32>(33.33)));
    return fract((q.x + q.y) * q.z);
}

fn vnoise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let n000 = hash31(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = hash31(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash31(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash31(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash31(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash31(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash31(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash31(i + vec3<f32>(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, u.x);
    let nx10 = mix(n010, n110, u.x);
    let nx01 = mix(n001, n101, u.x);
    let nx11 = mix(n011, n111, u.x);
    let nxy0 = mix(nx00, nx10, u.y);
    let nxy1 = mix(nx01, nx11, u.y);
    return mix(nxy0, nxy1, u.z);
}

struct MicroSurface {
    n: vec3<f32>,
    roughness: f32,
    albedo_mul: f32,
    aniso: f32,
};

// Procedural scale-invariant PBR micro-surface based on each part's metallic/roughness finish:
//  - metallic >= 0.70: anisotropic brushed/turned metal micro-grooves (fades to mirror chrome < 0.16)
//  - 0.25 <= metallic < 0.70: bead-blasted anodized aluminum / cast iron micro-grain
//  - metallic < 0.25 && roughness <= 0.65: satin 3D-printed PETG / molded polymer (layer ripples + orange-peel)
//  - metallic < 0.25 && roughness > 0.65: soft open-cell EVA foam / TPU rubber micro-pores
fn micro_surface(wp: vec3<f32>, n: vec3<f32>, metallic: f32, roughness: f32) -> MicroSurface {
    let scale = max(u.screen.w, 1e-3);
    let p = wp / scale;
    let fw = length(fwidth(p));
    let eps = 0.032;
    var h0 = 0.0;
    var hx = 0.0;
    var hy = 0.0;
    var hz = 0.0;
    var bump = 0.0;
    var r_mod = roughness;
    var a_mul = 1.0;
    var aniso = 0.0;

    if (metallic >= 0.70) {
        // Brushed / lathe-turned metal (fades smoothly to mirror chrome for roughness < 0.16)
        let brush_strength = smoothstep(0.10, 0.22, roughness);
        let aa = clamp(1.0 - fw * 11.0, 0.15, 1.0) * brush_strength;
        let bp = vec3<f32>(p.x * 4.0, p.y * 44.0, p.z * 44.0);
        h0 = vnoise3(bp) * 0.62 + vnoise3(bp * 2.4) * 0.38;
        hx = vnoise3(bp + vec3<f32>(eps, 0.0, 0.0)) * 0.62 + vnoise3((bp + vec3<f32>(eps, 0.0, 0.0)) * 2.4) * 0.38;
        hy = vnoise3(bp + vec3<f32>(0.0, eps, 0.0)) * 0.62 + vnoise3((bp + vec3<f32>(0.0, eps, 0.0)) * 2.4) * 0.38;
        hz = vnoise3(bp + vec3<f32>(0.0, 0.0, eps)) * 0.62 + vnoise3((bp + vec3<f32>(0.0, 0.0, eps)) * 2.4) * 0.38;
        bump = 0.16 * (1.0 - 0.45 * roughness) * aa;
        r_mod = clamp(roughness + (h0 - 0.5) * 0.15 * brush_strength, 0.04, 0.92);
        a_mul = 1.0 + (h0 - 0.5) * 0.07 * aa;
        aniso = 0.55 * brush_strength;
    } else if (metallic >= 0.25) {
        // Bead-blasted anodized aluminum / cast iron micro-grain + subtle metallic sparkle
        let aa = clamp(1.0 - fw * 9.0, 0.20, 1.0);
        let gp = p * 38.0;
        let g1 = vnoise3(gp);
        let g2 = vnoise3(gp * 2.3);
        h0 = g1 * 0.55 + g2 * 0.45;
        hx = vnoise3(gp + vec3<f32>(eps, 0.0, 0.0)) * 0.55 + vnoise3((gp + vec3<f32>(eps, 0.0, 0.0)) * 2.3) * 0.45;
        hy = vnoise3(gp + vec3<f32>(0.0, eps, 0.0)) * 0.55 + vnoise3((gp + vec3<f32>(0.0, eps, 0.0)) * 2.3) * 0.45;
        hz = vnoise3(gp + vec3<f32>(0.0, 0.0, eps)) * 0.55 + vnoise3((gp + vec3<f32>(0.0, 0.0, eps)) * 2.3) * 0.45;
        bump = 0.20 * aa;
        // Subtle bead-blast micro-glint variation in roughness
        let sparkle = smoothstep(0.74, 0.94, g2) * 0.09 * aa;
        r_mod = clamp(roughness + (h0 - 0.5) * 0.12 - sparkle, 0.14, 0.92);
        a_mul = 1.0 + (h0 - 0.5) * 0.10 * aa;
    } else if (roughness <= 0.65) {
        // Satin 3D-printed PETG / molded polymer: subtle FDM layer ripples on vertical/side walls + micro-orange-peel
        let layer_freq = 62.0;
        let side_wall = smoothstep(0.25, 0.72, 1.0 - abs(n.y));
        let aa_lay = clamp(1.0 - fw * 18.0, 0.0, 1.0) * side_wall;
        let aa_grain = clamp(1.0 - fw * 7.5, 0.20, 1.0);
        let lay0 = sin(p.y * layer_freq) * aa_lay;
        let lay_y = sin((p.y + eps * 0.25) * layer_freq) * aa_lay;
        let gp = p * 30.0;
        let g0 = vnoise3(gp) * 0.65 + vnoise3(gp * 2.2) * 0.35;
        h0 = 0.28 * (0.5 + 0.5 * lay0) + 0.72 * g0;
        hx = 0.28 * (0.5 + 0.5 * lay0) + 0.72 * (vnoise3(gp + vec3<f32>(eps, 0.0, 0.0)) * 0.65 + vnoise3((gp + vec3<f32>(eps, 0.0, 0.0)) * 2.2) * 0.35);
        hy = 0.28 * (0.5 + 0.5 * lay_y) + 0.72 * (vnoise3(gp + vec3<f32>(0.0, eps, 0.0)) * 0.65 + vnoise3((gp + vec3<f32>(0.0, eps, 0.0)) * 2.2) * 0.35);
        hz = 0.28 * (0.5 + 0.5 * lay0) + 0.72 * (vnoise3(gp + vec3<f32>(0.0, 0.0, eps)) * 0.65 + vnoise3((gp + vec3<f32>(0.0, 0.0, eps)) * 2.2) * 0.35);
        bump = 0.08 * aa_grain;
        r_mod = clamp(roughness + (h0 - 0.5) * 0.10, 0.16, 0.92);
        a_mul = 1.0 + (h0 - 0.5) * 0.05 * aa_grain;
    } else {
        // Soft open-cell EVA foam / TPU rubber micro-pores
        let aa = clamp(1.0 - fw * 11.0, 0.20, 1.0);
        let fp = p * 46.0;
        h0 = vnoise3(fp) * 0.45 + vnoise3(fp * 2.3) * 0.55;
        hx = vnoise3(fp + vec3<f32>(eps, 0.0, 0.0)) * 0.45 + vnoise3((fp + vec3<f32>(eps, 0.0, 0.0)) * 2.3) * 0.55;
        hy = vnoise3(fp + vec3<f32>(0.0, eps, 0.0)) * 0.45 + vnoise3((fp + vec3<f32>(0.0, eps, 0.0)) * 2.3) * 0.55;
        hz = vnoise3(fp + vec3<f32>(0.0, 0.0, eps)) * 0.45 + vnoise3((fp + vec3<f32>(0.0, 0.0, eps)) * 2.3) * 0.55;
        bump = 0.24 * aa;
        r_mod = clamp(roughness + (h0 - 0.5) * 0.08, 0.62, 1.0);
        a_mul = 1.0 + (h0 - 0.5) * 0.16 * aa;
    }

    let grad = vec3<f32>(hx - h0, hy - h0, hz - h0) / eps;
    let tgrad = grad - n * dot(grad, n);
    let n_pert = normalize(n - tgrad * (bump * 0.13));
    return MicroSurface(n_pert, r_mod, a_mul, aniso);
}

// Analytical direct GGX lighting (supports anisotropic brushed metals, dual-lobe clearcoat, and soft wrap).
fn direct_brdf(
    n: vec3<f32>,
    t: vec3<f32>,
    b: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    albedo: vec3<f32>,
    f0: vec3<f32>,
    metallic: f32,
    roughness: f32,
    aniso: f32,
    clearcoat: f32,
    wrap: f32,
    spec_scale: f32,
) -> vec3<f32> {
    let nv = max(dot(n, v), 1e-4);
    let nl_raw = dot(n, l);
    let nl = max(nl_raw, 0.0);
    let nl_wrap = clamp((nl_raw + wrap) / (1.0 + wrap), 0.0, 1.0);
    if (nl_wrap <= 0.0) { return vec3<f32>(0.0); }

    let h = normalize(v + l);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);

    let a = max(roughness * roughness, 0.002);
    // Anisotropic GGX NDF when `aniso > 0` (brushed / lathe-turned metals)
    var d_ggx: f32;
    if (aniso > 0.01) {
        let ax = max(a * (1.0 + aniso * 0.85), 0.004);
        let ay = max(a * (1.0 - aniso * 0.55), 0.004);
        let th = dot(t, h);
        let bh = dot(b, h);
        let denom = (th * th) / (ax * ax) + (bh * bh) / (ay * ay) + nh * nh;
        d_ggx = 1.0 / (PI * ax * ay * denom * denom + 1e-6);
    } else {
        let a2 = a * a;
        let denom = nh * nh * (a2 - 1.0) + 1.0;
        d_ggx = a2 / (PI * denom * denom + 1e-6);
    }

    let k = (roughness + 1.0) * (roughness + 1.0) * 0.125;
    let gv = nv / (nv * (1.0 - k) + k);
    let gl = nl / (nl * (1.0 - k) + k);
    let g = gv * gl;

    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let spec = (d_ggx * g) * f / max(4.0 * nv * nl, 1e-4) * nl * spec_scale;

    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    var out = kd * (albedo / PI) * nl_wrap + spec;

    // Optional clearcoat specular lobe for satin PETG / molded polymer.
    if (clearcoat > 0.01 && nl > 0.0) {
        let ca = 0.032; // clearcoat roughness ~0.18 -> a = 0.0324
        let ca2 = ca * ca;
        let cd = nh * nh * (ca2 - 1.0) + 1.0;
        let d_cc = ca2 / (PI * cd * cd + 1e-6);
        let f_cc = 0.04 + 0.96 * pow(1.0 - vh, 5.0);
        let vis_cc = 0.25 / max(vh * vh, 0.05);
        out = out + vec3<f32>(d_cc * vis_cc * f_cc * clearcoat * nl);
    }
    return out;
}

// The prepass's point at pixel `px` (w = 0 where nothing was drawn).
fn world_at(px: vec2<i32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(ao_depth));
    let d = textureLoad(ao_depth, px, 0);
    if (d >= 1.0) { return vec4<f32>(0.0); }
    let ndc = vec4<f32>((f32(px.x) + 0.5) / size.x * 2.0 - 1.0, 1.0 - (f32(px.y) + 0.5) / size.y * 2.0, d, 1.0);
    let w = u.inv_vp * ndc;
    return vec4<f32>(w.xyz / w.w, 1.0);
}

// Screen-space ray-marched soft self-shadow along the key light direction using `ao_depth`.
fn screen_shadow(wp: vec3<f32>, n: vec3<f32>, l_dir: vec3<f32>, pixel: vec2<f32>) -> f32 {
    if (u.screen.w <= 0.0) { return 1.0; }
    let nl = dot(n, l_dir);
    if (nl <= 0.0) { return 0.2; }
    let radius = max(u.bounds_hi.w, 1e-3);
    let size = vec2<i32>(textureDimensions(ao_depth));
    let jitter = ign(pixel);
    let bias = max(0.011 * radius, 0.024 * radius * (1.0 - nl));
    let origin = wp + n * bias + l_dir * (0.008 * radius);
    let max_dist = 0.46 * radius;
    let thickness = 0.16 * radius;
    let steps = 12u;
    var occ = 0.0;

    for (var k = 0u; k < steps; k = k + 1u) {
        let frac = (f32(k) + jitter) / f32(steps);
        // Quadratic step spacing: dense near contact points for crisp rib/fin shadows.
        let t = max_dist * (0.15 * frac + 0.85 * frac * frac);
        let p = origin + l_dir * t;
        let q = u.vp * vec4<f32>(p, 1.0);
        if (q.w <= 0.0) { continue; }
        let ndc = q.xyz / q.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) { continue; }
        let px = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
        let d = textureLoad(ao_depth, px, 0);
        if (d < 1.0 && d < ndc.z - 0.00025) {
            let occ_w = world_at(px);
            if (occ_w.w > 0.5) {
                let d_p = length(p - u.eye.xyz);
                let d_o = length(occ_w.xyz - u.eye.xyz);
                let diff = d_p - d_o;
                if (diff > 0.0 && diff < thickness) {
                    let thick_w = 1.0 - smoothstep(thickness * 0.25, thickness, diff);
                    let dist_w = 1.0 - 0.45 * frac;
                    occ = max(occ, thick_w * dist_w);
                }
            }
        }
    }
    return 1.0 - 0.78 * occ;
}

// Multi-lobe physically based studio shading (linear HDR out when `studio_pbr` is active).
fn finished(i: VOut, n_in: vec3<f32>, visibility: f32) -> vec3<f32> {
    let metallic = i.f.x;
    let base_roughness = clamp(i.f.y, 0.04, 1.0);
    let ms = micro_surface(i.wp, n_in, metallic, base_roughness);
    let n = ms.n;
    let roughness = ms.roughness;
    let a = roughness * roughness;
    let v = normalize(u.eye.xyz - i.wp);
    let nv = clamp(dot(n, v), 0.0, 1.0);

    let sb = studio_basis();
    let side = sb[0];
    let up = sb[1];
    let front = sb[2];

    // Tangent frame on the surface for anisotropic brushed metals.
    let ref_axis = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(n.x) > 0.85);
    let tan_t = normalize(cross(ref_axis, n));
    let tan_b = cross(n, tan_t);

    let r_raw = reflect(-v, n);
    let r = normalize(mix(r_raw, n, a * a * 0.85));
    let rl = vec3<f32>(dot(r, side), dot(r, up), dot(r, front));
    let nl_studio = vec3<f32>(dot(n, side), dot(n, up), dot(n, front));

    // Material classification flags.
    let is_polymer = (metallic < 0.25) && (base_roughness <= 0.65);
    let is_foam = (metallic < 0.25) && (base_roughness > 0.65);
    let clearcoat = select(0.0, 0.26, is_polymer);
    let wrap = select(0.0, 0.08, is_polymer) + select(0.0, 0.14, is_foam);
    let spec_scale = select(1.0, 0.32, is_foam);

    var albedo = srgb_decode(clamp(i.c * ms.albedo_mul, vec3<f32>(0.0), vec3<f32>(1.0)));
    // Slightly tame hyper-saturated digital primaries on dielectrics for a natural photographic look.
    if (metallic < 0.25) {
        let lum = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
        albedo = mix(vec3<f32>(lum), albedo, 0.90);
    }

    let f0 = mix(vec3<f32>(0.04), albedo, metallic);

    // Deepened cavity/crevice AO with subtle colored multi-bounce in recesses.
    let vis_diff = pow(clamp(visibility, 0.0, 1.0), 1.55);
    let ao_bounce = mix(vec3<f32>(vis_diff), vec3<f32>(vis_diff) * (albedo * 0.55 + vec3<f32>(0.45)), 0.35);
    let specular_ao = clamp(pow(nv + visibility, exp2(-16.0 * a - 1.0)) - 1.0 + visibility, 0.0, 1.0);

    // --- 1. Environment IBL (high-contrast softbox + negative-fill studio) ---
    let ibl_spread = roughness * select(0.88, 0.72, metallic >= 0.70);
    let env_spec = studio_blurred(rl, ibl_spread) * specular_ao;
    let irr_up = smoothstep(-0.65, 0.85, nl_studio.y);
    let irradiance = mix(vec3<f32>(0.20, 0.20, 0.21), vec3<f32>(0.62, 0.63, 0.66), irr_up);
    let fd = env_brdf(vec3<f32>(0.04), roughness, nv);
    let fm = env_brdf(albedo, roughness, nv);

    let ibl_dielectric = irradiance * albedo * ao_bounce * (vec3<f32>(1.0) - fd) + env_spec * fd * spec_scale;
    let ibl_metal = env_spec * fm * 1.15;
    var color = mix(ibl_dielectric, ibl_metal, metallic) * 0.76;

    // Clearcoat IBL reflection on satin PETG / molded polymer.
    if (clearcoat > 0.01) {
        let cc_f = 0.04 + 0.96 * pow(1.0 - nv, 5.0);
        let cc_env = studio_blurred(rl, 0.18) * specular_ao;
        color = color + cc_env * (cc_f * clearcoat * 0.55);
    }

    // Soft grazing microfiber sheen (Charlie/velvet-like lobe) for open-cell EVA foam / TPU rubber.
    if (is_foam) {
        let sheen = pow(1.0 - nv, 3.2) * 0.16 * vis_diff;
        color = color + (albedo * 0.55 + vec3<f32>(0.45)) * sheen * 0.55;
    }

    // Subtle grazing Fresnel lift on bead-blasted anodized aluminum so dark parts read clearly.
    if (metallic >= 0.25 && metallic < 0.70) {
        let edge_sheen = pow(1.0 - nv, 4.0) * 0.09 * specular_ao;
        color = color + vec3<f32>(0.88, 0.92, 1.0) * edge_sheen;
    }

    // --- 2. Direct Analytical Studio Lights (Key + Fill + Rim) ---
    let l_key = studio_key_dir(sb);
    let l_fill = normalize(-side * 0.78 + up * 0.36 + front * 0.51);
    let l_rim = normalize(-side * 0.52 + up * 0.56 - front * 0.64);

    let key_vis = screen_shadow(i.wp, n_in, l_key, i.pos.xy);
    let key_rad = vec3<f32>(2.45, 2.36, 2.22) * key_vis;
    let fill_rad = vec3<f32>(0.72, 0.80, 0.92) * mix(0.45, 1.0, vis_diff);
    let rim_rad = vec3<f32>(1.38, 1.44, 1.56) * mix(0.35, 1.0, visibility);

    color = color + direct_brdf(n, tan_t, tan_b, v, l_key, albedo, f0, metallic, roughness, ms.aniso, clearcoat, wrap, spec_scale) * key_rad;
    color = color + direct_brdf(n, tan_t, tan_b, v, l_fill, albedo, f0, metallic, roughness, ms.aniso, clearcoat, wrap, spec_scale) * fill_rad;
    color = color + direct_brdf(n, tan_t, tan_b, v, l_rim, albedo, f0, metallic, roughness, ms.aniso, clearcoat, wrap, spec_scale) * rim_rad;

    // In studio PBR photography mode, keep linear HDR so `fs_post` performs glint bloom + tone-mapping.
    if (u.bounds_lo.w > 0.5) {
        return max(color, vec3<f32>(0.0));
    }
    return max(pbr_neutral(color * 1.15), vec3<f32>(0.0));
}

// SolidCraft `occlusion_term`: cosine-weighted hemisphere samples, turned by a different angle at
// each pixel, tested against the depth prepass; a point one radius toward the eye bounds the
// depth range, so distant foreground geometry casts no dark halo onto the background.
fn occlusion_term(wp: vec3<f32>, n: vec3<f32>, pixel: vec2<f32>) -> f32 {
    let radius = u.screen.w;
    let size = vec2<i32>(textureDimensions(ao_depth));
    let axis = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t0 = normalize(cross(axis, n));
    let b0 = cross(n, t0);
    let turn = ign(pixel);
    let t = t0 * cos(turn * 6.2831853) + b0 * sin(turn * 6.2831853);
    let b = cross(n, t);
    let count = 16u;
    var occ = 0.0;
    for (var k = 0u; k < count; k = k + 1u) {
        let fk = f32(k) + 0.5;
        let rr = sqrt(fk / f32(count));
        let phi = fk * 2.3999632;
        let h = sqrt(max(1.0 - rr * rr, 0.0));
        let reach = mix(0.2, 1.0, fract(fk * 0.618034 + turn));
        let p = wp + n * (radius * 0.03) + (t * (cos(phi) * rr) + b * (sin(phi) * rr) + n * h) * (radius * reach);
        let q = u.vp * vec4<f32>(p, 1.0);
        if (q.w <= 0.0) { continue; }
        let ndc = q.xyz / q.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) { continue; }
        let px = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
        let d = textureLoad(ao_depth, px, 0);
        if (d < 1.0 && d < ndc.z) {
            let qn = u.vp * vec4<f32>(p + normalize(u.eye.xyz - p) * radius, 1.0);
            if (d > qn.z / qn.w) { occ = occ + 1.0; }
        }
    }
    return 1.0 - 0.85 * occ / f32(count);
}

@fragment
fn fs_ao(v: BOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(ao_depth));
    let px = vec2<i32>(v.pos.xy);
    let c = world_at(px);
    if (c.w < 0.5 || u.screen.w <= 0.0) { return vec4<f32>(1.0); }
    let l = world_at(clamp(px - vec2<i32>(1, 0), vec2<i32>(0), size - 1));
    let r = world_at(clamp(px + vec2<i32>(1, 0), vec2<i32>(0), size - 1));
    let up = world_at(clamp(px - vec2<i32>(0, 1), vec2<i32>(0), size - 1));
    let dn = world_at(clamp(px + vec2<i32>(0, 1), vec2<i32>(0), size - 1));
    var dx = r.xyz - c.xyz;
    if (r.w < 0.5 || (l.w > 0.5 && length(c.xyz - l.xyz) < length(dx))) { dx = c.xyz - l.xyz; }
    var dy = dn.xyz - c.xyz;
    if (dn.w < 0.5 || (up.w > 0.5 && length(c.xyz - up.xyz) < length(dy))) { dy = c.xyz - up.xyz; }
    var n = cross(dx, dy);
    if (dot(n, n) < 1e-20) { return vec4<f32>(1.0); }
    n = normalize(n);
    if (dot(n, u.eye.xyz - c.xyz) < 0.0) { n = -n; }
    return vec4<f32>(occlusion_term(c.xyz, n, v.pos.xy), 0.0, 0.0, 1.0);
}

// The occlusion at a face's pixel: a 5 x 5 blur over pixels of about the same depth.
fn visibility(pixel: vec2<f32>) -> f32 {
    if (u.screen.w <= 0.0) { return 1.0; }
    let size = vec2<i32>(textureDimensions(ao_map));
    let px = clamp(vec2<i32>(pixel), vec2<i32>(0), size - 1);
    let d0 = 1.0 - textureLoad(ao_depth, px, 0);
    var acc = 0.0;
    var w = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let q = clamp(px + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            let d = 1.0 - textureLoad(ao_depth, q, 0);
            if (abs(d - d0) <= 0.04 * d0) {
                acc = acc + textureLoad(ao_map, q, 0).r;
                w = w + 1.0;
            }
        }
    }
    return select(1.0, acc / w, w > 0.0);
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    // Derivatives first, in uniform control flow.
    let ln = length(i.n);
    let nn = i.n / max(ln, 1e-6);
    let v0 = normalize(u.back.xyz);
    let ndv = dot(nn, v0);
    let fw = fwidth(ndv);
    let edge = min(min(i.bc.x, i.bc.y), i.bc.z);
    let few = fwidth(edge);
    // Height contours (hologram): the world height in steps of a twelfth of the scene's radius.
    let hs = i.wp.y / max(u.bounds_hi.w / 12.0, 1e-6);
    let fhs = fwidth(hs);
    let holo = u.sky.w > 0.5 && u.screen.z < 0.5;
    if (holo) {
        return hologram(i, ndv, edge, few, fw, hs, fhs);
    }
    if (i.f.w < 0.5 / 255.0) {
        return vec4<f32>(srgb_decode(i.c), 1.0);
    }
    // Two-sided: a face seen from behind is lit as its front.
    var n = nn;
    if (dot(n, v0) < 0.0) { n = -n; }
    var c: vec3<f32>;
    let studio_pbr = u.bounds_lo.w > 0.5;
    if (u.screen.z > 0.5) {
        // Result colours stay as assigned: only the facing shades them, no gloss, no occlusion.
        c = srgb_decode(i.c * (0.62 + 0.38 * max(dot(n, v0), 0.0)));
    } else {
        let vis = visibility(i.pos.xy);
        if (i.f.z > 0.5) {
            c = finished(i, n, vis);
        } else {
            let key = normalize(v0 * 0.8 + vec3<f32>(-0.3, 0.6, -0.2));
            let diff = max(dot(n, key), 0.0);
            let fill = max(dot(n, v0), 0.0);
            let h = normalize(key + v0);
            let spec = pow(max(dot(n, h), 0.0), 40.0) * 0.25;
            c = srgb_decode(min(sky_lit(i.c, n, diff, fill, vis) + vec3<f32>(spec), vec3<f32>(1.0)));
        }
    }
    // Silhouettes: drawn in CAD/analysis mode, suppressed in photorealistic studio PBR mode.
    if (!studio_pbr && ln > 0.5 && fw > 1e-6) {
        let a = 1.0 - smoothstep(fw * 0.8, fw * 2.0, abs(ndv));
        c = mix(c, srgb_decode(vec3<f32>(0.07, 0.08, 0.10)), a);
    }
    if (u.sky.w > 0.5) {
        // Result colours on the hologram backdrop: the scan band passes over them too.
        c = c + pal().line * scan_band(i.wp) * 0.35;
    }
    if (i.hi == 1u) {
        // A part picked in the inspector: tinted toward the selection blue, its shading kept.
        c = mix(c, vec3<f32>(0.05, 0.32, 0.95) * (0.35 + 0.65 * max(dot(n, v0), 0.0)), 0.55);
    }
    return vec4<f32>(c, 1.0);
}

// The hologram palettes. sky.w = 1: electric blue-white; sky.w = 2: Shrine gate (ink #10121E,
// wine #2D1827, gate red #7C2D32, rose #C57B71, blush #E2D3CE).
struct Pal { glass: vec3<f32>, glow: vec3<f32>, core: vec3<f32>, hot: vec3<f32>, line: vec3<f32> };
fn pal() -> Pal {
    if (u.sky.w > 1.5) {
        return Pal(srgb_decode(vec3<f32>(0.176, 0.094, 0.153)), srgb_decode(vec3<f32>(0.773, 0.482, 0.443)),
                   srgb_decode(vec3<f32>(0.953, 0.906, 0.890)), srgb_decode(vec3<f32>(0.93, 0.36, 0.33)),
                   srgb_decode(vec3<f32>(0.773, 0.482, 0.443)));
    }
    return Pal(srgb_decode(vec3<f32>(0.208, 0.369, 0.416)), srgb_decode(vec3<f32>(0.310, 0.847, 1.0)),
               srgb_decode(vec3<f32>(0.784, 0.969, 1.0)), srgb_decode(vec3<f32>(1.0, 0.624, 0.263)),
               srgb_decode(vec3<f32>(0.31, 0.85, 1.0)));
}

// The live window's scan band: a thin slice of light rising through the object every four seconds.
fn scan_band(wp: vec3<f32>) -> f32 {
    if (u.fx.z < 0.5) { return 0.0; }
    let r = max(u.bounds_hi.w, 1e-3);
    let span = u.bounds_hi.y - u.bounds_lo.y + 0.4 * r;
    let y = u.bounds_lo.y - 0.2 * r + span * fract(u.fx.x / 4.0);
    let d = (wp.y - y) / (0.03 * r);
    return exp(-d * d);
}

// The hologram style: additive glass, rim glow, wireframe and height contours (x-ray, no depth).
fn hologram(i: VOut, ndv: f32, edge: f32, few: f32, fw: f32, hs: f32, fhs: f32) -> vec4<f32> {
    let p = pal();
    if (i.f.w < 0.5 / 255.0) {
        var lc = p.core * 0.85;
        if (i.hi == 1u) { lc = p.hot; }
        return vec4<f32>(lc, 1.0);
    }
    let k = 1.0 - clamp(abs(ndv), 0.0, 1.0);
    let turning = smoothstep(0.0, 0.03, fw);
    let rim = pow(k, 2.2) * mix(0.12, 1.0, turning);
    let wire = (1.0 - smoothstep(0.0, max(few, 1e-5) * 1.3, edge)) * turning;
    let dc = abs(fract(hs + 0.5) - 0.5);
    let contour = (1.0 - smoothstep(0.0, max(fhs, 1e-5) * 1.2, dc)) * step(fhs, 0.45);
    var c = p.glass * 0.10 + p.glow * (rim * 0.50 + wire * 0.16 + contour * 0.22) + p.core * pow(k, 9.0) * 0.45 * turning;
    c = c + p.core * scan_band(i.wp) * 0.55;
    if (i.hi == 1u) {
        c = c * 0.35 + p.hot * (0.10 + rim * 0.70 + wire * 0.25);
    }
    return vec4<f32>(c, 1.0);
}

struct BOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs_blit(@builtin(vertex_index) i: u32) -> BOut {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var o: BOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

// Multi-ray softbox screen-space directional key shadow cast onto the studio cyclorama floor.
// Traces 4 cone-jittered rays within the key softbox's angular footprint so the floor shadow
// has a buttery-smooth studio penumbra with zero stipple noise or bounding-box clipping.
fn floor_key_shadow(hit: vec3<f32>, l_key: vec3<f32>, pixel: vec2<f32>) -> f32 {
    let radius = max(u.bounds_hi.w, 1e-3);
    let size = vec2<i32>(textureDimensions(ao_depth));
    let hi_y = u.bounds_hi.y + 0.15 * radius;
    let max_dist = 1.85 * radius;

    let up_ref = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(l_key.y) > 0.9);
    let lt = normalize(cross(up_ref, l_key));
    let lb = cross(l_key, lt);
    let turn = ign(pixel) * 6.2831853;

    var total_occ = 0.0;
    let rays = 4u;
    let steps = 10u;
    for (var r = 0u; r < rays; r = r + 1u) {
        let ang = turn + f32(r) * 1.5707963;
        let cone = 0.11 * select(0.55, 1.0, (r & 1u) == 1u);
        let dir = normalize(l_key + (lt * cos(ang) + lb * sin(ang)) * cone);
        let step_jit = fract(ign(pixel + vec2<f32>(f32(r) * 17.3, f32(r) * 9.1)));
        var ray_occ = 0.0;
        for (var k = 0u; k < steps; k = k + 1u) {
            let frac = (f32(k) + step_jit) / f32(steps);
            let t = max_dist * (0.03 + 0.97 * frac * frac);
            let p = hit + dir * t;
            if (p.y > hi_y) { break; }
            let q = u.vp * vec4<f32>(p, 1.0);
            if (q.w <= 0.0) { continue; }
            let ndc = q.xyz / q.w;
            let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) { continue; }
            let px = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
            let d = textureLoad(ao_depth, px, 0);
            if (d < 1.0) {
                let occ_w = world_at(px);
                if (occ_w.w > 0.5 && occ_w.y >= u.bounds_lo.y - 0.04 * radius) {
                    let dist = length(occ_w.xyz - p);
                    let soft_r = (0.28 + 0.24 * frac) * radius;
                    if (dist < soft_r) {
                        let hit_w = (1.0 - smoothstep(0.04 * radius, soft_r, dist)) * (1.0 - 0.65 * frac);
                        ray_occ = max(ray_occ, hit_w);
                    }
                }
            }
        }
        total_occ = total_occ + ray_occ;
    }
    return total_occ / f32(rays);
}

// The backdrop: flat gradient for CAD/analysis, grid for hologram, or a seamless studio cyclorama
// sweep floor at `y = bounds_lo.y` with grounded contact + directional key shadow in studio PBR mode.
@fragment
fn fs_bg(v: BOut) -> @location(0) vec4<f32> {
    if (u.sky.w > 0.5) {
        let p = pal();
        var c = mix(u.bg_top.rgb, u.bg_bot.rgb, smoothstep(0.0, 1.0, v.uv.y));
        let d = length(v.uv - vec2<f32>(0.5, 0.45));
        c = c * (1.0 - 0.55 * smoothstep(0.35, 0.85, d));
        // The floor: a grid at the scene's lowest point, in perspective, with range rings round the
        // centre at one, two and three radii. Derivatives first, in uniform control flow.
        let ndc = vec2<f32>(v.uv.x * 2.0 - 1.0, 1.0 - v.uv.y * 2.0);
        let pn = u.inv_vp * vec4<f32>(ndc, 0.0, 1.0);
        let pf = u.inv_vp * vec4<f32>(ndc, 1.0, 1.0);
        let ro = pn.xyz / pn.w;
        let rd = normalize(pf.xyz / pf.w - ro);
        let radius = max(u.bounds_hi.w, 1e-3);
        let y0 = u.bounds_lo.y - 0.02 * radius;
        let t = (y0 - ro.y) / select(rd.y, -1e-6, abs(rd.y) < 1e-6);
        let hit = ro + rd * max(t, 0.0);
        let centre = (u.bounds_lo.xz + u.bounds_hi.xz) * 0.5;
        let q = (hit.xz - centre) / (radius * 0.5);
        let fq = fwidth(q);
        let gq = abs(fract(q + 0.5) - 0.5) / max(fq, vec2<f32>(1e-5));
        let grid = 1.0 - min(min(gq.x, gq.y), 1.0);
        let rr = length(hit.xz - centre) / radius;
        let frr = fwidth(rr);
        let ring = 1.0 - min(abs(fract(rr + 0.5) - 0.5) / max(frr, 1e-5), 1.0);
        let on_floor = select(0.0, 1.0, t > 0.0 && rd.y < -0.002);
        let fade = exp(-rr * 0.55) * on_floor;
        let near = step(rr, 3.2);
        c = c + p.line * (grid * 0.10 + ring * near * 0.28) * fade;
        // Haze toward the horizon: the floor fades into distance instead of ending.
        c = c + p.line * exp(-abs(rd.y) * 22.0) * 0.035;
        // When a scene appears (live window): one ring runs out across the floor.
        if (u.fx.z > 0.5) {
            let wave = u.fx.y * 1.3;
            let wd = (rr - wave) / 0.05;
            c = c + p.line * exp(-wd * wd) * exp(-u.fx.y * 0.7) * on_floor * 0.8;
        }
        return vec4<f32>(c, 1.0);
    }

    // Studio PBR seamless cyclorama sweep floor + grounded shadows.
    if (u.bounds_lo.w > 0.5) {
        let ndc = vec2<f32>(v.uv.x * 2.0 - 1.0, 1.0 - v.uv.y * 2.0);
        let p_near = u.inv_vp * vec4<f32>(ndc, 0.0, 1.0);
        let p_far = u.inv_vp * vec4<f32>(ndc, 1.0, 1.0);
        let ro = p_near.xyz / p_near.w;
        let rd = normalize(p_far.xyz / p_far.w - ro);

        // Seamless bright editorial cyclorama cove backdrop with soft overhead light pool.
        let pool_d = length((v.uv - vec2<f32>(0.50, 0.45)) * vec2<f32>(1.08, 1.22));
        let cove_bright = vec3<f32>(0.88, 0.875, 0.868);
        let cove_edge = vec3<f32>(0.72, 0.725, 0.735);
        var col = mix(cove_bright, cove_edge, smoothstep(0.14, 0.96, pool_d));
        col = col * mix(0.96, 1.02, smoothstep(0.0, 0.65, v.uv.y));

        let y_floor = u.bounds_lo.y;
        let radius = max(u.bounds_hi.w, 1e-3);
        let center_xz = (u.bounds_lo.xz + u.bounds_hi.xz) * 0.5;
        let ext_xz = max((u.bounds_hi.xz - u.bounds_lo.xz) * 0.5, vec2<f32>(0.12 * radius));

        if (rd.y < -0.002 && ro.y > y_floor) {
            let t_hit = (y_floor - ro.y) / rd.y;
            if (t_hit > 0.0 && t_hit < 30.0 * radius) {
                let hit = ro + rd * t_hit;
                let rel = hit.xz - center_xz;
                let d_rad = length(rel) / radius;

                // Seamless fade into infinity cove wall (no hard horizon edge).
                let floor_vis = exp(-d_rad * d_rad * 0.09) * smoothstep(-0.002, -0.055, rd.y);

                // Satin studio cyclorama surface color + gentle grazing Fresnel sheen.
                let fres = pow(1.0 - clamp(-rd.y, 0.0, 1.0), 4.0);
                var floor_col = mix(vec3<f32>(0.85, 0.846, 0.838), vec3<f32>(0.91, 0.908, 0.902), fres * 0.60);

                // 1. Soft analytical contact ambient occlusion under the scene's XZ footprint.
                let norm_xz = rel / (ext_xz * 1.02);
                let foot_d = length(norm_xz);
                let contact_tight = exp(-foot_d * foot_d * 2.6) * 0.42;
                let contact_wide = exp(-foot_d * foot_d * 0.62) * 0.16;

                // 2. Softbox screen-space directional key shadow cast onto the cyclorama.
                let sb = studio_basis();
                let l_key = studio_key_dir(sb);
                let key_occ = floor_key_shadow(hit + vec3<f32>(0.0, 0.003 * radius, 0.0), l_key, v.pos.xy);
                // Smooth radial envelope so distant shadow tails feather naturally into the cove.
                let shadow_env = exp(-d_rad * d_rad * 0.32);
                let shadow_shift = rel + l_key.xz * (0.26 * radius);
                let dir_foot = length(shadow_shift / (ext_xz * 1.15));
                let soft_cast = exp(-dir_foot * dir_foot * 1.55) * 0.20;

                let total_shadow = clamp(contact_tight + contact_wide + max(key_occ * 0.38 * shadow_env, soft_cast), 0.0, 0.66);
                let shadow_tint = mix(vec3<f32>(1.0), vec3<f32>(0.89, 0.91, 0.96), total_shadow);
                floor_col = floor_col * (1.0 - total_shadow) * shadow_tint;

                col = mix(col, floor_col, floor_vis);
            }
        }
        return vec4<f32>(col, 1.0);
    }

    let c = mix(u.bg_top.rgb, u.bg_bot.rgb, smoothstep(0.0, 1.0, v.uv.y));
    return vec4<f32>(c, 1.0);
}

@group(0) @binding(1) var post_src: texture_2d<f32>;
@group(0) @binding(3) var labels: texture_2d<f32>;

// The measuring overlay (hologram styles), in pixels: the scene's bounding box as corner brackets,
// a reticle on its centre, and corner marks on the frame.
fn seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}
fn to_px(w: vec3<f32>, size: vec2<f32>) -> vec3<f32> {
    let c = u.vp * vec4<f32>(w, 1.0);
    let n = c.xy / max(c.w, 1e-6);
    return vec3<f32>((n.x * 0.5 + 0.5) * size.x, (0.5 - n.y * 0.5) * size.y, c.w);
}
fn stroke(d: f32, width: f32) -> f32 {
    return 1.0 - smoothstep(width * 0.5, width * 0.5 + 1.0, d);
}
fn overlay(p: vec2<f32>, size: vec2<f32>) -> f32 {
    let s = min(size.x, size.y) / 800.0;
    var a = 0.0;
    // Frame corners.
    let m = 18.0 * s;
    let l = 34.0 * s;
    // fx.w flags: 1 = a plain picture, to be cropped (no frame corners); 2 = no grain.
    let plain = (u32(u.fx.w + 0.5) & 1u) != 0u;
    for (var k = 0; k < select(4, 0, plain); k = k + 1) {
        let cx = select(m, size.x - m, (k & 1) == 1);
        let cy = select(m, size.y - m, (k & 2) == 2);
        let dx = select(l, -l, (k & 1) == 1);
        let dy = select(l, -l, (k & 2) == 2);
        a = max(a, stroke(seg(p, vec2<f32>(cx, cy), vec2<f32>(cx + dx, cy)), 1.6 * s) * 0.55);
        a = max(a, stroke(seg(p, vec2<f32>(cx, cy), vec2<f32>(cx, cy + dy)), 1.6 * s) * 0.55);
    }
    // Bounding box: at each corner, a bracket a fifth of each edge long.
    let lo = u.bounds_lo.xyz;
    let hi = u.bounds_hi.xyz;
    for (var k = 0; k < 8; k = k + 1) {
        let cw = vec3<f32>(select(lo.x, hi.x, (k & 1) == 1), select(lo.y, hi.y, (k & 2) == 2), select(lo.z, hi.z, (k & 4) == 4));
        let c0 = to_px(cw, size);
        if (c0.z <= 0.0) { continue; }
        let ex = vec3<f32>(select(1.0, -1.0, (k & 1) == 1) * (hi.x - lo.x) * 0.2, 0.0, 0.0);
        let ey = vec3<f32>(0.0, select(1.0, -1.0, (k & 2) == 2) * (hi.y - lo.y) * 0.2, 0.0);
        let ez = vec3<f32>(0.0, 0.0, select(1.0, -1.0, (k & 4) == 4) * (hi.z - lo.z) * 0.2);
        a = max(a, stroke(seg(p, c0.xy, to_px(cw + ex, size).xy), 1.4 * s) * 0.8);
        a = max(a, stroke(seg(p, c0.xy, to_px(cw + ey, size).xy), 1.4 * s) * 0.8);
        a = max(a, stroke(seg(p, c0.xy, to_px(cw + ez, size).xy), 1.4 * s) * 0.8);
    }
    // Reticle on the centre: a ring and four ticks with a gap.
    let c = to_px((lo + hi) * 0.5, size);
    if (c.z > 0.0) {
        let r = length(p - c.xy);
        let ease = select(1.0, 1.0 + 2.5 * exp(-u.fx.y * 3.0), u.fx.z > 0.5);
        a = max(a, stroke(abs(r - 9.0 * s * ease), 1.2 * s) * 0.6);
        let g = 14.0 * s * ease;
        let t = 26.0 * s * ease;
        a = max(a, stroke(seg(p, c.xy + vec2<f32>(g, 0.0), c.xy + vec2<f32>(t, 0.0)), 1.2 * s) * 0.6);
        a = max(a, stroke(seg(p, c.xy - vec2<f32>(g, 0.0), c.xy - vec2<f32>(t, 0.0)), 1.2 * s) * 0.6);
        a = max(a, stroke(seg(p, c.xy + vec2<f32>(0.0, g), c.xy + vec2<f32>(0.0, t)), 1.2 * s) * 0.6);
        a = max(a, stroke(seg(p, c.xy - vec2<f32>(0.0, g), c.xy - vec2<f32>(0.0, t)), 1.2 * s) * 0.6);
    }
    // The result's peak, live: a ring pulsing outward from it.
    if (u.peak.w > 0.5 && u.fx.z > 0.5) {
        let k = to_px(u.peak.xyz, size);
        if (k.z > 0.0) {
            let ph = fract(u.fx.x * 0.8);
            a = max(a, stroke(abs(length(p - k.xy) - (8.0 + 22.0 * ph) * s), 1.5 * s) * (1.0 - ph));
        }
    }
    return a;
}



// Post-processing pass:
//  - Hologram: additive blue-white bloom + scanlines.
//  - Studio PBR: subtle HDR specular glint bloom (>1.05), filmic PBR-Neutral tone mapping,
//    gentle studio lens vignette, and anti-banding dither.
//  - CAD / Analysis: exact passthrough.
@fragment
fn fs_post(v: BOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(post_src));
    let px = vec2<i32>(v.pos.xy);
    let c = textureLoad(post_src, px, 0).rgb;

    if (u.sky.w > 0.5) {
        // Lens character: red and blue fringe apart toward the edges (up to ~2 px in the corners).
        let uvc = v.pos.xy / vec2<f32>(size) - vec2<f32>(0.5);
        let off = vec2<i32>(round(uvc * dot(uvc, uvc) * 9.0));
        let cr = textureLoad(post_src, clamp(px + off, vec2<i32>(0), size - 1), 0).r;
        let cb = textureLoad(post_src, clamp(px - off, vec2<i32>(0), size - 1), 0).b;
        let c = vec3<f32>(cr, c.g, cb);
        let analysis = u.screen.z > 0.5;
        let thr = select(0.12, 0.55, analysis);
        let gain = select(1.6, 0.5, analysis);
        var bloom = vec3<f32>(0.0);
        var w = 0.0;
        for (var ring = 1; ring <= 3; ring = ring + 1) {
            for (var k = 0; k < 8; k = k + 1) {
                let a = f32(k) * 0.7853982 + f32(ring) * 0.39;
                let off = vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * f32(ring) * 3.0));
                let q = clamp(px + off, vec2<i32>(0), size - 1);
                let s = textureLoad(post_src, q, 0).rgb;
                let wt = 1.0 / f32(ring);
                bloom = bloom + max(s - vec3<f32>(thr), vec3<f32>(0.0)) * wt;
                w = w + wt;
            }
        }
        var o = c + bloom / w * gain;
        o = o * (0.93 + 0.07 * step(0.5, fract(v.pos.y / 3.0)));
        o = o + pal().line * overlay(v.pos.xy, vec2<f32>(size));
        // The labels, with a soft glow of their own.
        let lb = textureLoad(labels, px, 0);
        var halo = 0.0;
        for (var k = 0; k < 8; k = k + 1) {
            let a = f32(k) * 0.7853982;
            let q = clamp(px + vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * 3.0)), vec2<i32>(0), size - 1);
            // Only text and lines glow (alpha above 0.65); the dark panels behind them do not.
            halo = halo + max(textureLoad(labels, q, 0).a - 0.65, 0.0) / 0.35;
        }
        o = mix(o, srgb_decode(lb.rgb), lb.a) + pal().line * (halo / 8.0) * 0.28;
        // Fine grain; it moves only in the live window.
        if ((u32(u.fx.w + 0.5) & 2u) == 0u) {
            o = o + vec3<f32>((ign(v.pos.xy + vec2<f32>(u.fx.x * 61.0, u.fx.x * 37.0)) - 0.5) * 0.028);
        }
        return vec4<f32>(max(o, vec3<f32>(0.0)), 1.0);
    }

    if (u.bounds_lo.w > 0.5) {
        // Subtle HDR specular glint bloom (only triggers on hot metallic/clearcoat highlights > 1.05).
        var bloom = vec3<f32>(0.0);
        var bw = 0.0;
        for (var ring = 1; ring <= 2; ring = ring + 1) {
            let rad = select(2.5, 6.0, ring == 2);
            let wt = select(1.0, 0.55, ring == 2);
            for (var k = 0; k < 8; k = k + 1) {
                let a = f32(k) * 0.7853982 + f32(ring) * 0.3927;
                let off = vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * rad));
                let q = clamp(px + off, vec2<i32>(0), size - 1);
                let s = textureLoad(post_src, q, 0).rgb;
                let excess = max(s - vec3<f32>(1.02), vec3<f32>(0.0));
                bloom = bloom + excess * wt;
                bw = bw + wt;
            }
        }
        var hdr = c + (bloom / bw) * 0.17;

        // Filmic highlight roll-off (Khronos PBR Neutral) + subtle photographic lens vignette.
        var o = pbr_neutral(hdr);
        let d = length((v.uv - vec2<f32>(0.5, 0.48)) * vec2<f32>(1.15, 1.0));
        o = o * (1.0 - 0.08 * smoothstep(0.48, 1.14, d));

        // Micro-dither to keep smooth cyclorama gradients free of 8-bit banding.
        let dither = (ign(v.pos.xy) - 0.5) / 255.0;
        return vec4<f32>(clamp(o + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }

    return vec4<f32>(c, 1.0);
}

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;

fn enc(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

// The window's frame is not sRGB: write sRGB-encoded values into it.
@fragment
fn fs_blit_encode(v: BOut) -> @location(0) vec4<f32> {
    return vec4<f32>(enc(textureSample(tex, smp, v.uv).rgb), 1.0);
}

@fragment
fn fs_blit(v: BOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(tex, smp, v.uv).rgb, 1.0);
}
