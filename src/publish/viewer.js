/* The Bench's scene viewer for `invntr publish`: WebGL2, no libraries, no network.
 *
 * Reads the Bench's GLB subset (crates/scene, instruments/_lib/bench_scene.py): triangles and
 * lines; POSITION, NORMAL, COLOR_0 (linear, normalised u16 RGBA); u32 indices; material 0 matte,
 * 1 lines, 2+ metallic-roughness finishes; asset.extras {name, unit, legend}; mesh.extras.color for
 * a line set (sRGB). Draws it the way the window does (crates/view/src/view.wgsl, render.rs): the
 * studio look (sky-lit matte, metal and roughness against SolidCraft's analytic studio, PBR
 * Neutral tone mapping, silhouettes; no ambient occlusion here) and the hologram look (additive
 * glass, rim glow on curved bodies, wireframe, bright edges, screen grid, bloom, scanlines).
 * A scene with a legend is always drawn in studio, matte: its colours are a reading.
 */
(function () {
  'use strict';

  // ---------------------------------------------------------------------------------------------
  // GLB

  function toSrgb8(l) {
    l = Math.min(Math.max(l, 0), 1);
    const s = l <= 0.0031308 ? l * 12.92 : 1.055 * Math.pow(l, 1 / 2.4) - 0.055;
    return Math.round(Math.min(Math.max(s * 255, 0), 255));
  }

  function parseGLB(buf) {
    const dv = new DataView(buf);
    if (buf.byteLength < 20 || dv.getUint32(0, true) !== 0x46546c67) throw new Error('not a GLB file');
    const jsonLen = dv.getUint32(12, true);
    if (dv.getUint32(16, true) !== 0x4e4f534a) throw new Error('GLB: the first chunk is not JSON');
    const json = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 20, jsonLen)));
    let bin = new Uint8Array(0);
    const binAt = 20 + jsonLen;
    if (binAt + 8 <= buf.byteLength) {
      const binLen = dv.getUint32(binAt, true);
      bin = new Uint8Array(buf, binAt + 8, binLen);
    }
    const COMPS = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4 };
    const SIZE = { 5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4 };
    function read(i) {
      const a = json.accessors[i];
      const bv = json.bufferViews[a.bufferView];
      const comps = COMPS[a.type] || 1;
      const size = SIZE[a.componentType];
      const stride = bv.byteStride || comps * size;
      const base = (bv.byteOffset || 0) + (a.byteOffset || 0);
      const n = a.count * comps;
      const out = a.componentType === 5126 ? new Float32Array(n) : new Float64Array(n);
      const v = new DataView(bin.buffer, bin.byteOffset);
      for (let k = 0; k < a.count; k++) {
        const at = base + k * stride;
        for (let c = 0; c < comps; c++) {
          const o = at + c * size;
          let x;
          switch (a.componentType) {
            case 5126: x = v.getFloat32(o, true); break;
            case 5125: x = v.getUint32(o, true); break;
            case 5123: x = v.getUint16(o, true); if (a.normalized) x /= 65535; break;
            case 5121: x = v.getUint8(o); if (a.normalized) x /= 255; break;
            case 5122: x = v.getInt16(o, true); if (a.normalized) x = Math.max(x / 32767, -1); break;
            default: x = v.getInt8(o); if (a.normalized) x = Math.max(x / 127, -1);
          }
          out[k * comps + c] = x;
        }
      }
      return { data: out, comps: comps, count: a.count };
    }
    const ex = (json.asset && json.asset.extras) || {};
    const scene = { name: ex.name || '', unit: ex.unit || '', legend: ex.legend && typeof ex.legend === 'object' ? ex.legend : null, meshes: [], lines: [] };
    const mats = json.materials || [];
    (json.meshes || []).forEach(function (mesh) {
      const lc = mesh.extras && Array.isArray(mesh.extras.color) ? mesh.extras.color : [30, 34, 40];
      (mesh.primitives || []).forEach(function (p) {
        const mode = p.mode === undefined ? 4 : p.mode;
        if (p.attributes.POSITION === undefined) return;
        const pos = read(p.attributes.POSITION);
        if (mode === 4) {
          const n = pos.count;
          const nrm = p.attributes.NORMAL !== undefined ? read(p.attributes.NORMAL).data : null;
          let col = null;
          if (p.attributes.COLOR_0 !== undefined) {
            const c = read(p.attributes.COLOR_0);
            col = new Uint8Array(n * 3);
            for (let k = 0; k < n; k++) for (let j = 0; j < 3; j++) col[k * 3 + j] = toSrgb8(c.data[k * c.comps + j]);
          }
          let idx;
          if (p.indices !== undefined) idx = read(p.indices).data;
          else { idx = new Uint32Array(n); for (let k = 0; k < n; k++) idx[k] = k; }
          let finish = null;
          if (p.material !== undefined && p.material !== 0) {
            const pbr = (mats[p.material] || {}).pbrMetallicRoughness || {};
            finish = [pbr.metallicFactor === undefined ? 1 : pbr.metallicFactor, pbr.roughnessFactor === undefined ? 1 : pbr.roughnessFactor];
          }
          scene.meshes.push({ name: mesh.name || '', pos: pos.data, nrm: nrm, col: col, idx: idx, finish: finish });
        } else if (mode === 1) {
          scene.lines.push({ name: mesh.name || '', pos: pos.data, color: lc });
        }
      });
    });
    let lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
    function grow(a) { for (let k = 0; k + 2 < a.length; k += 3) for (let j = 0; j < 3; j++) { const x = a[k + j]; if (x < lo[j]) lo[j] = x; if (x > hi[j]) hi[j] = x; } }
    scene.meshes.forEach(function (m) { grow(m.pos); });
    scene.lines.forEach(function (l) { grow(l.pos); });
    if (!isFinite(lo[0])) { lo = [-1, -1, -1]; hi = [1, 1, 1]; }
    scene.lo = lo; scene.hi = hi;
    scene.triangles = scene.meshes.reduce(function (s, m) { return s + Math.floor(m.idx.length / 3); }, 0);
    return scene;
  }

  /** The banded blue-cyan-green-yellow-red scale (bench-scene's band_color), sRGB 0-255. */
  function bandColor(t, bands) {
    t = isFinite(t) ? Math.min(Math.max(t, 0), 1) : 0;
    const b = Math.max(bands || 12, 2);
    const k = Math.min(Math.floor(t * b), b - 1) / (b - 1);
    const S = [[0, [0.10, 0.15, 0.75]], [0.25, [0.05, 0.65, 0.95]], [0.5, [0.20, 0.80, 0.30]], [0.75, [0.95, 0.85, 0.10]], [1, [0.85, 0.12, 0.10]]];
    let c = S[4][1];
    for (let i = 0; i < 4; i++) {
      const a = S[i], bb = S[i + 1];
      if (k <= bb[0]) { const f = (k - a[0]) / (bb[0] - a[0]); c = [0, 1, 2].map(function (j) { return a[1][j] + f * (bb[1][j] - a[1][j]); }); break; }
    }
    return c.map(function (x) { return Math.round(x * 255); });
  }

  // ---------------------------------------------------------------------------------------------
  // Camera (render.rs's orbit camera: Y up, azimuth about Y from +Z toward +X, degrees)

  function Camera() { this.azimuth = -35; this.elevation = 28; this.distance = 3.6; this.pan = [0, 0]; this.fov = 35; }
  function norm3(v) { const l = Math.max(Math.hypot(v[0], v[1], v[2]), 1e-12); return [v[0] / l, v[1] / l, v[2] / l]; }
  function cross3(a, b) { return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]; }
  function dot3(a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
  Camera.prototype.basis = function () {
    const az = this.azimuth * Math.PI / 180, el = Math.min(Math.max(this.elevation, -89.5), 89.5) * Math.PI / 180;
    const t = [Math.cos(el) * Math.sin(az), Math.sin(el), Math.cos(el) * Math.cos(az)];
    const r = norm3(cross3([0, 1, 0], t));
    return [t, r, cross3(t, r)];
  };
  Camera.prototype.frame = function (center, radius, aspect) {
    const b = this.basis(), t = b[0], r = b[1], u = b[2];
    radius = Math.max(radius, 1e-6);
    const tg = [0, 1, 2].map(function (j) { return center[j] + radius * (this.pan[0] * r[j] + this.pan[1] * u[j]); }, this);
    const d = Math.max(this.distance, 0.05) * radius;
    const eye = [tg[0] + d * t[0], tg[1] + d * t[1], tg[2] + d * t[2]];
    const view = [r[0], u[0], t[0], 0, r[1], u[1], t[1], 0, r[2], u[2], t[2], 0, -dot3(r, eye), -dot3(u, eye), -dot3(t, eye), 1];
    const near = Math.max(d - 2 * radius, d * 0.01), far = d + 2 * radius;
    const f = 1 / Math.tan(this.fov * Math.PI / 360);
    const a = Math.max(aspect, 1e-3);
    const proj = [f / a, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) / (near - far), -1, 0, 0, 2 * far * near / (near - far), 0];
    return { vp: mul4(proj, view), eye: eye, toward: t };
  };
  Camera.prototype.fit = function (lo, hi, aspect) {
    const b = this.basis(), t = b[0], r = b[1], u = b[2];
    const c = [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2];
    const radius = 0.5 * Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
    if (!(radius > 0)) return;
    const tv = Math.tan(this.fov * Math.PI / 360), th = tv * Math.max(aspect, 1e-3);
    let need = 0;
    for (let i = 0; i < 8; i++) {
      const p = [i & 1 ? hi[0] : lo[0], i & 2 ? hi[1] : lo[1], i & 4 ? hi[2] : lo[2]];
      const dd = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
      need = Math.max(need, Math.abs(dot3(dd, r)) / th + dot3(dd, t), Math.abs(dot3(dd, u)) / tv + dot3(dd, t));
    }
    this.distance = Math.min(Math.max(need * 1.08 / radius, 0.3), 50);
    this.pan = [0, 0];
  };
  const PRESETS = { iso: [-35, 28], front: [0, 0], back: [180, 0], right: [90, 0], left: [-90, 0], top: [0, 89], bottom: [0, -89] };

  function mul4(a, b) { // column-major a * b
    const o = new Float32Array(16);
    for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) { let s = 0; for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k]; o[c * 4 + r] = s; }
    return o;
  }

  // ---------------------------------------------------------------------------------------------
  // Shaders (ported from view.wgsl; WGSL's world is the same Y-up frame)

  const VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 p;
