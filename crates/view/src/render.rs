//! The 3D renderer: one code path for headless PNGs (`bench-view render`) and the window's
//! viewport. A scene is drawn into a 4x multisampled colour and depth target of our own, resolved
//! to an sRGB texture; the window then copies that texture into its frame, a headless render reads
//! it back.
//!
//! The look (studio light, metal and roughness, tone mapping, silhouettes, ambient occlusion) is
//! ported from SolidCraft's viewport (`view.wgsl` says what and from where).
//!
//! Provenance: ForgeCraft `crates/ui-egui/src/view3d.rs` @ bd7bfda9 (MIT OR Apache-2.0, our
//! own), ported: the off-screen target, the vertex layout and the face/edge shading idea. The
//! camera here is a perspective orbit, not ForgeCraft's orthographic one.

use bench_scene::Scene;
use wgpu::util::DeviceExt;

/// Bytes per vertex: position (3 × f32), normal (3 × f32), sRGB colour (4 × u8), finish (4 × u8:
/// metallic, roughness, finished 255 or 0, the mesh's number 1-255 (wrapping) or 0 for a line).
const VERTEX: u64 = 32;
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// HDR linear off-screen target for MSAA + resolve before photographic post-processing.
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;
/// The single-sample depth prepass the ambient occlusion reads.
const AO_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const UNIFORM_BYTES: u64 = 320;
/// The occlusion pass's target, before the blur.
const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

const SHADER: &str = include_str!("view.wgsl");

/// How scenes are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// Studio light, materials, occlusion (ported from SolidCraft).
    #[default]
    Studio,
    /// Electric blue-white CAD hologram: additive glass, rim glow, wireframe, bloom. Scenes with
    /// result colours (a legend) keep the studio style: their colour is the data.
    Hologram,
    /// The hologram in the Shrine-gate palette (ink #10121E, wine #2D1827, gate red #7C2D32,
    /// rose #C57B71, blush #E2D3CE). Both hologram styles draw the measuring overlay: a floor grid
    /// with range rings, height contours, the bounding box's corner brackets, a centre reticle and
    /// frame corners. Scenes with result colours keep their colours on the hologram's backdrop.
    Gate,
}

impl Style {
    pub fn parse(s: &str) -> Option<Style> {
        match s {
            "studio" => Some(Style::Studio),
            "hologram" | "holo" => Some(Style::Hologram),
            "gate" | "shrine-gate" | "hologram-gate" => Some(Style::Gate),
            _ => None,
        }
    }

    /// Either hologram palette.
    pub fn is_holo(self) -> bool {
        matches!(self, Style::Hologram | Style::Gate)
    }
}

/// A perspective orbit camera around the scene's centre. Y is up; azimuth turns about Y from +Z
/// towards +X, elevation lifts above the XZ plane (degrees); distance is in scene radii.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub azimuth: f32,
    pub elevation: f32,
    pub distance: f32,
    /// Pan of the target, in scene radii, along the screen's right and up.
    pub pan: [f32; 2],
    pub fov_deg: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { azimuth: -35.0, elevation: 28.0, distance: 3.6, pan: [0.0, 0.0], fov_deg: 35.0 }
    }
}

