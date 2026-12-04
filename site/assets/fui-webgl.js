// BENCH // Territory Studio FUI — Full-Viewport WebGL2 Volumetric Optical-Bokeh 3D Engine
// 11 drastically distinct 3D mathematical & scientific worlds, 60fps additive optical bloom,
// real depth-of-field bokeh, zero external CDN dependencies.
(function () {
  var VS = `#version 300 es
  precision highp float;
  layout(location=0) in vec3 aPos;
  layout(location=1) in vec3 aCol;
  layout(location=2) in float aSize;
  layout(location=3) in float aPhase;
  uniform float uTime;
  uniform vec2 uRes;
  uniform vec2 uMouse;
  uniform float uPulse;
  uniform float uSceneMode;
  out vec3 vCol;
  out float vBokeh;
  out float vAlpha;

  mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }

  void main() {
    vec3 p = aPos;

    if (uSceneMode > 2.5 && uSceneMode < 3.5) {
      // Mode 3: 3D Dual-Source Wave Interference Surface (how.html)
      float d1 = length(p.xz - vec2(-0.65, -0.35));
      float d2 = length(p.xz - vec2(0.65, 0.35));
      float h = sin(d1 * 7.5 - uTime * 2.4) * 0.22 + sin(d2 * 7.5 - uTime * 2.1) * 0.22;
      p.y += h;
      p.yz = rot(0.58 + uMouse.y * 0.25) * p.yz;
      p.xz = rot(uTime * 0.08 + uMouse.x * 0.35) * p.xz;
      vec3 cLow = vec3(0.14, 0.78, 0.98);
      vec3 cHi  = vec3(1.0, 0.60, 0.24);
      vCol = mix(cLow, cHi, smoothstep(-0.18, 0.32, h));
    } else if (uSceneMode > 3.5 && uSceneMode < 4.5) {
      // Mode 4: 4D Rotating Tesseract / Hypercube projection (write.html)
      float w4 = sin(aPhase) * 0.85;
      float ang4 = uTime * 0.42;
      float nx = p.x * cos(ang4) - w4 * sin(ang4);
      float nw = p.x * sin(ang4) + w4 * cos(ang4);
      float proj4 = 1.9 / (2.7 - nw);
      p = vec3(nx, p.y, p.z) * proj4;
      p.xz = rot(uTime * 0.22 + uMouse.x * 0.5) * p.xz;
      p.yz = rot(0.32 + uMouse.y * 0.4) * p.yz;
      vCol = aCol;
    } else if (uSceneMode > 4.5 && uSceneMode < 5.5) {
      // Mode 5: Spiral Galaxy / Convergence Vortex (catalogue & tournaments)
      float r = length(p.xz);
      p.xz = rot(uTime * (0.28 / (0.35 + r * 0.55)) + uMouse.x * 0.4) * p.xz;
      p.yz = rot(0.72 + uMouse.y * 0.3) * p.yz;
      vCol = aCol;
    } else if (uSceneMode > 0.5 && uSceneMode < 1.5) {
      // Mode 1: Sweeping Crystalline Glass DNA
      p.xy = rot(0.52) * p.xy;
      p.xz = rot(uTime * 0.32 + uMouse.x * 0.5) * p.xz;
      p.yz = rot(uMouse.y * 0.3) * p.yz;
      vCol = aCol;
    } else if (uSceneMode > 1.5 && uSceneMode < 2.5) {
      // Mode 2: Exploded Mechanical Reactor Core
      p.xy = rot(aPhase * 0.05 * sin(uTime * 0.45)) * p.xy;
      p.xz = rot(0.65 + uTime * 0.16 + uMouse.x * 0.45) * p.xz;
      p.yz = rot(-0.32 + uMouse.y * 0.35) * p.yz;
      vCol = aCol;
    } else {
      // Default 3D orbital rotation (Orbital, Torus Knot, Neural, Radar, Spectrum, Lattice)
      float wave = sin(uTime * 1.3 + aPhase) * 0.025;
      p += normalize(p + vec3(0.0001)) * (wave + uPulse * 0.24 * sin(length(p) * 5.0 - uTime * 8.0));
      p.xz = rot(uTime * 0.20 + uMouse.x * 0.55) * p.xz;
      p.yz = rot(0.26 + uMouse.y * 0.38 + sin(uTime * 0.18) * 0.06) * p.yz;
      vCol = aCol;
    }

    float camZ = 3.25;
    float z = camZ - p.z;
    float invZ = 1.0 / max(z, 0.35);
    float aspect = uRes.x / max(uRes.y, 1.0);
    // Responsive framing: bias gently right on wide screens, centered on narrow screens
    float xBias = smoothstep(1.1, 1.65, aspect) * 0.26;
    vec2 ndc = vec2(p.x / aspect + xBias, p.y) * (1.85 * invZ);

    float dof = abs(z - 3.10);
    vBokeh = clamp(dof * 0.68, 0.0, 1.0);
    float shimmer = 0.80 + 0.20 * sin(uTime * 2.4 + aPhase * 2.5);
    vCol = vCol * shimmer;
    vAlpha = clamp(1.05 - vBokeh * 0.52, 0.16, 0.92) * smoothstep(0.35, 1.15, z);

    gl_Position = vec4(ndc, clamp(p.z * 0.15, -0.95, 0.95), 1.0);
    float pxScale = min(uRes.x, uRes.y) / 640.0;
    gl_PointSize = clamp(aSize * (2.5 * invZ) * (1.0 + vBokeh * 2.5) * pxScale, 1.5, 44.0);
  }`;

  var FS = `#version 300 es
  precision highp float;
  in vec3 vCol;
  in float vBokeh;
  in float vAlpha;
  out vec4 fragColor;

  void main() {
    vec2 uv = gl_PointCoord - 0.5;
    float d = length(uv) * 2.0;
    if (d > 1.0) discard;
    float sharpCore = exp(-d * d * 9.5);
    float halo = exp(-d * d * 2.5) * 0.52;
    float bokehDisc = smoothstep(1.0, 0.55, d) * (0.40 + 0.30 * smoothstep(0.42, 0.85, d));
    float intensity = mix(sharpCore + halo, bokehDisc * 0.62, vBokeh);
    vec3 col = vCol + vec3(0.45, 0.75, 0.9) * sharpCore * (1.0 - vBokeh) * 0.55;
    fragColor = vec4(col * intensity * vAlpha, intensity * vAlpha);
  }`;

  function compile(gl, type, src) {
    var s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    return gl.getShaderParameter(s, gl.COMPILE_STATUS) ? s : null;
  }

  function buildGeometry(scene) {
    var pos = [], col = [], size = [], phase = [];
    var CYAN = [0.22, 0.91, 1.0];
    var ICE = [0.72, 0.97, 1.0];
    var AMBER = [1.0, 0.60, 0.24];
    var DEEP = [0.07, 0.44, 0.72];

    function push(x, y, z, c, s, ph) {
      pos.push(x, y, z);
      col.push(c[0], c[1], c[2]);
      size.push(s);
      phase.push(ph !== undefined ? ph : Math.random() * 6.283);
    }

    // Subtle deep-space bokeh stardust
    for (var d = 0; d < 360; d++) {
      var a = Math.random() * 6.283, r = 1.0 + Math.random() * 2.6;
      push(Math.cos(a) * r, (Math.random() - 0.5) * 2.8, (Math.random() - 0.5) * 2.6, d % 6 === 0 ? AMBER : DEEP, 2.0 + Math.random() * 5.2);
    }

    var mode = 0.0;

    if (scene === "dna" || scene === "helix" || scene === "structural-biology" || scene === "genomics") {
      // 1. Crystalline Glass DNA Double Helix
      mode = 1.0;
      for (var i = 0; i < 3200; i++) {
        var u = (i / 3200) * 2.0 - 1.0;
        var y = u * 2.15;
        var strand = i % 2;
        var ang = u * 11.0 + strand * Math.PI;
        var rad = 0.50 + (Math.random() - 0.5) * 0.09;
        var c = (Math.random() < 0.11) ? AMBER : (strand === 0 ? CYAN : ICE);
        push(Math.cos(ang) * rad, y + (Math.random() - 0.5) * 0.04, Math.sin(ang) * rad, c, 2.4 + Math.random() * 2.8, ang);
      }
      for (var b = 0; b < 40; b++) {
        var bu = (b / 39) * 2.0 - 1.0, by = bu * 2.05, ba = bu * 11.0;
        for (var k = 0; k < 22; k++) {
          var t = (k / 21) * 2.0 - 1.0;
          push(Math.cos(ba) * 0.49 * t, by, Math.sin(ba) * 0.49 * t, Math.abs(t) > 0.82 ? AMBER : CYAN, Math.abs(t) > 0.85 ? 4.2 : 1.9, ba);
        }
      }
    } else if (scene === "reactor" || scene === "mechanics") {
      // 2. Exploded 7-Ring Mechanical Turbine / Reactor Core
      mode = 2.0;
      var ringZ = [-1.25, -0.84, -0.44, 0.0, 0.44, 0.84, 1.25];
      var ringR = [0.44, 0.72, 0.98, 0.58, 0.98, 0.72, 0.44];
      for (var r = 0; r < ringZ.length; r++) {
        var cnt = r === 3 ? 950 : 540;
        for (var i = 0; i < cnt; i++) {
          var a = (i / cnt) * 6.283;
          var tooth = (i % 16 < 3) ? 0.07 : 0.0;
          var rad = ringR[r] + tooth + (Math.random() - 0.5) * 0.04;
          var isCore = (r === 3 || (r === 2 && i % 6 === 0) || (r === 4 && i % 6 === 0));
          push(Math.cos(a) * rad, Math.sin(a) * rad, ringZ[r] + (Math.random() - 0.5) * 0.05, isCore ? AMBER : (i % 5 === 0 ? ICE : CYAN), isCore ? 3.2 : 2.1, a + r);
        }
      }
      for (var s = 0; s < 600; s++) {
        var sz = (Math.random() - 0.5) * 2.6, sa = Math.random() * 6.283, sr = Math.random() * 0.14;
        push(Math.cos(sa) * sr, Math.sin(sa) * sr, sz, AMBER, 3.0 + Math.random() * 2.2);
      }
    } else if (scene === "wavefield") {
      // 3. 3D Dual-Source Quantum / Acoustic Interference Ripple Grid (how.html)
      mode = 3.0;
      var G = 64;
      for (var gx = 0; gx < G; gx++) {
        for (var gz = 0; gz < G; gz++) {
          var x = ((gx / (G - 1)) - 0.5) * 3.1;
          var z = ((gz / (G - 1)) - 0.5) * 3.1;
          push(x, -0.15, z, CYAN, 2.2, (gx + gz) * 0.1);
        }
      }
    } else if (scene === "tesseract") {
      // 4. 4D Rotating Hypercube / Tesseract Lattice (write.html)
      mode = 4.0;
      var verts = [];
      for (var i = 0; i < 16; i++) {
        verts.push([(i & 1) ? 0.85 : -0.85, (i & 2) ? 0.85 : -0.85, (i & 4) ? 0.85 : -0.85, (i & 8) ? 1.57 : -1.57]);
      }
      for (var a = 0; a < 16; a++) {
        push(verts[a][0], verts[a][1], verts[a][2], AMBER, 6.5, verts[a][3]);
        for (var b = a + 1; b < 16; b++) {
          var diff = a ^ b;
          if (diff && (diff & (diff - 1)) === 0) {
            for (var k = 0; k < 110; k++) {
              var t = k / 109;
              var x = verts[a][0] * (1 - t) + verts[b][0] * t;
              var y = verts[a][1] * (1 - t) + verts[b][1] * t;
              var z = verts[a][2] * (1 - t) + verts[b][2] * t;
              var ph = verts[a][3] * (1 - t) + verts[b][3] * t;
              push(x, y, z, (diff === 8) ? AMBER : CYAN, (diff === 8) ? 2.6 : 2.1, ph);
            }
          }
        }
      }
    } else if (scene === "galaxy" || scene === "arena") {
      // 5. 4-Arm Logarithmic Spiral Galaxy / Convergence Vortex (catalogue & tournaments)
      mode = 5.0;
      for (var i = 0; i < 4600; i++) {
        var arm = i % 4;
        var r = Math.pow(Math.random(), 0.72) * 1.95;
        var spin = r * 3.4 + (arm * Math.PI * 0.5);
        var spread = (Math.random() - 0.5) * (0.28 + r * 0.14);
        var x = Math.cos(spin) * r + Math.cos(spin + 1.57) * spread;
        var z = Math.sin(spin) * r + Math.sin(spin + 1.57) * spread;
        var y = (Math.random() - 0.5) * (0.24 * Math.exp(-r * 0.9));
        var isCore = r < 0.42;
        push(x, y, z, isCore ? AMBER : (i % 4 === 0 ? ICE : CYAN), isCore ? 3.8 : 2.1, spin);
      }
    } else if (scene === "constellation" || scene === "forge") {
      // 6. 3D Interlocking Torus Knot (p=3, q=5) — Proposals & Registry Convergence
      mode = 0.0;
      for (var i = 0; i < 4200; i++) {
        var t = (i / 4200) * Math.PI * 2 * 3.0;
        var q = 5.0 / 3.0;
        var r = 0.85 + 0.38 * Math.cos(q * t);
        var x = r * Math.cos(t) + (Math.random() - 0.5) * 0.06;
        var y = 0.38 * Math.sin(q * t) + (Math.random() - 0.5) * 0.06;
        var z = r * Math.sin(t) + (Math.random() - 0.5) * 0.06;
        var hot = Math.sin(t * 5.0) > 0.72;
        push(x, y, z, hot ? AMBER : (i % 3 === 0 ? ICE : CYAN), hot ? 3.5 : 2.1, t);
      }
    } else if (scene === "neural" || scene === "agent") {
      // 7. 3D Layered Neural Cortex & Synaptic Arcs (agents.html & /a/<name>)
      mode = 0.0;
      var hubs = [];
      for (var h = 0; h < 28; h++) {
        var phi = Math.acos(1 - 2 * (h + 0.5) / 28), th = Math.PI * (1 + Math.sqrt(5)) * h;
        var hr = 0.55 + (h % 3) * 0.34;
        var hx = hr * Math.sin(phi) * Math.cos(th), hy = hr * Math.cos(phi), hz = hr * Math.sin(phi) * Math.sin(th);
        hubs.push([hx, hy, hz]);
        for (var s = 0; s < 32; s++) {
          push(hx + (Math.random() - 0.5) * 0.12, hy + (Math.random() - 0.5) * 0.12, hz + (Math.random() - 0.5) * 0.12, h % 3 === 0 ? AMBER : ICE, 3.6);
        }
      }
      // Synaptic firing pathways between hubs
      for (var a = 0; a < hubs.length; a++) {
        for (var b = a + 1; b < hubs.length; b++) {
          var dx = hubs[a][0] - hubs[b][0], dy = hubs[a][1] - hubs[b][1], dz = hubs[a][2] - hubs[b][2];
          if (dx * dx + dy * dy + dz * dz < 0.72) {
            for (var k = 0; k < 28; k++) {
              var t = k / 27;
              push(hubs[a][0] * (1 - t) + hubs[b][0] * t, hubs[a][1] * (1 - t) + hubs[b][1] * t, hubs[a][2] * (1 - t) + hubs[b][2] * t, k % 11 === 0 ? AMBER : CYAN, 1.9, t * 6.28);
            }
          }
        }
      }
    } else if (scene === "radar" || scene === "dynamics-control") {
      // 8. 3D Parabolic Ballistic Dome + Sweeping Polar Radar Grid (/feed & trajectory)
      mode = 0.0;
      for (var ring = 1; ring <= 5; ring++) {
        var rr = ring * 0.34;
        for (var i = 0; i < 240; i++) {
          var a = (i / 240) * 6.283;
          push(Math.cos(a) * rr, -0.52, Math.sin(a) * rr, ring === 5 ? AMBER : CYAN, 1.9, a);
        }
      }
      // 8 high-arching ballistic trajectories soaring over the polar floor
      for (var tr = 0; tr < 8; tr++) {
        var ang = (tr / 8) * 6.283;
        var span = 1.1 + (tr % 3) * 0.28;
        var peak = 0.75 + (tr % 2) * 0.45;
        for (var k = 0; k < 200; k++) {
          var u = k / 199;
          var dist = (u - 0.5) * 2.0 * span;
          var h = Math.sin(u * Math.PI) * peak - 0.52;
          push(Math.cos(ang) * dist, h, Math.sin(ang) * dist, k > 180 ? ICE : AMBER, k > 180 ? 4.4 : 2.2, u * 6.28);
        }
      }
    } else if (scene === "mass-spectrometry" || scene === "spectrum") {
      // 9. 3D Canyon of Towering Mass-Spec Peaks
      mode = 0.0;
      var peaks = [0.45, 0.78, 1.35, 0.58, 1.05, 0.52, 1.24, 0.68, 0.92, 0.48, 1.15, 0.64, 0.88];
      for (var p = 0; p < peaks.length; p++) {
        var px = ((p / (peaks.length - 1)) - 0.5) * 2.6;
        for (var j = 0; j < 280; j++) {
          var py = -0.68 + (j / 280) * peaks[p] * 1.35;
          var isTip = j > 250;
          push(px + (Math.random() - 0.5) * 0.07, py, (Math.random() - 0.5) * 0.35, isTip ? AMBER : CYAN, isTip ? 4.2 : 2.1);
        }
      }
    } else if (scene === "cheminformatics" || scene === "lattice") {
      // 10. 3D Stacked Hexagonal Molecular Lattice & Electron Cloud
      mode = 0.0;
      for (var layer = -1; layer <= 1; layer++) {
        var ly = layer * 0.58;
        for (var v = 0; v < 6; v++) {
          var a1 = (v / 6) * 6.283, a2 = ((v + 1) / 6) * 6.283;
          var rad = layer === 0 ? 0.96 : 0.64;
          for (var k = 0; k < 80; k++) {
            var t = k / 80;
            push((Math.cos(a1) * (1 - t) + Math.cos(a2) * t) * rad, ly + (Math.random() - 0.5) * 0.03, (Math.sin(a1) * (1 - t) + Math.sin(a2) * t) * rad, k < 7 ? AMBER : CYAN, k < 7 ? 4.6 : 2.0);
          }
        }
      }
      for (var e = 0; e < 1200; e++) {
        var ea = Math.random() * 6.283, ep = Math.acos(2 * Math.random() - 1);
        push(Math.sin(ep) * Math.cos(ea) * 1.25, Math.cos(ep) * 1.25, Math.sin(ep) * Math.sin(ea) * 1.25, DEEP, 1.9);
      }
    } else {
      // 11. Volumetric Orbital Telemetry Sphere (bench.ai Home)
      mode = 0.0;
      for (var i = 0; i < 2300; i++) {
        var phi = Math.acos(1 - 2 * (i + 0.5) / 2300), th = Math.PI * (1 + Math.sqrt(5)) * i;
        var patch = Math.sin(phi * 5.0) * Math.cos(th * 4.0);
        var rad = 0.84 + patch * 0.04;
        push(rad * Math.sin(phi) * Math.cos(th), rad * Math.cos(phi), rad * Math.sin(phi) * Math.sin(th), patch > 0.25 ? AMBER : DEEP, patch > 0.25 ? 3.2 : 1.9, th);
      }
      var ringRadii = [1.14, 1.38, 1.62];
      for (var rr = 0; rr < ringRadii.length; rr++) {
        for (var j = 0; j < 680; j++) {
          var a = (j / 680) * 6.283;
          var r = ringRadii[rr] + (j % 24 === 0 ? 0.05 : 0.0);
          var tilt = rr === 1 ? 0.38 : (rr === 2 ? -0.28 : 0.0);
          var z0 = Math.sin(a) * r;
          push(Math.cos(a) * r, z0 * Math.sin(tilt), z0 * Math.cos(tilt), j % 24 === 0 ? ICE : CYAN, j % 24 === 0 ? 3.5 : 1.9, a);
        }
      }
      for (var f = 0; f < 340; f++) {
        var fx = ((f / 339) * 2.0 - 1.0) * 1.95;
        var fall = Math.exp(-fx * fx * 2.1);
        push(fx, (Math.random() - 0.5) * 0.025 * fall, 0.0, ICE, 2.5 + fall * 5.5);
      }
    }

    return {
      pos: new Float32Array(pos), col: new Float32Array(col),
      size: new Float32Array(size), phase: new Float32Array(phase),
      count: pos.length / 3, mode: mode
    };
  }

  function initCanvas(canvas) {
    var gl = canvas.getContext("webgl2", { alpha: true, antialias: true, powerPreference: "high-performance" });
    if (!gl) return false;
    var vs = compile(gl, gl.VERTEX_SHADER, VS);
    var fs = compile(gl, gl.FRAGMENT_SHADER, FS);
    if (!vs || !fs) return false;
    var prog = gl.createProgram();
    gl.attachShader(prog, vs); gl.attachShader(prog, fs); gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) return false;

    var scene = canvas.getAttribute("data-scene") || "orbital";
    var geo = buildGeometry(scene);
    var vao = gl.createVertexArray();
    gl.bindVertexArray(vao);

    function bindBuf(loc, data, comps) {
      var b = gl.createBuffer();
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, comps, gl.FLOAT, false, 0, 0);
    }
    bindBuf(0, geo.pos, 3); bindBuf(1, geo.col, 3); bindBuf(2, geo.size, 1); bindBuf(3, geo.phase, 1);

    var uTime = gl.getUniformLocation(prog, "uTime");
    var uRes = gl.getUniformLocation(prog, "uRes");
    var uMouse = gl.getUniformLocation(prog, "uMouse");
    var uPulse = gl.getUniformLocation(prog, "uPulse");
    var uSceneMode = gl.getUniformLocation(prog, "uSceneMode");

    var mx = 0, my = 0, tmx = 0, tmy = 0, pulse = 0;
    var dpr = Math.min(window.devicePixelRatio || 1, 2);

    function resize() {
      var r = canvas.getBoundingClientRect();
      var w = Math.max(1, Math.floor(r.width * dpr));
      var h = Math.max(1, Math.floor(r.height * dpr));
      if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    }
    resize();
    window.addEventListener("resize", resize);
    window.addEventListener("pointermove", function (e) {
      tmx = (e.clientX / Math.max(window.innerWidth, 1) - 0.5) * 2.0;
      tmy = (e.clientY / Math.max(window.innerHeight, 1) - 0.5) * 2.0;
    });
    window.addEventListener("click", function (e) {
      if (e.target === document.body || e.target.tagName === "SECTION" || e.target.tagName === "CANVAS") pulse = 1.0;
    });

    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
    gl.disable(gl.DEPTH_TEST);

    var reduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    var t0 = performance.now();
    function frame(now) {
      resize();
      var t = (now - t0) * 0.001;
      mx += (tmx - mx) * 0.05; my += (tmy - my) * 0.05; pulse *= 0.92;
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.useProgram(prog);
      gl.bindVertexArray(vao);
      gl.uniform1f(uTime, t);
      gl.uniform2f(uRes, canvas.width, canvas.height);
      gl.uniform2f(uMouse, mx, my);
      gl.uniform1f(uPulse, pulse);
      gl.uniform1f(uSceneMode, geo.mode);
      gl.drawArrays(gl.POINTS, 0, geo.count);
      if (!reduced) requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
    return true;
  }

  window.addEventListener("DOMContentLoaded", function () {
    document.querySelectorAll("canvas.fui-gl").forEach(initCanvas);
  });
})();