layout(location=1) in vec3 n;
layout(location=2) in vec4 c;
layout(location=3) in vec4 f;
uniform mat4 u_vp;
uniform float u_line;
uniform uvec4 u_hl[2];
out vec3 v_c; out vec3 v_n; out vec3 v_wp; out vec3 v_bc;
flat out vec4 v_f; flat out uint v_hi;
void main() {
  int corner = gl_VertexID % 3;
  v_bc = vec3(corner == 0 ? 1.0 : 0.0, corner == 1 ? 1.0 : 0.0, corner == 2 ? 1.0 : 0.0);
  gl_Position = u_vp * vec4(p, 1.0);
  uint mesh = uint(round(f.w * 255.0));
  v_hi = 0u;
  if (mesh > 0u) { uint k = mesh - 1u; v_hi = (u_hl[k / 128u][(k / 32u) % 4u] >> (k % 32u)) & 1u; }
  if (u_line > 0.5) gl_Position.z -= 0.0008 * gl_Position.w;
  v_c = c.rgb; v_n = n; v_wp = p; v_f = f;
}`;

  const FS = `#version 300 es
precision highp float;
uniform vec3 u_back; uniform vec3 u_eye; uniform vec3 u_sky;
uniform float u_holo; uniform float u_analysis;
in vec3 v_c; in vec3 v_n; in vec3 v_wp; in vec3 v_bc;
flat in vec4 v_f; flat in uint v_hi;
out vec4 o;
vec3 dec(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c)); }
vec3 enc(vec3 c) { vec3 l = clamp(c, 0.0, 1.0); return mix(l * 12.92, 1.055 * pow(l, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), l)); }
vec3 sky_lit(vec3 base, vec3 n, float diff, float fill) {
  float up = dot(n, normalize(u_sky)) * 0.5 + 0.5;
  float sky = mix(0.18, 0.42, up);
  float fresnel = 0.04 + 0.2 * pow(1.0 - fill, 5.0);
  vec3 albedo = dec(base);
  vec3 light = albedo * (0.41 * diff + (0.66 * sky + 0.2 * fill)) + vec3(fresnel * sky);
  return enc(light);
}
vec3 studio(vec3 d) {
  vec3 c = mix(vec3(0.32, 0.34, 0.38), vec3(0.80, 0.86, 0.95), smoothstep(-0.05, 0.6, d.y));
  c += vec3(0.6) * exp(-abs(d.y) * 40.0);
  float side = atan(d.z, d.x);
  c += vec3(0.9) * smoothstep(0.92, 0.98, cos(side * 2.0)) * smoothstep(0.1, 0.3, d.y) * smoothstep(0.8, 0.6, d.y);
  if (d.y < -0.02) {
    c = mix(vec3(0.66, 0.67, 0.70), vec3(0.46, 0.46, 0.48), clamp(-d.y * 1.6, 0.0, 1.0));
    c += vec3(0.35) * smoothstep(0.95, 0.99, cos(side * 3.0));
  }
  return dec(min(c, vec3(1.0))) * (1.0 + 0.8 * max(max(c.r, c.g), c.b) - 0.8);
}
vec3 studio_blurred(vec3 r, float spread) {
  vec3 axis = abs(r.y) > 0.9 ? vec3(1.0, 0.0, 0.0) : vec3(0.0, 1.0, 0.0);
  vec3 t = normalize(cross(axis, r));
  vec3 b = cross(r, t);
  vec3 acc = studio(r) * 2.0; float w = 2.0;
  for (int k = 0; k < 12; k++) {
    float fk = float(k);
    float ring = k >= 6 ? 1.0 : 0.5;
    float a = fk * 1.0471976 + ring * 0.5236;
    vec3 d = normalize(r + (t * cos(a) + b * sin(a)) * tan(min(spread * ring, 1.3)));
    acc += studio(d); w += 1.0;
  }
  return acc / w;
}
vec3 pbr_neutral(vec3 light) {
  float sc = 0.8 - 0.04; float des = 0.15;
  float x = min(light.r, min(light.g, light.b));
  float off = x < 0.08 ? x - 6.25 * x * x : 0.04;
  vec3 c = light - off;
  float peak = max(c.r, max(c.g, c.b));
  if (peak < sc) return c;
  float d = 1.0 - sc;
  float np = 1.0 - d * d / (peak + d - sc);
  c *= np / peak;
  float g = 1.0 - 1.0 / (des * (peak - np) + 1.0);
  return mix(c, vec3(np), g);
}
vec3 env_brdf(vec3 f0, float rough, float nv) {
  vec4 c0 = vec4(-1.0, -0.0275, -0.572, 0.022);
  vec4 c1 = vec4(1.0, 0.0425, 1.04, -0.04);
  vec4 r = rough * c0 + c1;
  float a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
  vec2 ab = vec2(-1.04, 1.04) * a004 + r.zw;
  return f0 * ab.x + ab.y;
}
vec3 finished(vec3 n) {
  float metallic = v_f.x;
  float rough = clamp(v_f.y, 0.04, 1.0);
  float a = rough * rough;
  vec3 back = normalize(u_back);
  vec3 v = normalize(u_eye - v_wp);
  float nv = clamp(dot(n, v), 0.0, 1.0);
  vec3 up = normalize(u_sky);
  vec3 front = back - up * dot(back, up);
  if (dot(front, front) < 1e-6) front = vec3(0.0, 0.0, 1.0);
  front = normalize(front);
  vec3 side = cross(up, front);
  vec3 r = normalize(mix(reflect(-v, n), n, a * a));
  vec3 rl = vec3(dot(r, side), dot(r, up), dot(r, front));
  vec3 nl = vec3(dot(n, side), dot(n, up), dot(n, front));
  vec3 spec = studio_blurred(rl, rough * 0.9);
  vec3 albedo = dec(v_c);
  vec3 irr = mix(vec3(0.30), vec3(0.95, 0.97, 1.0), smoothstep(-0.7, 0.9, nl.y));
  vec3 diffuse = irr * albedo;
  vec3 fd = env_brdf(vec3(0.04), rough, nv);
  vec3 diel = diffuse * (vec3(1.0) - fd) + spec * fd;
  vec3 metal = spec * env_brdf(albedo, rough, nv);
  return max(pbr_neutral(mix(diel, metal, metallic) * 1.3), vec3(0.0));
}
vec4 hologram(float ndv, float edge, float few, float fw) {
  vec3 glass = dec(vec3(0.208, 0.369, 0.416));
  vec3 glow = dec(vec3(0.310, 0.847, 1.0));
  vec3 core = dec(vec3(0.784, 0.969, 1.0));
  vec3 hot = dec(vec3(1.0, 0.624, 0.263));
  if (v_f.w < 0.5 / 255.0) { return vec4(v_hi == 1u ? hot : core * 0.85, 1.0); }
  float k = 1.0 - clamp(abs(ndv), 0.0, 1.0);
  float turning = smoothstep(0.0, 0.03, fw);
  float rim = pow(k, 2.2) * mix(0.12, 1.0, turning);
  float wire = (1.0 - smoothstep(0.0, max(few, 1e-5) * 1.3, edge)) * turning;
  vec3 c = glass * 0.10 + glow * (rim * 0.50 + wire * 0.16) + core * pow(k, 9.0) * 0.45 * turning;
  if (v_hi == 1u) c = c * 0.35 + hot * (0.10 + rim * 0.70 + wire * 0.25);
  return vec4(c, 1.0);
}
void main() {
  float ln = length(v_n);
  vec3 nn = v_n / max(ln, 1e-6);
  vec3 v0 = normalize(u_back);
  float ndv = dot(nn, v0);
  float fw = fwidth(ndv);
  float edge = min(min(v_bc.x, v_bc.y), v_bc.z);
  float few = fwidth(edge);
  if (u_holo > 0.5 && u_analysis < 0.5) { o = hologram(ndv, edge, few, fw); return; }
  if (v_f.w < 0.5 / 255.0) { o = vec4(dec(v_c), 1.0); return; }
  vec3 n = nn;
  if (dot(n, v0) < 0.0) n = -n;
  vec3 c;
  if (u_analysis > 0.5) {
    c = dec(v_c * (0.62 + 0.38 * max(dot(n, v0), 0.0)));
  } else if (v_f.z > 0.5) {
    c = finished(n);
  } else {
    vec3 key = normalize(v0 * 0.8 + vec3(-0.3, 0.6, -0.2));
    float diff = max(dot(n, key), 0.0);
    float fill = max(dot(n, v0), 0.0);
    vec3 h = normalize(key + v0);
    float spec = pow(max(dot(n, h), 0.0), 40.0) * 0.25;
    c = dec(min(sky_lit(v_c, n, diff, fill) + vec3(spec), vec3(1.0)));
  }
  if (ln > 0.5 && fw > 1e-6) {
    float a = 1.0 - smoothstep(fw * 0.8, fw * 2.0, abs(ndv));
    c = mix(c, dec(vec3(0.07, 0.08, 0.10)), a);
  }
  if (v_hi == 1u) c = mix(c, vec3(0.05, 0.32, 0.95) * (0.35 + 0.65 * max(dot(n, v0), 0.0)), 0.55);
  o = vec4(c, 1.0);
}`;

  const VS_FULL = `#version 300 es