type M4 = [[f32; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut r = [[0.0; 4]; 4];
    for c in 0..4 {
        for row in 0..4 {
            r[c][row] = (0..4).map(|k| a[k][row] * b[c][k]).sum();
        }
    }
    r
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Camera {
    /// Unit vectors: towards the eye, the screen's right, the screen's up.
    pub fn basis(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let (az, el) = (self.azimuth.to_radians(), self.elevation.clamp(-89.5, 89.5).to_radians());
        let toward = [el.cos() * az.sin(), el.sin(), el.cos() * az.cos()];
        let right = norm3(cross3([0.0, 1.0, 0.0], toward));
        let up = cross3(toward, right);
        (toward, right, up)
    }

    /// The eye's position for a scene of `center` and `radius`.
    pub fn eye(&self, center: [f32; 3], radius: f32) -> [f32; 3] {
        let (t, r, u) = self.basis();
        let radius = radius.max(1e-6);
        let target = [
            center[0] + radius * (self.pan[0] * r[0] + self.pan[1] * u[0]),
            center[1] + radius * (self.pan[0] * r[1] + self.pan[1] * u[1]),
            center[2] + radius * (self.pan[0] * r[2] + self.pan[1] * u[2]),
        ];
        let d = self.distance.max(0.05) * radius;
        [target[0] + d * t[0], target[1] + d * t[1], target[2] + d * t[2]]
    }

    /// Column-major model-view-projection for a scene of `center` and `radius`, at `aspect`.
    pub fn mvp(&self, center: [f32; 3], radius: f32, aspect: f32) -> M4 {
        let (t, r, u) = self.basis();
        let radius = radius.max(1e-6);
        let target = [
            center[0] + radius * (self.pan[0] * r[0] + self.pan[1] * u[0]),
            center[1] + radius * (self.pan[0] * r[1] + self.pan[1] * u[1]),
            center[2] + radius * (self.pan[0] * r[2] + self.pan[1] * u[2]),
        ];
        let d = self.distance.max(0.05) * radius;
        let eye = [target[0] + d * t[0], target[1] + d * t[1], target[2] + d * t[2]];
        let view: M4 = [[r[0], u[0], t[0], 0.0], [r[1], u[1], t[1], 0.0], [r[2], u[2], t[2], 0.0], [-dot3(r, eye), -dot3(u, eye), -dot3(t, eye), 1.0]];
        let near = (d - 2.0 * radius).max(d * 0.01);
        let far = d + 2.0 * radius;
        let f = 1.0 / (self.fov_deg.to_radians() / 2.0).tan();
        let aspect = aspect.max(1e-3);
        // wgpu clip space: z from 0 to 1.
        let proj: M4 = [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, far / (near - far), -1.0], [0.0, 0.0, near * far / (near - far), 0.0]];
        mul(&proj, &view)
    }

    /// Pulls the camera in or out so the scene's box (`lo`..`hi`) fills the view at `aspect`, from the
    /// current direction, with a small margin; the pan is cleared.
    pub fn fit(&mut self, lo: [f32; 3], hi: [f32; 3], aspect: f32) {
        let (t, r, u) = self.basis();
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let radius = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        if radius <= 0.0 {
            return;
        }
        let tv = (self.fov_deg.to_radians() / 2.0).tan();
        let th = tv * aspect.max(1e-3);
        let mut need = 0.0f32;
        for i in 0..8 {
            let p = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
            let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
            let (x, y, z) = (dot3(d, r), dot3(d, u), dot3(d, t));
            // The corner at depth z (towards the eye) must fit: |x| <= (D - z) tan(h).
            need = need.max(x.abs() / th + z).max(y.abs() / tv + z);
        }
        self.distance = (need * 1.08 / radius).clamp(0.3, 50.0);
        self.pan = [0.0, 0.0];
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.azimuth -= dx * 0.4;
        self.elevation = (self.elevation + dy * 0.4).clamp(-89.0, 89.0);
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(0.3, 50.0);
    }

    pub fn shift(&mut self, dx: f32, dy: f32, height_px: f32) {
        let s = self.distance * 0.75 / height_px.max(1.0);
        self.pan[0] -= dx * s;
        self.pan[1] += dy * s;
    }

    /// Named views: front, back, left, right, top, bottom, iso.
    pub fn preset(name: &str) -> Option<Camera> {
        let (az, el) = match name {
            "front" => (0.0, 0.0),
            "back" => (180.0, 0.0),
            "right" => (90.0, 0.0),
            "left" => (-90.0, 0.0),
            "top" => (0.0, 89.0),
            "bottom" => (0.0, -89.0),
            "iso" => (-35.0, 28.0),
            _ => return None,
        };
        Some(Camera { azimuth: az, elevation: el, ..Camera::default() })
    }
}

/// The inverse of a column-major 4 × 4 matrix (zero when singular).
fn invert(m: &M4) -> M4 {
    let a: Vec<f64> = (0..16).map(|i| f64::from(m[i / 4][i % 4])).collect();
    // Gauss-Jordan on [A | I], A as rows of the column-major array (any consistent order works:
    // the inverse of the transpose is the transpose of the inverse).
    let mut w = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            w[r][c] = a[r * 4 + c];
        }
        w[r][4 + r] = 1.0;
    }
    for c in 0..4 {
        let p = (c..4).max_by(|&x, &y| w[x][c].abs().total_cmp(&w[y][c].abs())).unwrap_or(c);
        if w[p][c].abs() < 1e-30 {
            return [[0.0; 4]; 4];
        }
        w.swap(c, p);
        let d = w[c][c];
        for k in 0..8 {
            w[c][k] /= d;
        }
        for r in 0..4 {
            if r != c {
                let f = w[r][c];
                for k in 0..8 {
                    w[r][k] -= f * w[c][k];
                }
            }
        }
    }
    let mut out = [[0.0f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] = w[r][4 + c] as f32;
        }
    }
    out
}