precision highp float;
out vec2 v_uv;
void main() {
  float x = float((gl_VertexID << 1) & 2);
  float y = float(gl_VertexID & 2);
  v_uv = vec2(x, y);
  gl_Position = vec4(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}`;

  // The backdrop: flat at the top, darker toward the bottom; the hologram's faint screen grid and vignette.
  const FS_BG = `#version 300 es
precision highp float;
uniform vec3 u_top; uniform vec3 u_bot; uniform float u_holo; uniform float u_px; uniform vec2 u_size;
in vec2 v_uv; out vec4 o;
void main() {
  vec3 c = mix(u_top, u_bot, smoothstep(0.0, 1.0, v_uv.y));
  if (u_holo > 0.5) {
    vec2 frag = vec2(gl_FragCoord.x, u_size.y - gl_FragCoord.y);
    float cell = 48.0 * u_px;
    vec2 g = abs(fract(frag / cell) - 0.5) * cell;
    float line = 1.0 - smoothstep(0.0, u_px, min(g.x, g.y));
    float d = length(v_uv - vec2(0.5, 0.45));
    vec3 glow = vec3(0.0794, 0.6939, 1.0);
    c = c * (1.0 - 0.55 * smoothstep(0.35, 0.85, d)) + glow * line * 0.018;
  }
  o = vec4(c, 1.0);
}`;

  // The last pass: the supersampled frame down to the canvas; the hologram's bloom and scanlines;
  // sRGB encoding (the canvas is not an sRGB target).
  const FS_POST = `#version 300 es
precision highp float;
uniform sampler2D u_src; uniform float u_holo; uniform vec2 u_texel; uniform float u_px;
in vec2 v_uv; out vec4 o;
vec3 enc(vec3 c) { vec3 l = clamp(c, 0.0, 1.0); return mix(l * 12.92, 1.055 * pow(l, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), l)); }
void main() {
  vec2 uv = vec2(v_uv.x, 1.0 - v_uv.y);
  vec3 c = texture(u_src, uv).rgb;
  if (u_holo > 0.5) {
    vec3 bloom = vec3(0.0); float w = 0.0;
    for (int ring = 1; ring <= 3; ring++) {
      for (int k = 0; k < 8; k++) {
        float a = float(k) * 0.7853982 + float(ring) * 0.39;
        vec2 off = vec2(cos(a), sin(a)) * float(ring) * 3.0 * u_px;
        vec3 s = texture(u_src, uv + off * u_texel).rgb;
        float wt = 1.0 / float(ring);
        bloom += max(s - vec3(0.12), vec3(0.0)) * wt; w += wt;
      }
    }
    c = c + bloom / w * 1.6;
    c *= 0.93 + 0.07 * step(0.5, fract(gl_FragCoord.y / (3.0 * max(u_px, 1.0))));
  }
  o = vec4(enc(c), 1.0);
}`;

  function compile(gl, vs, fs) {
    function sh(type, src) {
      const s = gl.createShader(type);
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error('shader: ' + gl.getShaderInfoLog(s));
      return s;
    }
    const p = gl.createProgram();
    gl.attachShader(p, sh(gl.VERTEX_SHADER, vs));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error('program: ' + gl.getProgramInfoLog(p));
    const u = {};
    const n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS);
    for (let i = 0; i < n; i++) { const info = gl.getActiveUniform(p, i); const name = info.name.replace(/\[0\]$/, ''); u[name] = gl.getUniformLocation(p, info.name); }
    return { p: p, u: u };
  }

  function srgbToLin(c) { const s = c / 255; return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4); }

  // ---------------------------------------------------------------------------------------------

  function Viewer(canvas, opts) {
    opts = opts || {};
    this.canvas = canvas;
    this.cam = new Camera();
    this.style = opts.style || 'hologram';
    this.spin = opts.spin !== false;
    this.scene = null;
    this.gpu = null;
    this.hlMask = new Uint32Array(8);
    this.dirty = true;
    this.onChange = opts.onChange || function () {};
    const gl = canvas.getContext('webgl2', { antialias: false, alpha: false, depth: true, premultipliedAlpha: false, preserveDrawingBuffer: !!opts.preserve, powerPreference: 'high-performance' });
    if (!gl) throw new Error('this browser has no WebGL2: the 3D view cannot be drawn');
    this.gl = gl;
    this.float = !!gl.getExtension('EXT_color_buffer_float');
    this.prog = compile(gl, VS, FS);
    this.bg = compile(gl, VS_FULL, FS_BG);
    this.post = compile(gl, VS_FULL, FS_POST);
    this.empty = gl.createVertexArray();
    this.target = null;
    this.bindInput();
    const self = this;
    let last = performance.now();
    function frame(now) {
      const dt = Math.min((now - last) / 1000, 0.1);
      last = now;
      if (self.spin && self.scene && self.visible !== false) { self.cam.azimuth += 7 * dt; self.dirty = true; }
      if (self.dirty) { self.dirty = false; try { self.draw(); } catch (e) { self.error = e; if (opts.onError) opts.onError(e); } }
      self.raf = requestAnimationFrame(frame);
    }
    this.raf = requestAnimationFrame(frame);
    if (window.ResizeObserver) { this.ro = new ResizeObserver(function () { self.dirty = true; }); this.ro.observe(canvas); }
    if (window.IntersectionObserver) { this.io = new IntersectionObserver(function (es) { self.visible = es[0].isIntersecting; }); this.io.observe(canvas); }
  }

  Viewer.prototype.setScene = function (scene) {
    const gl = this.gl;
    if (this.gpu) { gl.deleteBuffer(this.gpu.tb); gl.deleteBuffer(this.gpu.lb); gl.deleteVertexArray(this.gpu.tv); gl.deleteVertexArray(this.gpu.lv); }
    this.scene = scene;
    // Faces as a triangle list without sharing (the corner is the vertex number mod 3, for the
    // hologram's wireframe), 32 bytes a vertex: position, normal, sRGB colour, finish.
    let nt = 0; scene.meshes.forEach(function (m) { nt += m.idx.length; });
    let nl = 0; scene.lines.forEach(function (l) { nl += Math.floor(l.pos.length / 6) * 2; });
    const tbuf = new ArrayBuffer(nt * 32), tf = new Float32Array(tbuf), tu = new Uint8Array(tbuf);
    let v = 0;
    scene.meshes.forEach(function (m, k) {
      const number = (k % 255) + 1;
      const fin = m.finish ? [Math.round(Math.min(Math.max(m.finish[0], 0), 1) * 255), Math.round(Math.min(Math.max(m.finish[1], 0), 1) * 255), 255, number] : [0, 0, 0, number];
      for (let i = 0; i < m.idx.length; i++) {
        const j = m.idx[i];
        const o = v * 8;
        tf[o] = m.pos[j * 3]; tf[o + 1] = m.pos[j * 3 + 1]; tf[o + 2] = m.pos[j * 3 + 2];
        if (m.nrm) { tf[o + 3] = m.nrm[j * 3]; tf[o + 4] = m.nrm[j * 3 + 1]; tf[o + 5] = m.nrm[j * 3 + 2]; } else { tf[o + 5] = 1; }
        const b = o * 4 + 24;
        if (m.col) { tu[b] = m.col[j * 3]; tu[b + 1] = m.col[j * 3 + 1]; tu[b + 2] = m.col[j * 3 + 2]; } else { tu[b] = tu[b + 1] = tu[b + 2] = 200; }
        tu[b + 3] = 255;
        tu[b + 4] = fin[0]; tu[b + 5] = fin[1]; tu[b + 6] = fin[2]; tu[b + 7] = fin[3];
        v++;
      }
    });
    const lbuf = new ArrayBuffer(Math.max(nl, 1) * 32), lf = new Float32Array(lbuf), lu = new Uint8Array(lbuf);
    v = 0;
    scene.lines.forEach(function (l) {
      const segs = Math.floor(l.pos.length / 6) * 2;
      for (let i = 0; i < segs; i++) {
        const o = v * 8;
        lf[o] = l.pos[i * 3]; lf[o + 1] = l.pos[i * 3 + 1]; lf[o + 2] = l.pos[i * 3 + 2];
        const b = o * 4 + 24;
        lu[b] = l.color[0]; lu[b + 1] = l.color[1]; lu[b + 2] = l.color[2]; lu[b + 3] = 255;
        v++;
      }
    });
    function vao(data) {
      const vb = gl.createBuffer(), va = gl.createVertexArray();
      gl.bindVertexArray(va);
      gl.bindBuffer(gl.ARRAY_BUFFER, vb);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 32, 0);
      gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 32, 12);
      gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 4, gl.UNSIGNED_BYTE, true, 32, 24);
      gl.enableVertexAttribArray(3); gl.vertexAttribPointer(3, 4, gl.UNSIGNED_BYTE, true, 32, 28);
      gl.bindVertexArray(null);
      return [vb, va];
    }
    const t = vao(tbuf), l = vao(lbuf);
    this.gpu = { tb: t[0], tv: t[1], tn: nt, lb: l[0], lv: l[1], ln: nl };
    const c = [(scene.lo[0] + scene.hi[0]) / 2, (scene.lo[1] + scene.hi[1]) / 2, (scene.lo[2] + scene.hi[2]) / 2];
    this.center = c;
    this.radius = Math.max(0.5 * Math.hypot(scene.hi[0] - scene.lo[0], scene.hi[1] - scene.lo[1], scene.hi[2] - scene.lo[2]), 1e-6);
    this.hlMask.fill(0);
    this.view('iso');
  };

  Viewer.prototype.size = function () {
    const r = this.canvas.getBoundingClientRect();
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    return [Math.max(1, Math.round(r.width * dpr)), Math.max(1, Math.round(r.height * dpr)), dpr];
  };

  Viewer.prototype.view = function (name) {
    const p = PRESETS[name] || PRESETS.iso;
    this.cam.azimuth = p[0]; this.cam.elevation = p[1];
    const s = this.size();
    if (this.scene) this.cam.fit(this.scene.lo, this.scene.hi, s[0] / s[1]);
    this.dirty = true;
  };
  Viewer.prototype.setStyle = function (s) { this.style = s; this.dirty = true; };
  Viewer.prototype.setSpin = function (on) { this.spin = on; this.onChange(); };
  Viewer.prototype.effectiveStyle = function () { return this.scene && this.scene.legend ? 'studio' : this.style; };
  /** Light up the meshes whose names start with `prefix` (a table row's name), or none. */
  Viewer.prototype.highlight = function (prefix) {
    this.hlMask.fill(0);
    if (this.scene && prefix) {
      const want = String(prefix).toLowerCase().replace(/\s+/g, '_');
      this.scene.meshes.forEach(function (m, k) {
        if (k < 255 && m.name.toLowerCase().indexOf(want) === 0) this.hlMask[Math.floor(k / 32)] |= 1 << (k % 32);
      }, this);
    }
    this.dirty = true;
  };

  Viewer.prototype.ensureTarget = function (w, h) {
    const gl = this.gl;
    if (this.target && this.target.w === w && this.target.h === h) return this.target;
    if (this.target) { gl.deleteTexture(this.target.tex); gl.deleteRenderbuffer(this.target.depth); gl.deleteFramebuffer(this.target.fb); }
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    if (this.float) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, w, h, 0, gl.RGBA, gl.HALF_FLOAT, null);
    else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    const depth = gl.createRenderbuffer();
    gl.bindRenderbuffer(gl.RENDERBUFFER, depth);
    gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, w, h);
    const fb = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, depth);
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE && this.float) {
      this.float = false;
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      this.target = null;
      return this.ensureTarget(w, h);
    }
    this.target = { w: w, h: h, tex: tex, depth: depth, fb: fb };
    return this.target;
  };

  Viewer.prototype.draw = function () {
    const gl = this.gl;
    const s = this.size();
    const cw = s[0], ch = s[1], dpr = s[2];
    if (this.canvas.width !== cw || this.canvas.height !== ch) { this.canvas.width = cw; this.canvas.height = ch; }
    // Supersample a low-density screen (no MSAA into a float target in WebGL2).
    const ss = dpr < 1.5 ? 2 : 1;
    const max = Math.min(gl.getParameter(gl.MAX_TEXTURE_SIZE), 4096);
    const k = Math.min(ss, max / cw, max / ch);
    const w = Math.max(1, Math.floor(cw * k)), h = Math.max(1, Math.floor(ch * k));
    const t = this.ensureTarget(w, h);
    const holo = this.effectiveStyle() === 'hologram';
    const analysis = !!(this.scene && this.scene.legend);
    gl.bindFramebuffer(gl.FRAMEBUFFER, t.fb);
    gl.viewport(0, 0, w, h);
    gl.disable(gl.DEPTH_TEST); gl.disable(gl.BLEND);
    gl.depthMask(true);
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    // Backdrop.
    const top = holo ? [7, 19, 24].map(srgbToLin) : [238, 239, 236].map(srgbToLin);
    const bot = holo ? [2, 6, 8].map(srgbToLin) : [top[0] * 0.80, top[1] * 0.81, top[2] * 0.84];
    gl.useProgram(this.bg.p);
    gl.uniform3fv(this.bg.u.u_top, top); gl.uniform3fv(this.bg.u.u_bot, bot);
    gl.uniform1f(this.bg.u.u_holo, holo ? 1 : 0); gl.uniform1f(this.bg.u.u_px, k * dpr * 0.5); gl.uniform2f(this.bg.u.u_size, w, h);
    gl.bindVertexArray(this.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    if (this.scene && this.gpu) {
      const fr = this.cam.frame(this.center, this.radius, cw / ch);
      const P = this.prog;
      gl.useProgram(P.p);
      gl.uniformMatrix4fv(P.u.u_vp, false, fr.vp);
      gl.uniform3fv(P.u.u_back, fr.toward); gl.uniform3fv(P.u.u_eye, fr.eye); gl.uniform3f(P.u.u_sky, 0, 1, 0);
      gl.uniform1f(P.u.u_holo, holo ? 1 : 0); gl.uniform1f(P.u.u_analysis, analysis ? 1 : 0);
      gl.uniform4uiv(P.u.u_hl, this.hlMask);
      if (holo) {
        // Additive, no depth: x-ray glass.
        gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE); gl.disable(gl.DEPTH_TEST);
      } else {
        gl.disable(gl.BLEND); gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL);
      }
      if (this.gpu.tn) { gl.uniform1f(P.u.u_line, 0); gl.bindVertexArray(this.gpu.tv); gl.drawArrays(gl.TRIANGLES, 0, this.gpu.tn); }
      if (this.gpu.ln) { gl.uniform1f(P.u.u_line, 1); gl.bindVertexArray(this.gpu.lv); gl.drawArrays(gl.LINES, 0, this.gpu.ln); }
      gl.disable(gl.BLEND); gl.disable(gl.DEPTH_TEST);
    }
    // Post, into the canvas.
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, cw, ch);
    gl.useProgram(this.post.p);
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, t.tex);
    gl.uniform1i(this.post.u.u_src, 0);
    gl.uniform1f(this.post.u.u_holo, holo ? 1 : 0);
    gl.uniform2f(this.post.u.u_texel, 1 / w, 1 / h);
    gl.uniform1f(this.post.u.u_px, k * dpr * 0.5);
    gl.bindVertexArray(this.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.bindVertexArray(null);
    this.frames = (this.frames || 0) + 1;
  };

  Viewer.prototype.bindInput = function () {
    const self = this, c = this.canvas;
    const pts = new Map();
    let lastPinch = 0, lastMid = null;
    c.addEventListener('contextmenu', function (e) { e.preventDefault(); });
    c.addEventListener('pointerdown', function (e) {
      c.setPointerCapture(e.pointerId);
      pts.set(e.pointerId, { x: e.clientX, y: e.clientY, b: e.button, shift: e.shiftKey });
      if (self.spin) self.setSpin(false);
      lastPinch = 0; lastMid = null;
    });
    function up(e) { pts.delete(e.pointerId); lastPinch = 0; lastMid = null; }
    c.addEventListener('pointerup', up);
    c.addEventListener('pointercancel', up);
    c.addEventListener('pointermove', function (e) {
      const p = pts.get(e.pointerId);
      if (!p) return;
      const dx = e.clientX - p.x, dy = e.clientY - p.y;
      p.x = e.clientX; p.y = e.clientY;
      const h = c.getBoundingClientRect().height;
      if (pts.size >= 2) {
        const a = Array.from(pts.values());
        const d = Math.hypot(a[0].x - a[1].x, a[0].y - a[1].y);
        const mid = [(a[0].x + a[1].x) / 2, (a[0].y + a[1].y) / 2];
        if (lastPinch > 0 && d > 0) self.cam.distance = Math.min(Math.max(self.cam.distance * lastPinch / d, 0.3), 50);
        if (lastMid) { const s = self.cam.distance * 0.75 / Math.max(h, 1); self.cam.pan[0] -= (mid[0] - lastMid[0]) * s; self.cam.pan[1] += (mid[1] - lastMid[1]) * s; }
        lastPinch = d; lastMid = mid;
      } else if (p.b === 2 || p.b === 1 || p.shift || e.shiftKey) {
        const s = self.cam.distance * 0.75 / Math.max(h, 1);
        self.cam.pan[0] -= dx * s; self.cam.pan[1] += dy * s;
      } else {
        self.cam.azimuth -= dx * 0.4;
        self.cam.elevation = Math.min(Math.max(self.cam.elevation + dy * 0.4, -89), 89);
      }
      self.dirty = true;
    });
    c.addEventListener('wheel', function (e) {
      e.preventDefault();
      self.cam.distance = Math.min(Math.max(self.cam.distance * Math.exp(e.deltaY * (e.deltaMode ? 0.05 : 0.0015)), 0.3), 50);
      if (self.spin) self.setSpin(false);
      self.dirty = true;
    }, { passive: false });
    c.addEventListener('dblclick', function () { self.view('iso'); });
  };

  /** Bytes of a scene embedded in the page (`<script class="bench-scene">`, deflated, base64). */
  function sceneBytes(hash) {
    const el = document.querySelector('script.bench-scene[data-hash="' + hash + '"]');
    if (!el) return Promise.reject(new Error('this scene was left out of the page to keep it small'));
    const b64 = el.textContent.trim();
    const bin = atob(b64);
    const u = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i);
    if (typeof DecompressionStream === 'undefined') return Promise.reject(new Error('this browser cannot unpack the scene (no DecompressionStream)'));
    const stream = new Blob([u]).stream().pipeThrough(new DecompressionStream('deflate'));
    return new Response(stream).arrayBuffer();
  }

  window.BenchViewer = { Viewer: Viewer, parseGLB: parseGLB, bandColor: bandColor, sceneBytes: sceneBytes };
})();