/// A scene on the GPU: vertex buffers and its bounds.
pub struct GpuScene {
    tris: Option<(wgpu::Buffer, u32)>,
    lines: Option<(wgpu::Buffer, u32)>,
    pub center: [f32; 3],
    pub radius: f32,
    /// Axis-aligned bounding box (min, max) in world units.
    pub bounds: ([f32; 3], [f32; 3]),
    /// True when at least one mesh carries PBR finish (metallic/roughness).
    pub has_finish: bool,
    /// Result colours (the scene has a legend): drawn matte, without occlusion.
    pub analysis: bool,
    /// Mesh names in order: the highlight mask's bit k is mesh k (wrapping at 255).
    pub mesh_names: Vec<String>,
    /// What the hologram styles' labels need (name, unit, legend, the result's peak).
    pub hud: crate::hud::HudData,
}

/// The highlight mask for the meshes whose names start with `prefix` (case-insensitive).
pub fn highlight_mask(names: &[String], prefix: &str) -> [u32; 8] {
    let mut m = [0u32; 8];
    let p = prefix.trim().to_lowercase();
    if p.is_empty() {
        return m;
    }
    for (i, n) in names.iter().enumerate() {
        if n.to_lowercase().starts_with(&p) {
            let k = i % 255;
            m[k / 32] |= 1 << (k % 32);
        }
    }
    m
}

pub fn scene_center_radius(s: &Scene) -> ([f32; 3], f32) {
    match s.bounds() {
        Some((lo, hi)) => {
            let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
            let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            (c, (0.5 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()).max(1e-6))
        }
        None => ([0.0; 3], 1.0),
    }
}

impl GpuScene {
    pub fn upload(device: &wgpu::Device, s: &Scene) -> GpuScene {
        let mut tris: Vec<u8> = vec![];
        let push = |out: &mut Vec<u8>, p: &[f32; 3], n: &[f32; 3], c: [u8; 4], f: [u8; 4]| {
            for x in p.iter().chain(n) {
                out.extend_from_slice(&x.to_le_bytes());
            }
            out.extend_from_slice(&c);
            out.extend_from_slice(&f);
        };
        let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        for (k, m) in s.meshes.iter().enumerate() {
            let number = (k % 255) as u8 + 1;
            let f = match m.finish {
                Some(f) => [byte(f.metallic), byte(f.roughness), 255, number],
                None => [0, 0, 0, number],
            };
            for &i in &m.indices {
                let i = i as usize;
                if let (Some(p), Some(n), Some(c)) = (m.positions.get(i), m.normals.get(i), m.colors.get(i)) {
                    push(&mut tris, p, n, [c[0], c[1], c[2], 255], f);
                }
            }
        }
        let mut lines: Vec<u8> = vec![];
        for l in &s.lines {
            for p in l.positions.chunks_exact(2).flatten() {
                push(&mut lines, p, &[0.0; 3], [l.color[0], l.color[1], l.color[2], 255], [0; 4]);
            }
        }
        let up = |label: &str, bytes: Vec<u8>| {
            (bytes.len() as u64 >= VERTEX).then(|| {
                let n = (bytes.len() as u64 / VERTEX) as u32;
                (device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &bytes, usage: wgpu::BufferUsages::VERTEX }), n)
            })
        };
        let (center, radius) = scene_center_radius(s);
        let bounds = s.bounds().unwrap_or(([-1.0; 3], [1.0; 3]));
        let has_finish = s.meshes.iter().any(|m| m.finish.is_some());
        GpuScene { tris: up("bench faces", tris), lines: up("bench lines", lines), center, radius, bounds, has_finish, analysis: s.legend.is_some(), mesh_names: s.meshes.iter().map(|m| m.name.clone()).collect(), hud: crate::hud::HudData::of(s) }
    }
}

struct Target {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    ao_depth: wgpu::TextureView,
    ao_view: wgpu::TextureView,
    ao_group: wgpu::BindGroup,
    post: wgpu::Texture,
    post_view: wgpu::TextureView,
    post_group: wgpu::BindGroup,
    /// The hologram styles' labels (RGBA8 sRGB, straight alpha), written on the CPU each draw.
    overlay: wgpu::Texture,
    main_group: wgpu::BindGroup,
    /// Kept alive for its view (the post pass reads it).
    _resolved: wgpu::Texture,
    resolved_view: wgpu::TextureView,
}

/// Pipelines and the off-screen target, for one device.
pub struct Renderer {
    faces: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    holo_faces: wgpu::RenderPipeline,
    holo_lines: wgpu::RenderPipeline,
    post_pass: wgpu::RenderPipeline,
    post_layout: wgpu::BindGroupLayout,
    /// The style the next `draw` uses.
    pub style: Style,
    /// A line for the hologram's corner block (e.g. the run the scene came from).
    pub caption: Option<String>,
    /// Live animation: (seconds since start, seconds since this scene was shown). None: a still.
    pub clock: Option<[f32; 2]>,
    /// Inside the window: pixels the toolbar covers at the top, and the window draws its own legend.
    pub hud_top: Option<u32>,
    /// False draws the hologram without printed labels or frame corners (a picture to be cropped).
    pub labels: bool,
    /// Label size against the default (a picture shown smaller than it is drawn wants bigger labels).
    pub label_scale: f32,
    /// Film grain on the hologram (off for pictures that will be JPEG-compressed: noise does not compress).
    pub grain: bool,
    backdrop: wgpu::RenderPipeline,
    prepass: wgpu::RenderPipeline,
    ao_pass: wgpu::RenderPipeline,
    ao_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    main_layout: wgpu::BindGroupLayout,
    blit_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    module: wgpu::ShaderModule,
    target: Option<Target>,
    blit: Option<(wgpu::TextureFormat, wgpu::RenderPipeline, Option<wgpu::BindGroup>, [u32; 2])>,
    max_size: u32,
}

impl Renderer {
    pub fn new(device: &wgpu::Device) -> Renderer {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("bench view"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let ubl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bench uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bench blit"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let depth_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let ao_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("bench ao"), entries: &[uniform_entry, depth_entry] });
        let main_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bench scene"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let prepass_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("bench prepass"), bind_group_layouts: &[Some(&ubl)], immediate_size: 0 });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("bench scene"), bind_group_layouts: &[Some(&main_layout)], immediate_size: 0 });
        const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Unorm8x4];
        const POS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
        let prepass = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bench prepass"),
            layout: Some(&prepass_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_depth"),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: VERTEX, step_mode: wgpu::VertexStepMode::Vertex, attributes: &POS })],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: AO_DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let ao_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("bench ao"), bind_group_layouts: &[Some(&ao_layout)], immediate_size: 0 });
        let ao_pass = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bench ao"),
            layout: Some(&ao_pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_blit"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_ao"),
                targets: &[Some(wgpu::ColorTargetState { format: AO_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bench post"),
            entries: &[
                uniform_entry,
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let post_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("bench post"), bind_group_layouts: &[Some(&post_layout)], immediate_size: 0 });
        let post_pass = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bench post"),
            layout: Some(&post_pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_blit"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_post"),
                targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let backdrop = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bench backdrop"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_blit"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_bg"),
                targets: &[Some(wgpu::ColorTargetState { format: HDR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let pipe = |label: &str, topology: wgpu::PrimitiveTopology, additive: bool| {
            let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            let blend = additive.then_some(wgpu::BlendState { color: add, alpha: add });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    buffers: &[Some(wgpu::VertexBufferLayout { array_stride: VERTEX, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ATTRS })],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!additive),
                    depth_compare: Some(if additive { wgpu::CompareFunction::Always } else { wgpu::CompareFunction::LessEqual }),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    targets: &[Some(wgpu::ColorTargetState { format: HDR_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("bench uniform"), size: UNIFORM_BYTES, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("bench uniform"), layout: &ubl, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }] });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { label: Some("bench"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        use wgpu::PrimitiveTopology::{LineList, TriangleList};
        Renderer {
            faces: pipe("bench faces", TriangleList, false),
            lines: pipe("bench lines", LineList, false),
            holo_faces: pipe("bench hologram faces", TriangleList, true),
            holo_lines: pipe("bench hologram lines", LineList, true),
            post_pass,
            post_layout,
            style: Style::Studio,
            caption: None,
            clock: None,
            hud_top: None,
            labels: true,
            label_scale: 1.0,
            grain: true,
            backdrop,
            prepass,
            ao_pass,
            ao_layout,
            uniform,
            uniform_group,
            main_layout,
            blit_layout,
            sampler,
            module,
            target: None,
            blit: None,
            max_size: device.limits().max_texture_dimension_2d.max(1),
        }
    }

    fn ensure_target(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let tex = |label: &str, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor { label: Some(label), size: extent, mip_level_count: 1, sample_count: samples, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] })
        };
        let msaa = tex("bench msaa", HDR_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth = tex("bench depth", DEPTH_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let resolved = tex("bench color", HDR_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        let ao = tex("bench ao depth", AO_DEPTH_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let ao_depth = view(&ao);
        let ao_view = view(&tex("bench ao", AO_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING));
        let ao_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bench ao"),
            layout: &self.ao_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: self.uniform.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&ao_depth) }],
        });
        let main_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bench scene"),
            layout: &self.main_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&ao_depth) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&ao_view) },
            ],
        });
        let post = tex("bench post", COLOR_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        let post_view = view(&post);
        let resolved_view = view(&resolved);
        let overlay = tex("bench labels", wgpu::TextureFormat::Rgba8Unorm, 1, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let overlay_view = view(&overlay);
        let post_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bench post"),
            layout: &self.post_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&resolved_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&overlay_view) },
            ],
        });
        self.target = Some(Target { size, msaa: view(&msaa), depth: view(&depth), ao_depth, ao_view, ao_group, post, post_view, post_group, overlay, main_group, resolved_view, _resolved: resolved });
        if let Some(b) = &mut self.blit {
            b.2 = None;
        }
    }

    /// Draws `scene` from `cam` into the off-screen target (`size` in pixels, `bg` sRGB).
    /// `highlight`: a mask from [`highlight_mask`] (zeros: nothing highlighted).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, scene: &GpuScene, cam: &Camera, size: [u32; 2], bg: [u8; 3], highlight: [u32; 8]) {
        let size = [size[0].clamp(1, self.max_size), size[1].clamp(1, self.max_size)];
        self.ensure_target(device, size);
        let Some(t) = &self.target else { return };
        let mvp = cam.mvp(scene.center, scene.radius, size[0] as f32 / size[1] as f32);
        let (toward, _, _) = cam.basis();
        let eye = cam.eye(scene.center, scene.radius);
        let ch = |v: u8| {
            let s = f32::from(v) / 255.0;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        // The hologram backdrop and overlay apply to every scene; the hologram's own surface
        // shading only to scenes without result colours (their colour is the data).
        let holo = self.style.is_holo();
        let studio_pbr = self.style == Style::Studio && !scene.analysis && scene.has_finish;
        let (top, bot) = if self.style == Style::Gate {
            // #2D1827 (wine) to #10121E (ink).
            ([ch(45), ch(24), ch(39)], [ch(16), ch(18), ch(30)])
        } else if holo {
            // #071318 to #020608.
            ([ch(7), ch(19), ch(24)], [ch(2), ch(6), ch(8)])
        } else {
            let top = [ch(bg[0]), ch(bg[1]), ch(bg[2])];
            (top, [top[0] * 0.80, top[1] * 0.81, top[2] * 0.84])
        };
        let ao_radius = if scene.analysis || holo { 0.0 } else if studio_pbr { 0.12 * scene.radius } else { 0.10 * scene.radius };
        let (lo, hi) = scene.bounds;
        let mut u: Vec<f32> = mvp.iter().flatten().copied().collect();
        u.extend_from_slice(&[toward[0], toward[1], toward[2], 0.0]);
        u.extend_from_slice(&[eye[0], eye[1], eye[2], 1.0]);
        // sky.w: 0 studio, 1 hologram (cyan), 2 hologram (Shrine gate).
        u.extend_from_slice(&[0.0, 1.0, 0.0, match self.style { Style::Gate => 2.0, Style::Hologram => 1.0, Style::Studio => 0.0 }]);
        u.extend_from_slice(&[size[0] as f32, size[1] as f32, if scene.analysis { 1.0 } else { 0.0 }, ao_radius]);
        u.extend_from_slice(&[top[0], top[1], top[2], 1.0, bot[0], bot[1], bot[2], 1.0]);
        u.extend(invert(&mvp).iter().flatten());
        u.extend(highlight.iter().map(|b| f32::from_bits(*b)));
        u.extend_from_slice(&[lo[0], lo[1], lo[2], if studio_pbr { 1.0 } else { 0.0 }]);
        u.extend_from_slice(&[hi[0], hi[1], hi[2], scene.radius]);
        // fx: time, seconds since the scene was shown, 1 when animating; peak: the result's peak.
        let clock = if holo { self.clock } else { None };
        u.extend_from_slice(&[clock.map_or(0.0, |c| c[0]), clock.map_or(0.0, |c| c[1]), if clock.is_some() { 1.0 } else { 0.0 }, (if self.labels { 0.0 } else { 1.0 }) + if self.grain { 0.0 } else { 2.0 }]);
        let pk = scene.hud.peak;
        u.extend_from_slice(&[pk.map_or(0.0, |p| p[0]), pk.map_or(0.0, |p| p[1]), pk.map_or(0.0, |p| p[2]), if pk.is_some() && holo { 1.0 } else { 0.0 }]);
        debug_assert_eq!(u.len() * 4, UNIFORM_BYTES as usize);
        if holo {
            let gate = self.style == Style::Gate;
            let (line, bright, panel) = if gate { ([197, 123, 113], [243, 231, 227], [16, 18, 30]) } else { ([79, 217, 255], [200, 247, 255], [2, 8, 12]) };
            let layer = if !self.labels { crate::hud::Layer::new(size[0], size[1]) } else { crate::hud::draw(size[0], size[1], &mvp, scene.bounds, [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5], scene.radius, &scene.hud, self.caption.as_deref(), line, bright, panel, self.hud_top.unwrap_or(0) as i32, self.hud_top.is_none(), self.label_scale) };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &t.overlay, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &layer.px,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] * 4), rows_per_image: Some(size[1]) },
                wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            );
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&u));
        {
            let mut pre = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bench prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.ao_depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let (Some((vb, n)), false) = (&scene.tris, scene.analysis || holo) {
                pre.set_pipeline(&self.prepass);
                pre.set_bind_group(0, &self.uniform_group, &[]);
                pre.set_vertex_buffer(0, vb.slice(..));
                pre.draw(0..*n, 0..1);
            }
        }
        {
            let mut ao = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bench ao"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.ao_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if !scene.analysis && !holo {
                ao.set_pipeline(&self.ao_pass);
                ao.set_bind_group(0, &t.ao_group, &[]);
                ao.draw(0..3, 0..1);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bench scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.msaa,
                depth_slice: None,
                resolve_target: Some(&t.resolved_view),
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: f64::from(top[0]), g: f64::from(top[1]), b: f64::from(top[2]), a: 1.0 }), store: wgpu::StoreOp::Discard },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &t.main_group, &[]);
        pass.set_pipeline(&self.backdrop);
        pass.draw(0..3, 0..1);
        if let Some((vb, n)) = &scene.tris {
            // Result colours are drawn solid (they are the data) even on the hologram's backdrop.
            pass.set_pipeline(if holo && !scene.analysis { &self.holo_faces } else { &self.faces });
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..*n, 0..1);
        }
        if let Some((vb, n)) = &scene.lines {
            if !studio_pbr {
                pass.set_pipeline(if holo && !scene.analysis { &self.holo_lines } else { &self.lines });
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..*n, 0..1);
            }
        }
        drop(pass);
        let mut post = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bench post"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.post_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        post.set_pipeline(&self.post_pass);
        post.set_bind_group(0, &t.post_group, &[]);
        post.draw(0..3, 0..1);
    }

    /// Makes the copy pipeline for a window frame of `format` (and its bind group).
    pub fn prepare_blit(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) {
        if self.blit.as_ref().is_none_or(|b| b.0 != format) {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("bench blit"), bind_group_layouts: &[Some(&self.blit_layout)], immediate_size: 0 });
            let fs = if format.is_srgb() { "fs_blit" } else { "fs_blit_encode" };
            let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("bench blit"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &self.module, entry_point: Some("vs_blit"), buffers: &[], compilation_options: Default::default() },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            });
            self.blit = Some((format, pipe, None, [0, 0]));
        }
        if let (Some(b), Some(t)) = (&mut self.blit, &self.target) {
            if b.2.is_none() || b.3 != t.size {
                b.2 = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("bench blit"),
                    layout: &self.blit_layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t.post_view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) }],
                }));
                b.3 = t.size;
            }
        }
    }

    /// Copies the last drawing into the window's pass (its viewport set by the caller).
    pub fn blit(&self, pass: &mut wgpu::RenderPass<'static>) {
        if let Some((_, pipe, Some(group), _)) = &self.blit {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// A device of our own, without a window.
pub struct Headless {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub renderer: Renderer,
}

impl Headless {
    pub fn new() -> Result<Headless, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None, force_fallback_adapter: false, ..Default::default() }))
            .map_err(|e| format!("no GPU adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).map_err(|e| format!("no GPU device: {e}"))?;
        let renderer = Renderer::new(&device);
        Ok(Headless { device, queue, renderer })
    }

    /// Renders `scene` to RGBA8 (sRGB) pixels, `w` x `h`.
    pub fn render(&mut self, scene: &Scene, cam: &Camera, w: u32, h: u32, bg: [u8; 3]) -> Result<Vec<u8>, String> {
        let gs = GpuScene::upload(&self.device, scene);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bench headless") });
        self.renderer.draw(&self.device, &self.queue, &mut enc, &gs, cam, [w, h], bg, [0; 8]);
        let t = self.renderer.target.as_ref().ok_or("no target")?;
        let [w, h] = t.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("bench readback"), size: u64::from(row * h), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &t.post, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("readback: {e}"))?;
        let data = slice.get_mapped_range().map_err(|e| format!("readback: {e:?}"))?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            let start = y * row as usize;
            out.extend_from_slice(&data[start..start + (w * 4) as usize]);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bench_scene::{Mesh, Scene};

    fn quad(color: [u8; 3]) -> Scene {
        let mut m = Mesh::new("quad");
        m.quad([[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], [color; 4]);
        let mut s = Scene::new("quad", "m");
        s.meshes.push(m);
        s
    }

    #[test]
    fn the_mask_picks_parts_by_name() {
        let names: Vec<String> = ["base", "J2 shoulder housing", "J2 shoulder motor", "upper arm"].iter().map(|s| s.to_string()).collect();
        assert_eq!(highlight_mask(&names, "J2 shoulder")[0], 0b0110);
        assert_eq!(highlight_mask(&names, "upper arm")[0], 0b1000);
        assert_eq!(highlight_mask(&names, ""), [0; 8]);
    }

    #[test]
    fn invert_undoes_the_camera() {
        let cam = Camera::default();
        let m = cam.mvp([1.0, 2.0, 3.0], 5.0, 1.5);
        let p = mul(&invert(&m), &m);
        for c in 0..4 {
            for r in 0..4 {
                let want = if c == r { 1.0 } else { 0.0 };
                assert!((p[c][r] - want).abs() < 1e-4, "{p:?}");
            }
        }
    }

    /// The headless loop: a red quad seen square-on fills the centre with red, the corners keep the
    /// background, rows are unpadded.
    #[test]
    fn a_quad_renders_where_it_should() {
        let Ok(mut h) = Headless::new() else {
            eprintln!("skipped: no GPU adapter on this machine");
            return;
        };
        let cam = Camera { azimuth: 0.0, elevation: 0.0, distance: 3.0, ..Camera::default() };
        let (w, hh) = (130, 90);
        let px = h.render(&quad([220, 30, 30]), &cam, w, hh, [255, 255, 255]).unwrap();
        assert_eq!(px.len(), (w * hh * 4) as usize);
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        let c = at(w / 2, hh / 2);
        assert!(c[0] > 150 && c[1] < 60 && c[2] < 60, "centre {c:?}");
        assert_eq!(at(0, 0), [255, 255, 255], "corner keeps the background");
    }
}
