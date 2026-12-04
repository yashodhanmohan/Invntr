//! The Bench window: the journal on the left, the selected run's result in the middle (3D first:
//! any `.glb` it wrote, else its picture, else its readings), the inspector on the right (inputs you
//! can change and run again, readings, files). The window only reads the lab; a re-run goes through
//! the `bench` command like any other, so it lands in the journal and the AI sees it too.

use crate::follow::{self, Target, Tone};
use crate::present;
use crate::render::{Camera, GpuScene, Renderer};
use crate::stale::{self, Mark};
use crate::sweep::{self, Member};
use egui::RichText;
use bench_scene::Scene;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const BG: [u8; 3] = [238, 239, 236];
/// Behind result colours when the panels are dark (the hologram style).
const DARK_BG: [u8; 3] = [16, 30, 38];
const GATE_BG: [u8; 3] = [16, 18, 30];

/// Behind the 3D view when the panels are dark.
fn dark_bg() -> [u8; 3] {
    if present::gate() { GATE_BG } else { DARK_BG }
}

struct Lab {
    root: PathBuf,
    instruments: PathBuf,
    journal: Vec<Value>,
    journal_len: u64,
    /// Instrument manifests by name, re-read with the journal.
    manifests: HashMap<String, Value>,
    /// Named groups of runs (`studies.json`).
    studies: Vec<Value>,
    /// The admission register (`admissions.json`): the kernel's word on each instrument.
    admissions: Value,
    manifests_read: Option<std::time::Instant>,
}

impl Lab {
    fn open(root: PathBuf, instruments: PathBuf) -> Lab {
        let mut lab = Lab { root, instruments, journal: vec![], journal_len: u64::MAX, manifests: HashMap::new(), studies: vec![], admissions: Value::Null, manifests_read: None };
        lab.refresh();
        lab
    }

    /// Re-reads the journal when it grew (a half-written last line is left for the next look);
    /// `studies.json` and `admissions.json` every time (they change without the journal growing);
    /// the manifests when the journal grew, and every few seconds.
    fn refresh(&mut self) -> bool {
        self.studies = std::fs::read_to_string(self.root.join("studies.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["studies"].as_array().cloned()).unwrap_or_default();
        self.admissions = std::fs::read_to_string(self.root.join("admissions.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
        let path = self.root.join("journal.jsonl");
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let grew = len != self.journal_len;
        if grew || self.manifests_read.is_none_or(|t| t.elapsed().as_secs_f64() > 3.0) {
            self.manifests.clear();
            for d in std::fs::read_dir(&self.instruments).into_iter().flatten().flatten() {
                if let Some(v) = std::fs::read_to_string(d.path().join("instrument.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
                    if let Some(n) = v["name"].as_str() {
                        self.manifests.insert(n.to_string(), v);
                    }
                }
            }
            self.manifests_read = Some(std::time::Instant::now());
        }
        if !grew {
            return false;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        self.journal = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        self.journal_len = len;
        true
    }

    /// The lab's folder name, for the window's title bar.
    fn name(&self) -> String {
        self.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    }

    fn object(&self, hash: &str) -> PathBuf {
        self.root.join("objects").join(hash)
    }

    fn manifest(&self, instrument: &str) -> Option<Value> {
        self.manifests.get(instrument).cloned()
    }
}

/// What the middle shows for a run.
#[derive(Clone, PartialEq)]
enum Shown {
    Scene(String, String),
    Image(String, String),
    /// A sweep's spread (its run id; a sweep still running is drawn from its members so far).
    Sweep(String),
    /// A record with nothing to draw, said in words in the middle: a refused or failed run, a
    /// claim, a review.
    Card(String),
    Nothing,
}

/// Periodic screenshots of the window (`--snap-dir DIR --snap-every S`): proof frames of what a
/// screen recording would show.
struct Snap {
    dir: PathBuf,
    every: f64,
    last: f64,
    n: u32,
}

/// How long the camera takes to fly onto a new scene, seconds.
const FLY_S: f64 = 1.8;
/// The turntable's speed in the recording look, degrees per second.
const SPIN_DEG_S: f32 = 6.0;

struct Rerun {
    message: String,
    done: bool,
    /// The run it made, once finished.
    run: Option<String>,
}

pub struct BenchApp {
    lab: Lab,
    selected: Option<String>,
    shown: Shown,
    show_selftests: bool,
    camera: Camera,
    /// Fit the camera to the scene on the next frame (a new scene, a named view, a reset).
    fit_pending: bool,
    scenes: HashMap<String, Arc<Scene>>,
    images: HashMap<String, egui::TextureHandle>,
    edit: Option<(String, Map<String, Value>)>,
    rerun: Arc<Mutex<Option<Rerun>>>,
    last_poll: f64,
    frame: u64,
    screenshot: Option<PathBuf>,
    shot_taken: Arc<Mutex<Option<Result<(), String>>>>,
    gpu: bool,
    error: Option<String>,
    /// Scripted use (tests, demos): input changes `path.to.key=json` and a re-run, as a person
    /// would make them in the inspector.
    script_sets: Vec<(String, Value)>,
    script_rerun: bool,
    /// A part picked in a readings table: its row name (meshes whose names start with it light up)
    /// and the row's fields, shown over the 3D view.
    highlight: Option<(String, Vec<(String, String)>)>,
    /// Scripted use: the row to pick once the run is shown (`--highlight NAME`).
    script_highlight: Option<String>,
    style: crate::render::Style,
    /// The kernel's stale verdicts (`bench stale`), refreshed when the journal grows.
    stale: stale::Checker,
    /// The `bench` program for Run again and the stale check.
    bench: PathBuf,
    /// Sweeps whose members are shown in the journal.
    open_sweeps: HashSet<String>,
    /// Scroll the journal to the selected row on the next frame.
    scroll_to_sel: bool,
    /// Which collected reading of a sweep the middle draws.
    sweep_reading: usize,
    members: HashMap<String, Arc<Vec<Member>>>,
    last_stale: f64,
    /// The journal grew since the last stale check.
    stale_due: bool,
    /// Following the journal live (`--follow`, `--follow-study`).
    follower: follow::Follower,
    ticker: follow::Ticker,
    /// Journal records already put on the ticker.
    ticked: usize,
    /// The recording look (`--present`): no journal, a small card, a large ticker, no debug text.
    present: bool,
    /// The camera's move onto a new scene: from, to, start (window seconds).
    fly: Option<(Camera, Camera, f64)>,
    /// The next scene fitted flies in (set when following selects it).
    fly_next: bool,
    snap: Option<Snap>,
    /// A running sweep put together from its members, made again when the journal grows.
    live: HashMap<String, Arc<Value>>,
    /// The hologram's motion: the scene on screen and the window time it first appeared.
    holo_shown: (String, f64),
}

struct Resources {
    renderer: Renderer,
    scenes: HashMap<String, GpuScene>,
    format: wgpu::TextureFormat,
}

struct ViewCallback {
    key: String,
    scene: Arc<Scene>,
    camera: Camera,
    size: [u32; 2],
    highlight: [u32; 8],
    style: crate::render::Style,
    /// The background behind result colours (dark with the dark panels).
    bg: [u8; 3],
    /// The hologram's motion clock: (seconds, seconds since this scene appeared).
    clock: Option<[f32; 2]>,
    /// The hologram's corner caption: the scene's run.
    caption: Option<String>,
    /// Pixels the view toolbar covers at the top of the picture.
    hud_top: u32,
}

impl egui_wgpu::CallbackTrait for ViewCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<Resources>() else { return vec![] };
        if !res.scenes.contains_key(&self.key) {
            // Keep a few scenes on the GPU; switching back and forth stays instant.
            if res.scenes.len() > 8 {
                res.scenes.clear();
            }
            res.scenes.insert(self.key.clone(), GpuScene::upload(device, &self.scene));
        }
        let Some(gs) = res.scenes.get(&self.key) else { return vec![] };
        res.renderer.style = self.style;
        res.renderer.clock = self.clock;
        res.renderer.caption = self.caption.clone();
        res.renderer.hud_top = Some(self.hud_top);
        res.renderer.draw(device, queue, encoder, gs, &self.camera, self.size, self.bg, self.highlight);
        let format = res.format;
        res.renderer.prepare_blit(device, format);
        vec![]
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(res) = resources.get::<Resources>() else { return };
        let vp = info.viewport_in_pixels();
        if vp.width_px <= 0 || vp.height_px <= 0 {
            return;
        }
        pass.set_viewport(vp.left_px as f32, vp.top_px as f32, vp.width_px as f32, vp.height_px as f32, 0.0, 1.0);
        res.renderer.blit(pass);
    }
}

fn short(v: &Value) -> String {
    match v {
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(0.0);
            if n.is_i64() || (x.abs() >= 1e-3 && x.abs() < 1e6) { format!("{}", (x * 1e6).round() / 1e6) } else { format!("{x:.4e}") }
        }
        Value::String(s) => s.chars().take(60).collect(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "-".into(),
        other => {
            let s = other.to_string();
            if s.len() > 60 { format!("{}...", &s[..57.min(s.len())]) } else { s }
        }
    }
}

impl BenchApp {
    fn new(cc: &eframe::CreationContext<'_>, lab: Lab, select: Option<String>, screenshot: Option<PathBuf>) -> BenchApp {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        // Typeset text uses ⁻ ⁺ → (10⁻⁶, s⁻¹), which the proportional font lacks; the monospace one has them.
        let mut fonts = egui::FontDefinitions::default();
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            fam.push("Hack".into());
        }
        cc.egui_ctx.set_fonts(fonts);
        let gpu = if let Some(rs) = cc.wgpu_render_state.as_ref() {
            let renderer = Renderer::new(&rs.device);
            rs.renderer.write().callback_resources.insert(Resources { renderer, scenes: HashMap::new(), format: rs.target_format });
            true
        } else {
            false
        };
        let mut app = BenchApp {
            lab,
            selected: None,
            shown: Shown::Nothing,
            show_selftests: false,
            camera: Camera::default(),
            fit_pending: true,
            scenes: HashMap::new(),
            images: HashMap::new(),
            edit: None,
            rerun: Arc::new(Mutex::new(None)),
            last_poll: 0.0,
            frame: 0,
            screenshot,
            shot_taken: Arc::new(Mutex::new(None)),
            gpu,
            error: None,
            script_sets: vec![],
            script_rerun: false,
            highlight: None,
            script_highlight: None,
            style: crate::render::Style::Studio,
            holo_shown: (String::new(), 0.0),
            stale: stale::Checker::default(),
            bench: PathBuf::from("bench"),
            open_sweeps: HashSet::new(),
            scroll_to_sel: true,
            sweep_reading: 0,
            members: HashMap::new(),
            last_stale: 0.0,
            stale_due: false,
            follower: follow::Follower::new(false, None),
            ticker: follow::Ticker::new(6),
            ticked: 0,
            present: false,
            fly: None,
            fly_next: false,
            snap: None,
            live: HashMap::new(),
        };
        let pick = select.or_else(|| app.lab.journal.iter().rev().find(|r| app.has_view(r)).and_then(|r| r["id"].as_str().map(String::from)));
        if let Some(id) = pick {
            app.select(&id);
        }
        app
    }

    fn has_view(&self, r: &Value) -> bool {
        r["files"].as_object().is_some_and(|f| f.keys().any(|k| k.ends_with(".glb")))
    }

    fn run(&self, id: &str) -> Option<&Value> {
        self.lab.journal.iter().find(|r| r["id"] == id)
    }

    fn select(&mut self, id: &str) {
        self.selected = Some(id.to_string());
        self.edit = None;
        self.highlight = None;
        self.scroll_to_sel = true;
        let Some(r) = self.run(id).cloned() else { return };
        // A member opens its sweep in the journal.
        if let Some(sw) = r["sweep"].as_str() {
            if self.run(sw).is_some() {
                self.open_sweeps.insert(sw.to_string());
            }
        }
        if sweep::is_sweep(&r) && !(r["status"] != "ok" && r["values"]["members"].is_null()) {
            self.shown = Shown::Sweep(id.to_string());
            self.sweep_reading = 0;
            return;
        }
        let files: Vec<(String, String)> = r["files"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
        let glb = files.iter().find(|(k, _)| k.ends_with(".glb")).cloned();
        let png = files.iter().find(|(k, _)| k.ends_with(".png")).cloned();
        let card = matches!(r["kind"].as_str(), Some("claim") | Some("review") | Some("sweep")) || r["status"] != "ok";
        self.shown = match (glb, png) {
            (Some((n, h)), _) => Shown::Scene(n, h),
            (None, Some((n, h))) => Shown::Image(n, h),
            _ if card => Shown::Card(id.to_string()),
            _ => Shown::Nothing,
        };
        if matches!(self.shown, Shown::Scene(..)) {
            self.camera = Camera::default();
            self.fit_pending = true;
        }
        // Only an instrument's run can be run again from the window (not a claim, a review, an
        // import: `bench run claim` would be a run of nothing).
        if matches!(r["kind"].as_str(), Some("run") | Some("selftest") | Some("replay")) && self.lab.manifests.contains_key(r["instrument"].as_str().unwrap_or("")) {
            let inputs = r["inputs"].as_object().cloned().unwrap_or_default();
            self.edit = Some((id.to_string(), inputs));
        }
    }

    /// Shows what following picked: a record (a new scene flies in), or a sweep still running.
    fn follow_to(&mut self, t: Target) {
        match t {
            Target::Record(id) => {
                self.select(&id);
                self.fly_next = matches!(self.shown, Shown::Scene(..));
                self.fly = None;
            }
            Target::LiveSweep(id) => {
                self.selected = Some(id.clone());
                self.edit = None;
                self.highlight = None;
                self.scroll_to_sel = true;
                self.shown = Shown::Sweep(id);
                self.sweep_reading = 0;
                self.fly = None;
            }
        }
    }

    /// A sweep's record: the journalled one, or, while it runs, one put together from its
    /// members so far (`follow::live_sweep`).
    fn sweep_record(&mut self, id: &str) -> Option<Arc<Value>> {
        if let Some(r) = self.run(id) {
            return Some(Arc::new(r.clone()));
        }
        if let Some(r) = self.live.get(id) {
            return Some(r.clone());
        }
        let inst = self.lab.journal.iter().find(|r| r["sweep"].as_str() == Some(id)).and_then(|r| r["instrument"].as_str()).unwrap_or("").to_string();
        let r = Arc::new(follow::live_sweep(&self.lab.journal, id, self.lab.manifests.get(&inst))?);
        self.live.insert(id.to_string(), r.clone());
        Some(r)
    }

    /// The selected sweep is one still running.
    fn is_live(&self, id: &str) -> bool {
        self.run(id).is_none() && self.lab.journal.iter().any(|r| r["sweep"].as_str() == Some(id))
    }

    fn scene(&mut self, hash: &str) -> Option<Arc<Scene>> {
        if !self.scenes.contains_key(hash) {
            let bytes = std::fs::read(self.lab.object(hash)).ok()?;
            match Scene::from_glb(&bytes) {
                Ok(s) => {
                    self.scenes.insert(hash.to_string(), Arc::new(s));
                }
                Err(e) => {
                    self.error = Some(format!("scene: {e}"));
                    return None;
                }
            }
        }
        self.scenes.get(hash).cloned()
    }

    fn image(&mut self, ctx: &egui::Context, hash: &str) -> Option<egui::TextureHandle> {
        if !self.images.contains_key(hash) {
            let bytes = std::fs::read(self.lab.object(hash)).ok()?;
            let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
            self.images.insert(hash.to_string(), ctx.load_texture(hash, ci, egui::TextureOptions::LINEAR));
        }
        self.images.get(hash).cloned()
    }

    // -----------------------------------------------------------------------------------------

    fn sweep_members(&mut self, id: &str) -> Arc<Vec<Member>> {
        if let Some(m) = self.members.get(id) {
            return m.clone();
        }
        let m = Arc::new(self.sweep_record(id).map(|r| sweep::members(&r)).unwrap_or_default());
        self.members.insert(id.to_string(), m.clone());
        m
    }

    fn journal_panel(&mut self, ui: &mut egui::Ui) {
        let pal = present::pal();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Studies").size(19.0).strong().color(pal.ink));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.show_selftests, RichText::new("everything").size(11.5).color(pal.muted))
                    .on_hover_text("Also the instruments' self-checks and the runs that did not finish (the AI's working notes).");
            });
        });
        if let Some(e) = &self.stale.error {
            ui.label(RichText::new(format!("Stale runs are not marked: {e}")).size(11.0).color(pal.warn));
        } else if !self.stale.ready {
            ui.label(RichText::new("Checking which runs are stale...").size(11.0).color(pal.muted));
        }
        ui.add_space(4.0);
        let show_all = self.show_selftests;
        // The selected record is always listed (following shows refused runs too).
        let sel = self.selected.clone();
        let shown = |r: &Value| show_all || (r["kind"] != "selftest" && r["status"] == "ok") || (sel.is_some() && r["id"].as_str() == sel.as_deref());
        let groups = sweep::group(&self.lab.journal, &self.lab.studies, &shown);
        let by_id: HashMap<&str, &Value> = self.lab.journal.iter().filter_map(|r| r["id"].as_str().map(|i| (i, r))).collect();
        // Studies, the one with the latest run first.
        let mut studies: Vec<(String, String, Vec<Value>)> = groups
            .studies
            .iter()
            .filter(|(_, _, rows)| !rows.is_empty())
            .map(|(n, note, rows)| (n.clone(), note.clone(), rows.iter().filter_map(|i| by_id.get(i.as_str()).map(|r| (*r).clone())).collect()))
            .collect();
        let last = |runs: &Vec<Value>| runs.iter().filter_map(|r| r["id"].as_str().map(String::from)).max().unwrap_or_default();
        studies.sort_by_key(|(_, _, runs)| std::cmp::Reverse(last(runs)));
        let loose: Vec<Value> = groups.loose.iter().filter_map(|i| by_id.get(i.as_str()).map(|r| (*r).clone())).collect();
        let hidden = self.lab.journal.iter().filter(|r| !shown(r)).count();
        drop(by_id);
        let mut clicked = None;
        let mut toggle = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (name, note, runs) in &studies {
                let has_sel = runs.iter().any(|r| self.selected.as_deref() == r["id"].as_str() || self.selected.as_deref().and_then(|s| self.run(s)).is_some_and(|x| x["sweep"] == r["id"]));
                egui::Frame::new().fill(pal.study_fill).stroke(Stroke::new(1.0, if has_sel { pal.accent } else { pal.study_stroke })).corner_radius(8.0).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::CollapsingHeader::new(RichText::new(name).size(14.5).strong().color(pal.ink)).id_salt(("study", name)).default_open(true).show(ui, |ui| {
                        if !note.is_empty() {
                            ui.label(RichText::new(note).size(11.5).color(pal.muted));
                            ui.add_space(4.0);
                        }
                        let n_stale = runs.iter().filter(|r| r["id"].as_str().and_then(|i| self.stale.get(i)).is_some_and(|v| v.mark == Mark::Stale)).count();
                        if n_stale > 0 {
                            ui.label(RichText::new(if n_stale == 1 { "1 run here is stale: replay it before relying on it".to_string() } else { format!("{n_stale} runs here are stale: replay them before relying on them") }).size(11.5).color(pal.stale));
                            ui.add_space(2.0);
                        }
                        for r in runs {
                            if let Some(id) = self.run_row(ui, r) {
                                clicked = Some(id);
                            }
                            if sweep::is_sweep(r) {
                                if let Some(t) = self.sweep_fold(ui, r, &mut clicked) {
                                    toggle = Some(t);
                                }
                            }
                        }
                    });
                });
                ui.add_space(8.0);
            }
            if !loose.is_empty() {
                if !studies.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("OTHER RUNS").size(11.0).strong().color(pal.muted));
                }
                for r in &loose {
                    if let Some(id) = self.run_row(ui, r) {
                        clicked = Some(id);
                    }
                    if sweep::is_sweep(r) {
                        if let Some(t) = self.sweep_fold(ui, r, &mut clicked) {
                            toggle = Some(t);
                        }
                    }
                }
            }
            if hidden > 0 && !self.show_selftests {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("{hidden} self-checks and unfinished runs hidden")).size(11.0).color(pal.muted));
            }
        });
        self.scroll_to_sel = false;
        if let Some(t) = toggle {
            if !self.open_sweeps.remove(&t) {
                self.open_sweeps.insert(t);
            }
        }
        if let Some(id) = clicked {
            self.select(&id);
        }
    }

    /// Under a sweep's row: "show its 200 runs", and when open, one compact row per member.
    /// Returns the sweep to open or close.
    fn sweep_fold(&mut self, ui: &mut egui::Ui, r: &Value, clicked: &mut Option<String>) -> Option<String> {
        let pal = present::pal();
        let id = r["id"].as_str().unwrap_or("").to_string();
        let open = self.open_sweeps.contains(&id);
        let members = self.sweep_members(&id);
        let mut toggle = None;
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            let text = format!("{} its {} runs", if open { "Hide" } else { "Show" }, members.len());
            let resp = ui.add(egui::Label::new(RichText::new(text).size(11.5).color(pal.accent)).sense(Sense::click()));
            // A small triangle before the words: right when folded, down when open.
            let c = pos2(resp.rect.left() - 9.0, resp.rect.center().y);
            let tri = if open { vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 3.0)] } else { vec![c + vec2(-2.5, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.5, 4.0)] };
            ui.painter().add(egui::Shape::convex_polygon(tri, pal.accent, Stroke::NONE));
            if resp.on_hover_text("each member is an ordinary run: click one to see it").clicked() {
                toggle = Some(id.clone());
            }
        });
        if !open {
            return toggle;
        }
        let (label, unit) = r["values"]["collected"][0].as_str().map(|p| sweep::label_unit(p, self.lab.manifests.get(r["of"].as_str().unwrap_or("")))).unwrap_or_default();
        let _ = label;
        // When every member is stale the sweep's own card says so; 200 chips would say nothing more.
        let all_stale = !members.is_empty() && members.iter().all(|m| self.stale.get(&m.id).is_some_and(|v| v.mark == Mark::Stale));
        if all_stale {
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                ui.label(RichText::new(format!("All {} are stale, as the sweep is.", members.len())).size(11.0).color(pal.stale));
            });
        }
        let typical = r["values"]["stats"].as_object().and_then(|m| m.values().next()).and_then(|s| s["max"].as_f64()).unwrap_or(1.0);
        for m in members.iter() {
            let sel = self.selected.as_deref() == Some(m.id.as_str()) && !m.id.is_empty();
            let resp = ui.add_sized([ui.available_width(), 22.0], egui::Button::selectable(sel, "").frame_when_inactive(false));
            if sel && self.scroll_to_sel {
                resp.scroll_to_me(Some(egui::Align::Center));
            }
            let rect = resp.rect;
            let p = ui.painter();
            if sel {
                p.rect_filled(rect, 4.0, pal.accent.gamma_multiply(0.22));
            }
            let dot = if !m.ok { pal.bad } else {
                match m.meets {
                    Some(true) => pal.ok,
                    Some(false) => pal.bad.gamma_multiply(0.7),
                    None => pal.dot,
                }
            };
            p.circle_filled(pos2(rect.left() + 26.0, rect.center().y), 3.5, dot);
            let reading = if !m.ok {
                "did not finish".to_string()
            } else {
                let v: Vec<String> = m.readings.first().into_iter().flatten().map(|x| sweep::qty(*x, &unit, typical, 4)).collect();
                v.join(", ")
            };
            let line: String = format!("draw {}   {reading}", m.n).chars().take(((rect.width() - 100.0) / 5.6).max(10.0) as usize).collect();
            p.text(pos2(rect.left() + 36.0, rect.center().y), egui::Align2::LEFT_CENTER, line, egui::FontId::proportional(11.5), if m.ok { pal.ink } else { pal.bad });
            let mut right = rect.right() - 6.0;
            if let Some(v) = self.stale.get(&m.id).filter(|v| !(all_stale && v.mark == Mark::Stale)) {
                right = chip(p, pos2(right, rect.center().y), v.mark, true) - 4.0;
            }
            p.text(pos2(right, rect.center().y), egui::Align2::RIGHT_CENTER, &m.id, egui::FontId::proportional(10.5), pal.muted);
            let why = format!("did not finish: {}", m.error.as_deref().unwrap_or("no reason recorded"));
            let resp = resp.on_hover_text(match (m.ok, m.meets) {
                (false, _) => why.as_str(),
                (true, Some(true)) => "green: meets the sweep's criterion",
                (true, Some(false)) => "red: misses the sweep's criterion",
                _ => "no criterion was set",
            });
            if resp.clicked() && !m.id.is_empty() {
                *clicked = Some(m.id.clone());
            }
        }
        ui.add_space(4.0);
        toggle
    }

    /// A claim or a review in the journal: what it says, and how it came out.
    fn verdict_row(&self, ui: &mut egui::Ui, r: &Value) -> Option<String> {
        let pal = present::pal();
        let id = r["id"].as_str().unwrap_or("").to_string();
        let sel = self.selected.as_deref() == Some(&id);
        let resp = ui.add_sized([ui.available_width(), 44.0], egui::Button::selectable(sel, "").frame_when_inactive(false));
        if sel && self.scroll_to_sel {
            resp.scroll_to_me(Some(egui::Align::Center));
        }
        let rect = resp.rect;
        let p = ui.painter();
        if sel {
            p.rect_filled(rect, 4.0, pal.accent.gamma_multiply(0.18));
        }
        let (title, sub, dot) = if r["kind"] == "claim" {
            let c = follow::claim(r);
            let (word, dot) = match c.holds {
                Some(true) => ("holds", pal.ok),
                Some(false) => ("fails", pal.bad),
                None => ("refused", pal.bad),
            };
            let sub = match &c.error {
                Some(e) => format!("refused: {e}"),
                None => format!("{word} · {} against {} · on {}", c.value.map(|v| follow::si(v, &c.unit, v, 4)).unwrap_or_default(), c.bound, c.run),
            };
            (format!("Claim: {}", c.text), sub, dot)
        } else {
            let counts = follow::review_counts(r);
            let sub = if r["status"] != "ok" { format!("failed: {}", r["error"].as_str().unwrap_or("")) } else { counts.iter().map(|(w, n)| format!("{n} {w}")).collect::<Vec<_>>().join(" · ") };
            let collapsed = counts.iter().any(|(w, _)| *w == "collapsed");
            (format!("Blind review of {}", r["study"].as_str().unwrap_or("?")), sub, if r["status"] != "ok" || collapsed { pal.bad } else { pal.ok })
        };
        // A claim is a diamond, a review a ring: neither is a run.
        let c = pos2(rect.left() + 10.0, rect.top() + 13.0);
        if r["kind"] == "claim" {
            p.add(egui::Shape::convex_polygon(vec![c + vec2(0.0, -5.5), c + vec2(5.5, 0.0), c + vec2(0.0, 5.5), c + vec2(-5.5, 0.0)], dot, Stroke::NONE));
        } else {
            p.circle_stroke(c, 4.5, Stroke::new(2.0, dot));
        }
        let f13 = egui::FontId::proportional(13.5);
        let f12 = egui::FontId::proportional(12.0);
        let id_w = p.layout_no_wrap(id.clone(), egui::FontId::proportional(10.5), pal.muted).size().x;
        p.text(pos2(rect.right() - 6.0, rect.top() + 5.0), egui::Align2::RIGHT_TOP, &id, egui::FontId::proportional(10.5), pal.muted);
        p.text(pos2(rect.left() + 22.0, rect.top() + 4.0), egui::Align2::LEFT_TOP, fit(p, &title, &f13, rect.width() - 34.0 - id_w), f13, pal.ink);
        p.text(pos2(rect.left() + 22.0, rect.top() + 23.0), egui::Align2::LEFT_TOP, fit(p, &sub, &f12, rect.width() - 28.0), f12, if dot == pal.bad { pal.bad } else { pal.muted });
        resp.on_hover_text(title).clicked().then_some(id)
    }

    /// One run in the journal: title, verdict or key figure, its id and where it came from.
    fn run_row(&self, ui: &mut egui::Ui, r: &Value) -> Option<String> {
        if matches!(r["kind"].as_str(), Some("claim") | Some("review")) {
            return self.verdict_row(ui, r);
        }
        let pal = present::pal();
        let id = r["id"].as_str().unwrap_or("").to_string();
        let sel = self.selected.as_deref() == Some(&id);
        let is_sweep = sweep::is_sweep(r);
        let instrument = if is_sweep { r["of"].as_str().unwrap_or("") } else { r["instrument"].as_str().unwrap_or("") };
        let manifest = self.lab.manifests.get(instrument);
        let present = manifest.map(|m| m["present"].clone()).filter(Value::is_object);
        let title = if is_sweep { sweep::title(r, manifest) } else { present.as_ref().and_then(|p| p["title"].as_str()).unwrap_or(instrument).to_string() };
        let resp = ui.add_sized([ui.available_width(), if is_sweep { 62.0 } else { 44.0 }], egui::Button::selectable(sel, "").frame_when_inactive(false));
        if sel && self.scroll_to_sel {
            resp.scroll_to_me(Some(egui::Align::Center));
        }
        let rect = resp.rect;
        let p = ui.painter();
        if sel {
            p.rect_filled(rect, 4.0, pal.accent.gamma_multiply(0.18));
        }
        let (dot, sub) = if r["status"] != "ok" {
            (pal.bad, r["error"].as_str().unwrap_or("did not finish").to_string())
        } else if is_sweep {
            (pal.accent, sweep::line(r, manifest))
        } else if let Some((ok, line)) = present.as_ref().and_then(|p| present::journal_line(p, &r["values"])) {
            (match ok { Some(true) => pal.ok, Some(false) => pal.bad, None => pal.dot }, line)
        } else {
            (pal.dot, headline(&r["values"]))
        };
        if is_sweep {
            // A little stack of dots: many runs in one row.
            for k in 0..3 {
                p.circle_filled(pos2(rect.left() + 6.0 + 4.0 * k as f32, rect.top() + 13.0), 2.6, dot);
            }
        } else {
            p.circle_filled(pos2(rect.left() + 10.0, rect.top() + 13.0), 4.5, dot);
        }
        let from = sources(r);
        let mut tag = if from.is_empty() { id.clone() } else { format!("{id} · from {}", from.join(", ")) };
        if self.has_view(r) {
            tag = format!("3D · {tag}");
        }
        p.text(pos2(rect.right() - 6.0, rect.top() + 5.0), egui::Align2::RIGHT_TOP, &tag, egui::FontId::proportional(10.5), pal.muted);
        // The title gets what the tag leaves.
        let room_t = ((rect.width() - 34.0 - tag.chars().count() as f32 * 5.6) / 7.0).max(6.0) as usize;
        let title: String = if !is_sweep && title.chars().count() > room_t { format!("{}...", title.chars().take(room_t.saturating_sub(3)).collect::<String>()) } else { title };
        if !is_sweep {
            p.text(pos2(rect.left() + 22.0, rect.top() + 4.0), egui::Align2::LEFT_TOP, &title, egui::FontId::proportional(13.5), pal.ink);
        }
        let mut sub_right = rect.right() - 6.0;
        if let Some(v) = self.stale.get(&id) {
            if is_sweep {
                // Line one beside the id: the sweep's lines below need the width.
                chip(p, pos2(rect.right() - 6.0, rect.top() + 48.0), v.mark, false);
            } else {
                sub_right = chip(p, pos2(sub_right, rect.top() + 30.0), v.mark, false) - 6.0;
            }
        }
        let room = ((sub_right - rect.left() - 24.0) / 6.4).max(8.0) as usize;
        if is_sweep {
            // Title on its own line, then the shape and the share, then the spread.
            let (head, shape) = title.split_once(": ").map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((title.clone(), String::new()));
            let parts: Vec<&str> = sub.split(" · ").collect();
            let l2 = std::iter::once(shape.as_str()).chain(parts.first().copied()).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
            let l3 = parts[1.min(parts.len())..].join(" · ");
            let chip_w = if self.stale.get(&id).is_some() { 46.0 } else { 0.0 };
            let id_w = p.layout_no_wrap(tag.clone(), egui::FontId::proportional(10.5), pal.muted).size().x;
            let f13 = egui::FontId::proportional(13.5);
            let f12 = egui::FontId::proportional(12.0);
            p.text(pos2(rect.left() + 22.0, rect.top() + 4.0), egui::Align2::LEFT_TOP, fit(p, &head, &f13, rect.width() - 34.0 - id_w), f13.clone(), pal.ink);
            p.text(pos2(rect.left() + 22.0, rect.top() + 23.0), egui::Align2::LEFT_TOP, fit(p, &l2, &f12, rect.width() - 28.0), f12.clone(), pal.muted);
            p.text(pos2(rect.left() + 22.0, rect.top() + 41.0), egui::Align2::LEFT_TOP, fit(p, &l3, &f12, rect.width() - 34.0 - chip_w), f12, pal.muted);
            let _ = room;
            return resp.clicked().then_some(id);
        }
        let sub = invntr_registry_core::typeset::plain_basic(&sub);
        let sub: String = if sub.chars().count() > room { format!("{}...", sub.chars().take(room.saturating_sub(3)).collect::<String>()) } else { sub };
        p.text(pos2(rect.left() + 22.0, rect.top() + 23.0), egui::Align2::LEFT_TOP, sub, egui::FontId::proportional(12.0), if dot == pal.bad { pal.bad } else { pal.muted });
        let resp = match self.stale.get(&id) {
            Some(v) => resp.on_hover_text(stale::explain(r, v, self.lab.manifests.get(instrument).and_then(|m| m["version"].as_str())).1.join("\n")),
            None => resp,
        };
        resp.clicked().then_some(id)
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let shown = self.shown.clone();
        let now = ui.input(|i| i.time);
        match shown {
            Shown::Scene(name, hash) => {
                let Some(scene) = self.scene(&hash) else {
                    ui.label("The scene could not be read.");
                    return;
                };
                let resp = ui.allocate_rect(rect, Sense::click_and_drag());
                let shift = ui.input(|i| i.modifiers.shift);
                if resp.dragged_by(egui::PointerButton::Primary) && !shift {
                    let d = resp.drag_delta();
                    self.camera.orbit(d.x, d.y);
                }
                if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) || (shift && resp.dragged_by(egui::PointerButton::Primary)) {
                    let d = resp.drag_delta();
                    self.camera.shift(d.x, d.y, rect.height());
                }
                if resp.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll != 0.0 {
                        self.camera.zoom((-scroll * 0.002).exp());
                    }
                }
                if resp.double_clicked() {
                    self.camera = Camera::default();
                    self.fit_pending = true;
                }
                if self.fit_pending {
                    if let Some((lo, hi)) = scene.bounds() {
                        let mut to = self.camera;
                        if self.follower.on {
                            // The part fits in the room above the ticker, centred there.
                            to = follow::fit_above(&to, lo, hi, rect.width(), rect.height(), self.ticker_height(ui, rect));
                        } else {
                            to.fit(lo, hi, rect.width() / rect.height().max(1.0));
                        }
                        if self.fly_next {
                            // Following: the camera flies onto the new scene.
                            self.camera = follow::fly_from(&to);
                            self.fly = Some((self.camera, to, now));
                        } else {
                            self.camera = to;
                        }
                    }
                    self.fit_pending = false;
                    self.fly_next = false;
                }
                if let Some((a, b, t0)) = self.fly {
                    let t = ((now - t0) / FLY_S) as f32;
                    self.camera = follow::tween(&a, &b, t);
                    if t >= 1.0 {
                        self.fly = None;
                    }
                } else if self.spinning(now) {
                    // The recording look turns the part slowly while nobody touches it.
                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                    self.camera.azimuth -= SPIN_DEG_S * dt;
                }
                let ppp = ui.ctx().pixels_per_point();
                let size = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
                if self.gpu {
                    let names: Vec<String> = scene.meshes.iter().map(|m| m.name.clone()).collect();
                    let highlight = self.highlight.as_ref().map(|(h, _)| crate::render::highlight_mask(&names, h)).unwrap_or([0; 8]);
                    let bg = if present::dark() { dark_bg() } else { BG };
                    if self.holo_shown.0 != hash {
                        self.holo_shown = (hash.clone(), now);
                    }
                    let clock = self.style.is_holo().then(|| [now as f32, (now - self.holo_shown.1) as f32]);
                    // The corner caption names the run: "Acoustic levitator r0011", else the scene's file.
                    let caption = self.selected.as_deref().and_then(|id| {
                        let r = self.run(id)?;
                        let inst = r["instrument"].as_str()?;
                        let t = self.lab.manifests.get(inst).and_then(|m| m["present"]["title"].as_str()).unwrap_or(inst);
                        Some(format!("{t}  {id}"))
                    }).or_else(|| Some(name.clone()));
                    let hud_top = (34.0 * ppp).round() as u32;
                    ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, ViewCallback { key: hash.clone(), scene: scene.clone(), camera: self.camera, size, highlight, style: self.style, bg, clock, caption, hud_top }));
                } else {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "No GPU: 3D needs the wgpu renderer", egui::FontId::proportional(16.0), Color32::DARK_RED);
                }
                self.overlay(ui, rect, &scene, &name);
            }
            Shown::Image(_, hash) => {
                if let Some(tex) = self.image(ui.ctx(), &hash) {
                    let s = tex.size_vec2();
                    // While following, the picture sits above the ticker.
                    let room = if self.follower.on { Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - self.ticker_height(ui, rect))) } else { rect };
                    let k = (room.width() / s.x).min(room.height() / s.y).min(2.0);
                    let r = Rect::from_center_size(room.center(), s * k);
                    ui.allocate_rect(rect, Sense::hover());
                    ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
            Shown::Sweep(id) => {
                let Some(r) = self.sweep_record(&id) else { return };
                let members = self.sweep_members(&id);
                let pal = present::pal();
                let col = sweep::collected(&r);
                let manifest = self.lab.manifests.get(r["of"].as_str().unwrap_or("")).cloned();
                let mut body = rect;
                if r["live"] == true {
                    // A sweep still running: say so, and which reading is drawn until its own record says.
                    let (label, _) = col.first().map(|c| sweep::label_unit(c, manifest.as_ref())).unwrap_or_default();
                    let v = &r["values"];
                    let of = v["members"].as_u64().map(|n| format!(" of {n}")).unwrap_or_default();
                    let head = format!("Sweep {id} running: {}{of} runs landed", v["landed"]);
                    let sub = format!("{label}, as each run lands (the sweep's own record says what it collects when it ends)");
                    let big = if self.present { 22.0 } else { 16.0 };
                    let p = ui.painter_at(rect);
                    p.text(rect.min + vec2(18.0, 12.0), egui::Align2::LEFT_TOP, head, egui::FontId::proportional(big), pal.accent);
                    p.text(rect.min + vec2(18.0, 16.0 + big), egui::Align2::LEFT_TOP, sub, egui::FontId::proportional(12.5), pal.muted);
                    body = Rect::from_min_max(rect.min + vec2(0.0, 30.0 + big), rect.max);
                } else if col.len() > 1 {
                    // One reading at a time.
                    let bar = Rect::from_min_size(rect.min + vec2(14.0, 10.0), vec2(rect.width() - 28.0, 26.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| ui.horizontal(|ui| {
                        for (i, c) in col.iter().enumerate() {
                            if ui.selectable_label(self.sweep_reading == i, sweep::label_unit(c, manifest.as_ref()).0).clicked() {
                                self.sweep_reading = i;
                            }
                        }
                    }));
                    body = Rect::from_min_max(rect.min + vec2(0.0, 36.0), rect.max);
                }
                if self.follower.on {
                    // Leave the ticker its corner.
                    body = Rect::from_min_max(body.min, pos2(body.max.x, body.max.y - self.ticker_height(ui, rect)));
                }
                let sel = self.selected.clone();
                let plot = sweep::Plot { r: &r, manifest: manifest.as_ref(), members: &members, reading: self.sweep_reading.min(col.len().saturating_sub(1)), selected: sel.as_deref(), ink: pal.ink, muted: pal.muted, grid: pal.grid, panel: pal.panel };
                if let Some(m) = plot.show(ui, body) {
                    self.select(&m);
                }
            }
            Shown::Card(id) => {
                ui.allocate_rect(rect, Sense::hover());
                if let Some(r) = self.run(&id).cloned() {
                    let mut body = rect;
                    if self.follower.on {
                        body = Rect::from_min_max(body.min, pos2(body.max.x, body.max.y - self.ticker_height(ui, rect)));
                    }
                    if let Some(go) = self.card(ui, body, &r) {
                        self.select(&go);
                    }
                }
            }
            Shown::Nothing => {
                ui.allocate_rect(rect, Sense::hover());
                let msg = if self.follower.on && self.selected.is_none() {
                    "Following the lab: each record appears here as it lands."
                } else if self.selected.is_some() {
                    "This run has no picture or 3D scene: its readings are on the right."
                } else {
                    "Pick a run on the left."
                };
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(if self.present { 20.0 } else { 15.0 }), present::pal().muted);
            }
        }
        if self.follower.on {
            self.draw_ticker(ui, rect);
        }
    }

    /// The part turns slowly in the recording look while following runs undisturbed.
    fn spinning(&self, now: f64) -> bool {
        self.present && self.follower.on && !self.follower.paused(now) && self.fly.is_none()
    }

    /// Named views, the legend and an axis triad over the 3D picture.
    fn overlay(&mut self, ui: &mut egui::Ui, rect: Rect, scene: &Scene, name: &str) {
        let bar_rect = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(rect.width() - 20.0, 26.0));
        // The recording look: no buttons, no help line, no triad; the legend stays (it is data).
        let chrome = !self.present;
        if chrome { ui.scope_builder(egui::UiBuilder::new().max_rect(bar_rect), |ui| ui.horizontal(|ui| {
            for v in ["iso", "front", "top", "right", "back", "bottom", "left"] {
                if ui.small_button(v).clicked() {
                    if let Some(c) = Camera::preset(v) {
                        self.camera = c;
                        self.fit_pending = true;
                    }
                }
            }
            ui.separator();
            for (label, st) in [("studio", crate::render::Style::Studio), ("hologram", crate::render::Style::Hologram), ("gate", crate::render::Style::Gate)] {
                if ui.selectable_label(self.style == st, label).clicked() {
                    self.style = st;
                }
            }
            let _ = name;
        })); }
        let p = ui.painter_at(rect);
        if let Some((part, fields)) = &self.highlight {
            // The picked part's row, over the picture.
            let lit = scene.meshes.iter().filter(|m| m.name.to_lowercase().starts_with(&part.to_lowercase())).count();
            let f = egui::FontId::proportional(12.5);
            let lines: Vec<String> = fields.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            let w = lines.iter().map(|l| l.len()).max().unwrap_or(10).max(part.len()) as f32 * 6.6 + 24.0;
            let h = 26.0 + 17.0 * lines.len() as f32 + 18.0;
            let r0 = Rect::from_min_size(rect.min + vec2(12.0, 44.0), vec2(w.min(rect.width() - 24.0), h));
            let pl = present::pal();
            let (fill, edge, head, body) = if present::dark() { (pl.card.gamma_multiply(0.94), pl.accent, pl.accent, pl.ink) } else { (Color32::from_rgba_unmultiplied(255, 255, 255, 235), Color32::from_rgb(20, 90, 230), Color32::from_rgb(20, 70, 190), Color32::from_gray(35)) };
            p.rect_filled(r0, 6.0, fill);
            p.rect_stroke(r0, 6.0, Stroke::new(1.5, edge), egui::StrokeKind::Inside);
            p.text(r0.min + vec2(10.0, 8.0), egui::Align2::LEFT_TOP, part, egui::FontId::proportional(14.5), head);
            for (i, l) in lines.iter().enumerate() {
                p.text(r0.min + vec2(10.0, 28.0 + 17.0 * i as f32), egui::Align2::LEFT_TOP, l, f.clone(), body);
            }
            let note = if lit == 0 { "not drawn in this scene".to_string() } else { format!("{lit} mesh{} lit up", if lit == 1 { "" } else { "es" }) };
            p.text(pos2(r0.min.x + 10.0, r0.max.y - 16.0), egui::Align2::LEFT_TOP, note, egui::FontId::proportional(11.0), Color32::from_gray(110));
        }
        if chrome { p.text(pos2(rect.center().x, rect.bottom() - 14.0), egui::Align2::CENTER_CENTER, format!("{name}  -  {} triangles  -  units: {}  -  drag: turn   shift or right drag: pan   scroll: zoom   double-click: reset", scene.triangle_count(), if scene.unit.is_empty() { "-".to_string() } else { invntr_registry_core::typeset::unit(&scene.unit) }), egui::FontId::proportional(11.0), Color32::from_gray(110)); }
        if let Some(lg) = &scene.legend {
            let (w, h) = (16.0, (rect.height() * 0.40).min(240.0));
            let x = rect.right() - 120.0;
            let y0 = rect.top() + if chrome { 78.0 } else { 52.0 };
            let dark = present::dark();
            let back = if present::gate() { Color32::from_rgba_unmultiplied(16, 18, 30, 215) } else if dark { Color32::from_rgba_unmultiplied(8, 20, 27, 215) } else { Color32::from_rgba_unmultiplied(255, 255, 255, 225) };
            // The title may be longer than the scale is wide: the box grows left to hold it.
            let title_w = p.layout_no_wrap(lg.title.clone(), egui::FontId::proportional(12.0), Color32::WHITE).size().x;
            let left = (rect.right() - 22.0 - title_w).min(x - 14.0).max(rect.left() + 10.0);
            p.rect_filled(Rect::from_min_max(pos2(left, y0 - 34.0), pos2(rect.right() - 10.0, y0 + h + 14.0)), 6.0, back);
            let bands = lg.bands.max(2);
            for i in 0..bands {
                let t = (f64::from(i) + 0.5) / f64::from(bands);
                let c = bench_scene::band_color(t, bands);
                let yb = y0 + h - h * (i + 1) as f32 / bands as f32;
                p.rect_filled(Rect::from_min_size(pos2(x, yb), vec2(w, h / bands as f32 + 0.5)), 0.0, Color32::from_rgb(c[0], c[1], c[2]));
            }
            p.rect_stroke(Rect::from_min_size(pos2(x, y0), vec2(w, h)), 0.0, Stroke::new(1.0, Color32::from_gray(80)), egui::StrokeKind::Outside);
            let f = egui::FontId::proportional(12.0);
            let tc = if dark { present::pal().ink } else { Color32::from_gray(30) };
            p.text(pos2(x + w + 4.0, y0), egui::Align2::LEFT_CENTER, present::fmt_num(lg.max, 4), f.clone(), tc);
            p.text(pos2(x + w + 4.0, y0 + h), egui::Align2::LEFT_CENTER, present::fmt_num(lg.min, 4), f.clone(), tc);
            p.text(pos2(left + 8.0, y0 - 12.0), egui::Align2::LEFT_BOTTOM, &lg.title, f, tc);
        }
        // Triad: world X (red), Y (green), Z (blue) as the camera sees them.
        if !chrome {
            return;
        }
        let (_t, r, u) = self.camera.basis();
        let o = pos2(rect.left() + 46.0, rect.bottom() - 46.0);
        for (axis, col, label) in [([1.0, 0.0, 0.0], Color32::from_rgb(200, 50, 40), "X"), ([0.0, 1.0, 0.0], Color32::from_rgb(40, 150, 60), "Y"), ([0.0, 0.0, 1.0], Color32::from_rgb(40, 90, 210), "Z")] {
            let d = Vec2::new(axis[0] * r[0] + axis[1] * r[1] + axis[2] * r[2], -(axis[0] * u[0] + axis[1] * u[1] + axis[2] * u[2])) * 30.0;
            p.line_segment([o, o + d], Stroke::new(2.0, col));
            p.text(o + d * 1.25, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), col);
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let pal = present::pal();
        let Some(id) = self.selected.clone() else {
            ui.label(if self.follower.on { "Following: waiting for the first record." } else { "No run selected." });
            return;
        };
        if self.is_live(&id) {
            self.live_inspector(ui, &id);
            return;
        }
        let Some(r) = self.run(&id).cloned() else { return };
        if matches!(r["kind"].as_str(), Some("claim") | Some("review")) {
            self.verdict_inspector(ui, &r);
            return;
        }
        if sweep::is_sweep(&r) {
            self.sweep_inspector(ui, &id, &r);
            return;
        }
        let instrument = r["instrument"].as_str().unwrap_or("").to_string();
        let present = self.lab.manifest(&instrument).map(|m| m["present"].clone()).filter(Value::is_object);
        let values = r["values"].clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            ui.add_space(4.0);
            let title = present.as_ref().and_then(|p| p["title"].as_str()).unwrap_or(&instrument).to_string();
            ui.add(egui::Label::new(RichText::new(title).size(21.0).strong().color(pal.ink)).wrap());
            ui.label(RichText::new(run_tag(&r)).size(11.5).color(pal.muted));
            if let Some(sw) = r["sweep"].as_str().and_then(|s| self.run(s)).cloned() {
                // A member: which sweep, which draw, and the way back.
                let n = sw["values"]["table"][id.as_str()]["n"].as_u64();
                let text = format!("{} of {}: {}  ›", n.map(|n| format!("Draw {n}")).unwrap_or("A member".into()), sw["values"]["members"], sweep::title(&sw, self.lab.manifests.get(sw["of"].as_str().unwrap_or(""))));
                let text = text.replace("  ›", "  (open the sweep)");
                if ui.add(egui::Label::new(RichText::new(text).size(12.0).color(pal.accent)).wrap().sense(Sense::click())).on_hover_text("open the sweep").clicked() {
                    if let Some(s) = sw["id"].as_str() {
                        self.select(s);
                    }
                }
            }
            ui.add_space(8.0);
            self.stale_card(ui, &r);
            if let Some(e) = r["error"].as_str() {
                egui::Frame::new().fill(pal.bad_fill).inner_margin(10).corner_radius(8.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let f = follow::refusal(&r);
                    ui.label(RichText::new(format!("×  {}", if r["status"] == "ok" { "The run did not finish".to_string() } else { f.head.clone() })).size(15.0).strong().color(pal.bad));
                    ui.label(RichText::new(e).size(12.5).color(pal.ink));
                    if let Some(fix) = f.fix {
                        ui.label(RichText::new(format!("Fix: {fix}")).size(12.5).monospace().color(pal.ok));
                    }
                });
                ui.add_space(8.0);
            }
            match &present {
                Some(p) if r["error"].is_null() => {
                    present::verdict_card(ui, p, &values);
                    if p["key"].as_array().is_some_and(|k| !k.is_empty()) {
                        section(ui, "Key figures");
                        present::key_specs(ui, p, &values);
                    }
                    let current = self.highlight.as_ref().map(|(h, _)| h.clone());
                    let mut any_table = false;
                    for t in p["tables"].as_array().into_iter().flatten() {
                        if present::table_rows(t, &values).is_none() {
                            continue;
                        }
                        any_table = true;
                        section(ui, t["title"].as_str().unwrap_or(""));
                        if let Some(pick) = present::table(ui, t, &values, current.as_deref()) {
                            self.highlight = if current.as_deref() == Some(pick.0.as_str()) { None } else { Some(pick) };
                        }
                    }
                    if any_table && self.has_view(&r) {
                        ui.label(RichText::new("Click a row to see that part in 3D.").size(11.0).color(pal.muted));
                    }
                    if let Some(levers) = p["levers"].as_array().filter(|l| !l.is_empty()) {
                        section(ui, "Try a change");
                        self.levers_form(ui, &id, &instrument, levers);
                    }
                    for n in p["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        ui.add_space(6.0);
                        ui.label(RichText::new(n).size(11.5).italics().color(pal.muted));
                    }
                    ui.add_space(14.0);
                    egui::CollapsingHeader::new(RichText::new("Details: every input, raw readings, files").size(12.5).color(pal.muted)).default_open(false).show(ui, |ui| {
                        self.details(ui, &id, &instrument, &r);
                    });
                }
                _ => {
                    self.warnings(ui, &r);
                    self.details(ui, &id, &instrument, &r);
                }
            }
        });
    }

    /// The kernel's word on a stale or unchecked run, in plain words; the hashes under Details.
    fn stale_card(&self, ui: &mut egui::Ui, r: &Value) {
        let pal = present::pal();
        let Some(v) = r["id"].as_str().and_then(|i| self.stale.get(i)) else { return };
        let name = if sweep::is_sweep(r) { r["of"].as_str() } else { r["instrument"].as_str() }.unwrap_or("");
        let (head, lines) = stale::explain(r, v, self.lab.manifests.get(name).and_then(|m| m["version"].as_str()));
        let (fill, ink) = match v.mark {
            Mark::Stale => (pal.stale_fill, pal.stale),
            Mark::Unknown => (pal.unknown_fill, pal.muted),
        };
        egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 9)).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(head.clone()).size(14.0).strong().color(ink)).wrap());
            for l in lines.iter().take(8) {
                ui.add(egui::Label::new(RichText::new(format!("•  {l}")).size(12.5).color(pal.ink)).wrap());
            }
            if lines.len() > 8 {
                ui.label(RichText::new(format!("and {} more reasons", lines.len() - 8)).size(12.0).color(pal.muted));
            }
            if v.mark == Mark::Stale {
                ui.label(RichText::new("\"Stale\" means the instrument's files changed, not that the numbers did: a replay tells.").size(11.0).italics().color(pal.muted));
            }
            egui::CollapsingHeader::new(RichText::new("as the kernel put it").size(11.0).color(pal.muted)).id_salt(("stale-raw", r["id"].as_str())).default_open(false).show(ui, |ui| {
                for x in &v.reasons {
                    ui.add(egui::Label::new(RichText::new(x).size(11.0).monospace().color(pal.muted)).wrap());
                }
            });
        });
        ui.add_space(8.0);
    }

    /// A sweep: its question, the share meeting the criterion, failures, statistics; the AI's
    /// spec and raw readings folded.
    fn sweep_inspector(&mut self, ui: &mut egui::Ui, id: &str, r: &Value) {
        let pal = present::pal();
        let manifest = self.lab.manifests.get(r["of"].as_str().unwrap_or("")).cloned();
        let members = self.sweep_members(id);
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(sweep::title(r, manifest.as_ref())).size(20.0).strong().color(pal.ink)).wrap());
            let mut tag = format!("{}  ·  {} runs of {}", id, r["values"]["members"], r["of"].as_str().unwrap_or("?"));
            if let Some(v) = r["swept_version"].as_str() {
                tag += &format!(" {v}");
            }
            if let Some(d) = r["duration_s"].as_f64() {
                tag += &format!("  ·  {} s", present::fmt_num(d, 2));
            }
            ui.label(RichText::new(tag).size(11.5).color(pal.muted));
            ui.add_space(8.0);
            self.stale_card(ui, r);
            clicked = sweep::inspector(ui, r, manifest.as_ref(), &members, &pal);
            ui.add_space(14.0);
            egui::CollapsingHeader::new(RichText::new("Details: the sweep as the AI wrote it, raw readings, files").size(12.5).color(pal.muted)).default_open(false).show(ui, |ui| {
                egui::CollapsingHeader::new("Inputs").default_open(true).show(ui, |ui| {
                    if let Some(m) = r["inputs"].as_object() {
                        tree(ui, m, 0, None);
                    }
                });
                egui::CollapsingHeader::new("Readings").default_open(false).show(ui, |ui| {
                    if let Some(m) = r["values"].as_object() {
                        let rest: Map<String, Value> = m.iter().filter(|(k, _)| k.as_str() != "table").map(|(k, v)| (k.clone(), v.clone())).collect();
                        tree(ui, &rest, 1, None);
                        ui.label(RichText::new(format!("table: one row per member ({} rows), also as table.csv", m.get("table").and_then(Value::as_object).map_or(0, Map::len))).weak());
                    }
                });
                egui::CollapsingHeader::new("Files").default_open(true).show(ui, |ui| {
                    for (name, _) in r["files"].as_object().into_iter().flatten() {
                        ui.label(name);
                    }
                });
            });
        });
        if let Some(m) = clicked {
            self.select(&m);
        }
    }

    /// What the instrument says not to trust, where it can't be missed (runs without a verdict).
    fn warnings(&self, ui: &mut egui::Ui, r: &Value) {
        let mut warn: Vec<String> = vec![];
        for w in [&r["values"]["warnings"], &r["values"]["summary"]["warnings"]] {
            warn.extend(w.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)));
        }
        if let Some(c) = r["values"]["summary"]["convergence"].as_object() {
            let st = c.get("status").and_then(Value::as_str).unwrap_or("");
            let reason = c.get("reason").and_then(Value::as_str).unwrap_or("");
            if st != "converged" && !warn.iter().any(|w| w.contains(reason)) {
                warn.push(format!("mesh {st}: {reason}"));
            }
        }
        if r["values"]["converged"] == false {
            warn.push("the fit did not converge".into());
        }
        for w in &warn {
            let pal = present::pal();
            egui::Frame::new().fill(pal.warn_fill).inner_margin(8).corner_radius(6.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(w).size(12.5).color(pal.warn));
            });
            ui.add_space(4.0);
        }
    }

    /// Every input (editable), the raw readings, the files: what the AI works from.
    fn details(&mut self, ui: &mut egui::Ui, id: &str, instrument: &str, r: &Value) {
        egui::CollapsingHeader::new("Inputs").default_open(true).show(ui, |ui| self.inputs_form(ui, id, instrument));
        egui::CollapsingHeader::new("Readings").default_open(true).show(ui, |ui| {
            if let Some(v) = r["values"].as_object() {
                let current = self.highlight.as_ref().map(|(h, _)| h.clone());
                if let Some(pick) = tree(ui, v, 0, current.as_deref()) {
                    self.highlight = if current.as_deref() == Some(pick.0.as_str()) { None } else { Some(pick) };
                }
            } else {
                ui.label("none");
            }
        });
        egui::CollapsingHeader::new("Files").default_open(true).show(ui, |ui| {
            for (name, h) in r["files"].as_object().into_iter().flatten() {
                let h = h.as_str().unwrap_or("").to_string();
                let viewable = name.ends_with(".glb") || name.ends_with(".png");
                let current = matches!(&self.shown, Shown::Scene(_, x) | Shown::Image(_, x) if *x == h);
                if viewable {
                    if ui.selectable_label(current, name).clicked() {
                        self.shown = if name.ends_with(".glb") { Shown::Scene(name.clone(), h) } else { Shown::Image(name.clone(), h) };
                    }
                } else {
                    ui.label(name);
                }
            }
        });
    }

    /// The few inputs a person would change, labelled, and Run again.
    fn levers_form(&mut self, ui: &mut egui::Ui, id: &str, instrument: &str, levers: &[Value]) {
        let props = self.lab.manifest(instrument).and_then(|m| m["inputs"]["properties"].as_object().cloned()).unwrap_or_default();
        if let Some((_, inputs)) = self.edit.as_mut().filter(|(e, _)| e == id) {
            // Text levers (SMILES, a model) take the full width under their label.
            for l in levers {
                let Some(k) = l["key"].as_str() else { continue };
                if let Some(Value::String(text)) = inputs.get_mut(k) {
                    if props.get(k).is_some_and(|s| s.get("enum").is_some()) {
                        continue;
                    }
                    ui.label(RichText::new(l["label"].as_str().unwrap_or(k)).size(12.5).color(present::pal().muted));
                    let rows = text.lines().count().clamp(1, 8);
                    ui.add(egui::TextEdit::multiline(text).desired_rows(rows).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                    ui.add_space(6.0);
                }
            }
            egui::Grid::new("levers").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                for l in levers {
                    let Some(k) = l["key"].as_str() else { continue };
                    // A dotted key reaches into an object input (study.thickness).
                    if k.contains('.') {
                        let ptr = format!("/{}", k.replace('.', "/"));
                        let mut root = Value::Object(std::mem::take(inputs));
                        if let Some(v) = root.pointer_mut(&ptr) {
                            let schema = l.get("unit").map(|u| serde_json::json!({"unit": u})).unwrap_or(Value::Null);
                            field(ui, l["label"].as_str().unwrap_or(k), v, &schema, 0);
                        }
                        if let Value::Object(m) = root {
                            *inputs = m;
                        }
                        continue;
                    }
                    let mut schema = props.get(k).cloned().unwrap_or(Value::Null);
                    if let (Some(o), Some(u)) = (schema.as_object_mut(), l["unit"].as_str()) {
                        o.insert("unit".into(), Value::String(u.into()));
                    }
                    if !inputs.contains_key(k) {
                        if let Some(d) = schema.get("default") {
                            inputs.insert(k.to_string(), d.clone());
                        }
                    }
                    if let Some(v) = inputs.get_mut(k) {
                        if v.is_string() && schema.get("enum").is_none() {
                            continue;
                        }
                        field(ui, l["label"].as_str().unwrap_or(k), v, &schema, 0);
                    }
                }
            });
        }
        ui.add_space(4.0);
        self.run_again(ui, instrument);
    }

    fn run_again(&mut self, ui: &mut egui::Ui, instrument: &str) {
        let running = self.rerun.lock().ok().is_some_and(|r| r.as_ref().is_some_and(|r| !r.done));
        ui.horizontal(|ui| {
            let b = egui::Button::new(RichText::new("Run again with these inputs").color(Color32::WHITE)).fill(present::button_fill()).corner_radius(6.0);
            if ui.add_enabled(!running, b).clicked() {
                self.start_rerun(instrument.to_string());
            }
            if running {
                ui.spinner();
            }
        });
        if let Ok(g) = self.rerun.lock() {
            if let Some(r) = g.as_ref() {
                ui.label(RichText::new(&r.message).small().color(present::pal().muted));
            }
        }
    }

    fn inputs_form(&mut self, ui: &mut egui::Ui, id: &str, instrument: &str) {
        let manifest = self.lab.manifest(instrument);
        let props = manifest.as_ref().and_then(|m| m["inputs"]["properties"].as_object().cloned()).unwrap_or_default();
        let Some((eid, inputs)) = self.edit.as_mut() else { return };
        if eid != id {
            return;
        }
        egui::Grid::new("inputs").num_columns(2).striped(true).show(ui, |ui| {
            for (k, v) in inputs.iter_mut() {
                let schema = props.get(k).cloned().unwrap_or(Value::Null);
                field(ui, k, v, &schema, 0);
            }
        });
        self.run_again(ui, instrument);
    }

    fn start_rerun(&mut self, instrument: String) {
        if instrument == "sweep" {
            // A sweep is run again with `bench sweep`, by the AI; say so, and let a scripted run end.
            if let Ok(mut g) = self.rerun.lock() {
                *g = Some(Rerun { message: "a sweep is run again with bench sweep: ask the AI".into(), done: true, run: None });
            }
            return;
        }
        let Some((_, inputs)) = self.edit.clone() else { return };
        let bench = self.bench.clone();
        let mut args = vec!["run".to_string(), instrument];
        for (k, v) in &inputs {
            args.push(format!("{k}={}", serde_json::to_string(v).unwrap_or_default()));
        }
        let (root, inst) = (self.lab.root.clone(), self.lab.instruments.clone());
        let slot = self.rerun.clone();
        if let Ok(mut g) = slot.lock() {
            *g = Some(Rerun { message: "running...".into(), done: false, run: None });
        }
        std::thread::spawn(move || {
            let out = std::process::Command::new(&bench).args(&args).env("BENCH_LAB", &root).env("BENCH_INSTRUMENTS", &inst).output();
            let (message, run) = match out {
                Ok(o) => {
                    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
                    (format!("{} {}{}", v["run"].as_str().unwrap_or("?"), v["status"].as_str().unwrap_or("?"), v["error"].as_str().map(|e| format!(": {e}")).unwrap_or_default()), v["run"].as_str().map(String::from))
                }
                Err(e) => (format!("could not start {}: {e}", bench.display()), None),
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some(Rerun { message, done: true, run });
            }
        });
    }
}

/// Unix seconds now (journal records carry unix `time`).
fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// A rounded chip with a word in it ("HOLDS", "REFUSED").
fn word_chip(ui: &mut egui::Ui, word: &str, ink: Color32, fill: Color32, size: f32) {
    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, ink)).corner_radius(size * 0.6).inner_margin(egui::Margin::symmetric((size * 0.6) as i8, (size * 0.18) as i8)).show(ui, |ui| {
        ui.label(RichText::new(word).size(size).strong().color(ink));
    });
}

fn tone_color(t: Tone, pal: &present::Palette) -> Color32 {
    match t {
        Tone::Ok => pal.ok,
        Tone::Bad => pal.bad,
        Tone::Busy => pal.accent,
        Tone::Plain => pal.ink,
    }
}

impl BenchApp {
    fn ticker_font(&self) -> f32 {
        if self.present { 17.0 } else { 13.0 }
    }

    /// The ticker laid out for the middle `rect`: its lines (newest first: text, colour) and the
    /// box they sit in, bottom left. Fewer lines outside the recording look (the middle is narrow).
    fn ticker_layout(&self, ui: &egui::Ui, rect: Rect) -> (Vec<(std::sync::Arc<egui::Galley>, Color32)>, Rect) {
        let pal = present::pal();
        let p = ui.painter();
        let size = self.ticker_font();
        let wrap = (rect.width() - if self.present { 190.0 } else { 70.0 }).clamp(160.0, 980.0);
        let now = unix_now();
        let mut rows: Vec<(std::sync::Arc<egui::Galley>, Color32)> = vec![];
        if self.ticker.lines.is_empty() {
            let g = p.layout("Following the lab: each record it journals appears here as it lands.".to_string(), egui::FontId::proportional(size), pal.muted, wrap);
            rows.push((g, pal.muted));
        }
        let max = if self.present { 6 } else { 4 };
        for (k, (t, born, _)) in self.ticker.lines.iter().take(max).enumerate() {
            let c = tone_color(t.tone, &pal).gamma_multiply(follow::fade(now - born));
            let font = egui::FontId::proportional(if k == 0 { size + 1.0 } else { size });
            rows.push((p.layout(t.text.clone(), font, c, wrap), c));
        }
        let gap = 4.0;
        let h: f32 = rows.iter().map(|(g, _)| g.size().y + gap).sum::<f32>() - gap;
        let w = rows.iter().map(|(g, _)| g.size().x).fold(0.0, f32::max) + 20.0;
        let pad = vec2(12.0, 9.0);
        let bottom = rect.bottom() - if self.present { 16.0 } else { 12.0 };
        let back = Rect::from_min_size(pos2(rect.left() + 14.0, bottom - h - 2.0 * pad.y), vec2(w + 2.0 * pad.x, h + 2.0 * pad.y));
        (rows, back)
    }

    /// The room the ticker takes at the bottom of the middle.
    fn ticker_height(&self, ui: &egui::Ui, rect: Rect) -> f32 {
        let (_, back) = self.ticker_layout(ui, rect);
        rect.bottom() - back.top() + 6.0
    }

    /// One line per new record, newest on top, older lines fading; bottom left of the middle.
    fn draw_ticker(&self, ui: &mut egui::Ui, rect: Rect) {
        let pal = present::pal();
        let (rows, back) = self.ticker_layout(ui, rect);
        let p = ui.painter_at(rect);
        let size = self.ticker_font();
        let fill = if present::dark() { Color32::from_rgba_unmultiplied(4, 14, 20, 200) } else { Color32::from_rgba_unmultiplied(255, 255, 255, 215) };
        p.rect_filled(back, 8.0, fill);
        p.rect_stroke(back, 8.0, Stroke::new(1.0, pal.study_stroke), egui::StrokeKind::Inside);
        let mut y = back.top() + 9.0;
        for (g, c) in rows {
            let gh = g.size().y;
            p.circle_filled(pos2(back.left() + 18.0, y + size * 0.62), size * 0.24, c);
            p.galley(pos2(back.left() + 32.0, y), g, c);
            y += gh + 4.0;
        }
    }

    /// LIVE while following; PAUSED with the seconds left after a click or key.
    fn badge(&self, ui: &mut egui::Ui, now: f64) {
        if !self.follower.on {
            return;
        }
        let size = if self.present { 14.0 } else { 12.0 };
        let paused = self.follower.paused(now);
        let (text, fill) = if paused {
            (format!("PAUSED · following again in {:.0} s", self.follower.remaining(now).ceil()), Color32::from_rgb(176, 112, 0))
        } else {
            ("LIVE".to_string(), Color32::from_rgb(214, 40, 40))
        };
        egui::Frame::new().fill(fill).corner_radius(size).inner_margin(egui::Margin::symmetric(10, 3)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if !paused {
                    // A dot that breathes: the window is watching.
                    let (r, _) = ui.allocate_exact_size(vec2(size * 0.7, size), Sense::hover());
                    let a = 0.55 + 0.45 * (now * 3.0).sin().abs() as f32;
                    ui.painter().circle_filled(r.center(), size * 0.3, Color32::WHITE.gamma_multiply(a));
                }
                ui.label(RichText::new(text).size(size).strong().color(Color32::WHITE));
            });
        });
        if let Some(st) = &self.follower.study {
            ui.label(RichText::new(format!("study “{st}”")).size(size - 1.0).color(present::pal().muted));
        }
    }

    /// The top bar: the lab, how many records, LIVE.
    fn top_bar(&self, ui: &mut egui::Ui, now: f64) {
        let pal = present::pal();
        ui.horizontal(|ui| {
            if self.present {
                ui.add_space(6.0);
                ui.label(RichText::new("BENCH").size(17.0).strong().color(pal.accent));
                ui.label(RichText::new(self.lab.name()).size(13.5).color(pal.muted));
                ui.label(RichText::new(format!("{} records journalled", self.lab.journal.len())).size(13.5).color(pal.muted));
            } else {
                ui.strong("Invntr");
                ui.label(egui::RichText::new(format!("{} runs", self.lab.journal.len())).weak());
                if let Some(e) = &self.error {
                    ui.colored_label(Color32::from_rgb(170, 40, 30), e);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                self.badge(ui, now);
            });
        });
    }

    /// A record with nothing to draw, in words in the middle: a refused or failed run (with the
    /// kernel's fix), a claim (holds or fails, on which run and reading), a review (its verdicts).
    /// Returns a run to open when one is clicked.
    fn card(&mut self, ui: &mut egui::Ui, rect: Rect, r: &Value) -> Option<String> {
        let pal = present::pal();
        let k = if self.present { 1.2 } else { 1.0 };
        let s = |x: f32| x * k;
        let w = (rect.width() - 60.0).clamp(200.0, if self.present { 860.0 } else { 720.0 });
        let top = rect.top() + (rect.height() * 0.08).min(60.0);
        let inner = Rect::from_min_max(pos2(rect.center().x - w / 2.0, top), pos2(rect.center().x + w / 2.0, rect.bottom() - 10.0));
        let id = r["id"].as_str().unwrap_or("").to_string();
        let mut go = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            match r["kind"].as_str() {
                Some("claim") => {
                    let c = follow::claim(r);
                    let (word, ink, fill) = match c.holds {
                        Some(true) => ("HOLDS", pal.ok, pal.ok_fill),
                        Some(false) => ("FAILS", pal.bad, pal.bad_fill),
                        None => ("REFUSED", pal.bad, pal.bad_fill),
                    };
                    egui::Frame::new().fill(pal.card).stroke(Stroke::new(1.5, ink)).corner_radius(12.0).inner_margin(22).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("CLAIM {id}  ·  {}", r["study"].as_str().unwrap_or(""))).size(s(12.0)).strong().color(pal.muted));
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new(&c.text).size(s(22.0)).color(pal.ink)).wrap());
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            word_chip(ui, word, ink, fill, s(18.0));
                            ui.label(RichText::new(if c.holds.is_some() { "on the record, evaluated by the kernel when it was made" } else { "the kernel did not record it" }).size(s(12.5)).color(pal.muted));
                        });
                        ui.add_space(12.0);
                        if let Some(e) = &c.error {
                            ui.add(egui::Label::new(RichText::new(e).size(s(14.0)).color(pal.bad)).wrap());
                        } else {
                            let v = c.value.map(|v| follow::si(v, &c.unit, v, 4)).unwrap_or_default();
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(format!("{} of", c.reading)).size(s(14.5)).color(pal.muted));
                                if ui.add(egui::Label::new(RichText::new(&c.run).size(s(14.5)).underline().color(pal.accent)).sense(Sense::click())).on_hover_text("open the run").clicked() {
                                    go = Some(c.run.clone());
                                }
                                ui.label(RichText::new(format!("is {v}; the claim needs {}", c.bound)).size(s(14.5)).color(pal.ink));
                            });
                            if !c.unit_check.is_empty() {
                                ui.label(RichText::new(format!("unit check: {}", c.unit_check)).size(s(12.0)).color(pal.muted));
                            }
                        }
                    });
                }
                Some("review") => {
                    egui::Frame::new().fill(pal.card).stroke(Stroke::new(1.5, pal.study_stroke)).corner_radius(12.0).inner_margin(22).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("BLIND REVIEW {id}  ·  {}", r["study"].as_str().unwrap_or(""))).size(s(12.0)).strong().color(pal.muted));
                        ui.add_space(8.0);
                        if r["status"] != "ok" {
                            ui.add(egui::Label::new(RichText::new(format!("The review did not finish: {}", r["error"].as_str().unwrap_or(""))).size(s(16.0)).color(pal.bad)).wrap());
                            return;
                        }
                        let head = r["values"]["headline"].as_str().unwrap_or("A blind review of the study's claims");
                        ui.add(egui::Label::new(RichText::new(head).size(s(19.0)).color(pal.ink)).wrap());
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            for (w, n) in follow::review_counts(r) {
                                let (ink, fill) = verdict_colors(w, &pal);
                                word_chip(ui, &format!("{n} {w}"), ink, fill, s(15.0));
                            }
                        });
                        ui.add_space(12.0);
                        for (cid, text, verdict, summary, runs, checked) in follow::review_claims(r).into_iter().take(if self.present { 5 } else { 8 }) {
                            let (ink, _) = verdict_colors(&verdict, &pal);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(verdict.to_uppercase()).size(s(11.5)).strong().color(ink));
                                if ui.add(egui::Label::new(RichText::new(&cid).size(s(12.0)).color(pal.accent)).sense(Sense::click())).clicked() {
                                    go = Some(cid.clone());
                                }
                                ui.label(RichText::new(present::clip(&text, 90)).size(s(13.0)).color(pal.ink));
                            });
                            let mut tail = present::clip(&summary, 120);
                            if checked != "supported" && !checked.is_empty() {
                                tail = format!("{tail} ({checked} by the journal)");
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(s(14.0));
                                ui.label(RichText::new(tail).size(s(11.5)).color(pal.muted));
                                for x in runs.iter().take(4) {
                                    if ui.add(egui::Label::new(RichText::new(x).size(s(11.5)).underline().color(pal.accent)).sense(Sense::click())).on_hover_text("a run the reviewer made").clicked() {
                                        go = Some(x.clone());
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
                }
                _ => {
                    let f = follow::refusal(r);
                    let inst = if sweep::is_sweep(r) { r["of"].as_str() } else { r["instrument"].as_str() }.unwrap_or("?").to_string();
                    let title = self.lab.manifests.get(&inst).and_then(|m| m["present"]["title"].as_str()).unwrap_or(&inst).to_string();
                    egui::Frame::new().fill(pal.bad_fill).stroke(Stroke::new(1.5, pal.bad)).corner_radius(12.0).inner_margin(22).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("×  {}", f.head.to_uppercase())).size(s(15.0)).strong().color(pal.bad));
                        ui.label(RichText::new(format!("{id}  ·  {title} ({inst})")).size(s(12.5)).color(pal.muted));
                        ui.add_space(10.0);
                        ui.add(egui::Label::new(RichText::new(&f.what).size(s(22.0)).color(pal.ink)).wrap());
                        if let Some(fix) = &f.fix {
                            ui.add_space(14.0);
                            ui.label(RichText::new("THE KERNEL'S FIX").size(s(11.0)).strong().color(pal.muted));
                            egui::Frame::new().fill(pal.card).corner_radius(6.0).inner_margin(10).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(egui::Label::new(RichText::new(fix).monospace().size(s(17.0)).color(pal.ok)).wrap());
                            });
                        }
                        ui.add_space(12.0);
                        if f.what != f.message {
                            ui.add(egui::Label::new(RichText::new(&f.message).size(s(12.0)).color(pal.muted)).wrap());
                        }
                        if let Some(h) = &f.hint {
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(RichText::new(h).size(s(11.5)).italics().color(pal.muted)).wrap());
                        }
                    });
                }
            }
        });
        go
    }

    /// The unit check of each reference a run took (`units` in its record), one line each.
    fn units_lines(&self, ui: &mut egui::Ui, r: &Value, size: f32) {
        let pal = present::pal();
        let Some(us) = r["units"].as_array().filter(|a| !a.is_empty()) else { return };
        for u in us {
            let st = u["status"].as_str().unwrap_or("");
            let ink = match st {
                "checked" => pal.ok,
                "converted" => pal.accent,
                "refused" => pal.bad,
                _ => pal.muted,
            };
            let factor = u["factor"].as_f64().map(|f| format!(" ×{}", present::fmt_num(f, 4))).unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(st).size(size).strong().color(ink));
                ui.label(RichText::new(format!("{} ← {}{factor}", u["input"].as_str().unwrap_or("?"), u["ref"].as_str().unwrap_or("?"))).size(size).monospace().color(pal.ink));
            });
        }
    }

    /// The right side in the recording look: the record now shown, in a few large lines.
    fn present_panel(&mut self, ui: &mut egui::Ui) {
        let pal = present::pal();
        ui.add_space(14.0);
        let Some(id) = self.selected.clone() else {
            ui.label(RichText::new("Waiting for the AI").size(24.0).strong().color(pal.ink));
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new("Every record the lab journals appears here as it lands: runs, refusals, sweeps, claims.").size(14.0).color(pal.muted)).wrap());
            return;
        };
        let head = |ui: &mut egui::Ui, title: &str, tag: &str| {
            ui.add(egui::Label::new(RichText::new(title).size(23.0).strong().color(pal.ink)).wrap());
            ui.label(RichText::new(tag).size(13.0).color(pal.muted));
            ui.add_space(12.0);
        };
        let figure = |ui: &mut egui::Ui, label: &str, value: &str, ink: Color32| {
            // Labels holding a reading's key or a run id keep their case.
            let l = if label.contains('.') || label.contains(" r0") { label.to_string() } else { label.to_uppercase() };
            ui.label(RichText::new(l).size(11.5).strong().color(pal.muted));
            ui.add(egui::Label::new(RichText::new(value).size(26.0).color(ink)).wrap());
            ui.add_space(8.0);
        };
        if self.is_live(&id) {
            let Some(r) = self.sweep_record(&id) else { return };
            let m = self.lab.manifests.get(r["of"].as_str().unwrap_or("")).cloned();
            let title = m.as_ref().and_then(|m| m["present"]["title"].as_str()).unwrap_or(r["of"].as_str().unwrap_or("?")).to_string();
            head(ui, &format!("Sweep of {title}"), &format!("{id}  ·  running"));
            let v = &r["values"];
            let of = v["members"].as_u64().map(|n| format!(" of {n}")).unwrap_or_default();
            figure(ui, "runs landed", &format!("{}{of}", v["landed"]), pal.accent);
            let members = self.sweep_members(&id);
            if let Some(path) = sweep::collected(&r).first() {
                let (label, unit) = sweep::label_unit(path, m.as_ref());
                let xs: Vec<f64> = members.iter().flat_map(|m| m.readings.first().cloned().unwrap_or_default()).collect();
                if let (Some(lo), Some(hi)) = (xs.iter().cloned().reduce(f64::min), xs.iter().cloned().reduce(f64::max)) {
                    figure(ui, &format!("{label}, so far"), &format!("{} to {}", sweep::qty(lo, &unit, hi, 4), sweep::qty(hi, &unit, hi, 4)), pal.ink);
                }
            }
            if v["failed"].as_u64().unwrap_or(0) > 0 {
                figure(ui, "did not finish", &v["failed"].to_string(), pal.bad);
            }
            ui.add(egui::Label::new(RichText::new("Every dot is a journalled run. The sweep's statistics and criterion come with its own record, when it ends.").size(12.5).italics().color(pal.muted)).wrap());
            return;
        }
        let Some(r) = self.run(&id).cloned() else { return };
        let kind = r["kind"].as_str().unwrap_or("run");
        match kind {
            "claim" => {
                let c = follow::claim(&r);
                head(ui, "Claim", &format!("{id}  ·  {}", r["study"].as_str().unwrap_or("")));
                let (word, ink) = match c.holds {
                    Some(true) => ("Holds", pal.ok),
                    Some(false) => ("Fails", pal.bad),
                    None => ("Refused", pal.bad),
                };
                figure(ui, "on the record", word, ink);
                if let Some(v) = c.value {
                    figure(ui, &format!("{} of {}", c.reading, c.run), &follow::si(v, &c.unit, v, 4), pal.ink);
                }
                if !c.bound.is_empty() {
                    figure(ui, "the claim needs", &c.bound, pal.ink);
                }
            }
            "review" => {
                head(ui, "Blind review", &format!("{id}  ·  {}", r["study"].as_str().unwrap_or("")));
                for (w, n) in follow::review_counts(&r) {
                    let (ink, _) = verdict_colors(w, &pal);
                    figure(ui, w, &n.to_string(), ink);
                }
            }
            "sweep" if r["status"] == "ok" || !r["values"]["members"].is_null() => {
                let m = self.lab.manifests.get(r["of"].as_str().unwrap_or("")).cloned();
                head(ui, &sweep::title(&r, m.as_ref()), &format!("{id}  ·  {} runs of {}", r["values"]["members"], r["of"].as_str().unwrap_or("?")));
                let v = &r["values"];
                if let Some(f) = v["criterion"]["fraction"].as_f64() {
                    figure(ui, "meet the criterion", &sweep::pct(f), if f >= 0.9 { pal.ok } else { pal.warn });
                    for w in sweep::criterion_words(&r, m.as_ref()) {
                        ui.add(egui::Label::new(RichText::new(w).size(13.0).color(pal.muted)).wrap());
                    }
                    ui.add_space(8.0);
                }
                if let Some(path) = sweep::collected(&r).first() {
                    let st = &v["stats"][path.as_str()];
                    if let (Some(a), Some(b)) = (st["p5"].as_f64(), st["p95"].as_f64()) {
                        let (label, unit) = sweep::label_unit(path, m.as_ref());
                        figure(ui, &format!("{label}, 5 to 95 %"), &format!("{} to {}", sweep::qty(a, &unit, b, 4), sweep::qty(b, &unit, b, 4)), pal.ink);
                    }
                }
                figure(ui, "finished", &format!("{} of {}", v["completed"], v["members"]), pal.ink);
            }
            _ => {
                let inst = if kind == "sweep" { r["of"].as_str() } else { r["instrument"].as_str() }.unwrap_or("?").to_string();
                let m = self.lab.manifests.get(&inst).cloned();
                let p = m.as_ref().map(|m| m["present"].clone()).filter(Value::is_object);
                let title = p.as_ref().and_then(|p| p["title"].as_str()).unwrap_or(&inst).to_string();
                let dur = r["duration_s"].as_f64().map(|d| format!("  ·  {} s", present::fmt_num(d, 2))).unwrap_or_default();
                head(ui, &title, &format!("{id}  ·  {inst}{dur}"));
                if r["status"] != "ok" {
                    let f = follow::refusal(&r);
                    figure(ui, &f.head, if r["status"] == "failed" { "Failed" } else { "Refused" }, pal.bad);
                    if r["status"] != "failed" {
                        ui.add(egui::Label::new(RichText::new("Nothing ran: the kernel checks every input before an instrument starts.").size(13.5).color(pal.ink)).wrap());
                        ui.add_space(8.0);
                    }
                } else if let Some(p) = &p {
                    if let Some((ok, h, _)) = present::verdict(p, &r["values"]) {
                        ui.add(egui::Label::new(RichText::new(h).size(14.5).color(if ok { pal.ok } else { pal.bad })).wrap());
                        ui.add_space(10.0);
                    }
                    for spec in p["key"].as_array().into_iter().flatten().filter(|s| s["key"].as_str().and_then(|k| present::at(&r["values"], k)).is_some()).take(4) {
                        let x = present::at(&r["values"], spec["key"].as_str().unwrap_or("")).cloned().unwrap_or(Value::Null);
                        let unit = spec["unit"].as_str().map(|u| format!(" {u}")).unwrap_or_default();
                        figure(ui, spec["label"].as_str().unwrap_or(""), &format!("{}{unit}", present::show(&x, spec)), pal.ink);
                    }
                } else {
                    figure(ui, "reading", &headline(&r["values"]), pal.ink);
                }
                if r["units"].as_array().is_some_and(|a| !a.is_empty()) {
                    ui.add_space(4.0);
                    ui.label(RichText::new("UNITS OF THE NUMBERS IT TOOK").size(11.5).strong().color(pal.muted));
                    self.units_lines(ui, &r, 12.5);
                }
            }
        }
    }

    /// A claim or a review in the inspector: what it says, its verdict, the runs (click one),
    /// and its record under Details.
    fn verdict_inspector(&mut self, ui: &mut egui::Ui, r: &Value) {
        let pal = present::pal();
        let mut go = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            ui.add_space(4.0);
            let claim = r["kind"] == "claim";
            ui.add(egui::Label::new(RichText::new(if claim { "Claim" } else { "Blind review" }).size(21.0).strong().color(pal.ink)).wrap());
            ui.label(RichText::new(format!("{}  ·  study “{}”", run_tag(r), r["study"].as_str().unwrap_or(""))).size(11.5).color(pal.muted));
            ui.add_space(10.0);
            if claim {
                let c = follow::claim(r);
                ui.add(egui::Label::new(RichText::new(&c.text).size(15.0).color(pal.ink)).wrap());
                ui.add_space(8.0);
                let (word, ink, fill) = match c.holds {
                    Some(true) => ("HOLDS", pal.ok, pal.ok_fill),
                    Some(false) => ("FAILS", pal.bad, pal.bad_fill),
                    None => ("REFUSED", pal.bad, pal.bad_fill),
                };
                word_chip(ui, word, ink, fill, 14.0);
                section(ui, "On the record");
                if let Some(e) = &c.error {
                    ui.add(egui::Label::new(RichText::new(e).size(12.5).color(pal.bad)).wrap());
                }
                egui::Grid::new("claim").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("run").color(pal.muted));
                    if ui.add(egui::Label::new(RichText::new(&c.run).underline().color(pal.accent)).sense(Sense::click())).on_hover_text("open the run").clicked() {
                        go = Some(c.run.clone());
                    }
                    ui.end_row();
                    ui.label(RichText::new("reading").color(pal.muted));
                    ui.label(&c.reading);
                    ui.end_row();
                    if let Some(v) = c.value {
                        ui.label(RichText::new("value").color(pal.muted));
                        ui.label(follow::si(v, &c.unit, v, 5));
                        ui.end_row();
                    }
                    if !c.bound.is_empty() {
                        ui.label(RichText::new("bound").color(pal.muted));
                        ui.label(&c.bound);
                        ui.end_row();
                    }
                    if !c.unit_check.is_empty() {
                        ui.label(RichText::new("unit check").color(pal.muted));
                        ui.label(&c.unit_check);
                        ui.end_row();
                    }
                });
                if let Some(w) = r["values"]["unit_check"]["why"].as_str() {
                    ui.add(egui::Label::new(RichText::new(w).size(11.5).italics().color(pal.muted)).wrap());
                }
                if let Some(w) = r["values"]["warning"].as_str() {
                    ui.add(egui::Label::new(RichText::new(w).size(12.0).color(pal.warn)).wrap());
                }
            } else {
                if r["status"] != "ok" {
                    ui.add(egui::Label::new(RichText::new(format!("The review did not finish: {}", r["error"].as_str().unwrap_or(""))).size(13.0).color(pal.bad)).wrap());
                    if let Some(h) = r["hint"].as_str() {
                        ui.add(egui::Label::new(RichText::new(h).size(11.5).italics().color(pal.muted)).wrap());
                    }
                }
                if let Some(h) = r["values"]["headline"].as_str() {
                    ui.add(egui::Label::new(RichText::new(h).size(14.0).color(pal.ink)).wrap());
                    ui.add_space(8.0);
                }
                ui.horizontal_wrapped(|ui| {
                    for (w, n) in follow::review_counts(r) {
                        let (ink, fill) = verdict_colors(w, &pal);
                        word_chip(ui, &format!("{n} {w}"), ink, fill, 12.5);
                    }
                });
                for (cid, text, verdict, summary, runs, checked) in follow::review_claims(r) {
                    section(ui, &verdict);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(egui::Label::new(RichText::new(&cid).underline().color(pal.accent)).sense(Sense::click())).on_hover_text("open the claim").clicked() {
                            go = Some(cid.clone());
                        }
                        ui.add(egui::Label::new(RichText::new(&text).size(12.5).color(pal.ink)).wrap());
                    });
                    ui.add(egui::Label::new(RichText::new(&summary).size(12.0).color(pal.muted)).wrap());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("attack {checked} by the journal; its runs:")).size(11.5).color(pal.muted));
                        for x in &runs {
                            if ui.add(egui::Label::new(RichText::new(x).size(11.5).underline().color(pal.accent)).sense(Sense::click())).clicked() {
                                go = Some(x.clone());
                            }
                        }
                    });
                }
                if let Some(s) = r["review_study"].as_str() {
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(RichText::new(format!("The reviewer's runs are in the study “{s}”.")).size(11.5).italics().color(pal.muted)).wrap());
                }
            }
            ui.add_space(14.0);
            egui::CollapsingHeader::new(RichText::new("Details: the record as journalled").size(12.5).color(pal.muted)).default_open(false).show(ui, |ui| {
                if let Some(m) = r["inputs"].as_object() {
                    egui::CollapsingHeader::new("Inputs").default_open(true).show(ui, |ui| {
                        tree(ui, m, 1, None);
                    });
                }
                if let Some(m) = r["values"].as_object() {
                    egui::CollapsingHeader::new("Readings").default_open(false).show(ui, |ui| {
                        tree(ui, m, 1, None);
                    });
                }
            });
        });
        if let Some(g) = go {
            self.select(&g);
        }
    }

    /// A sweep still running, in the inspector.
    fn live_inspector(&mut self, ui: &mut egui::Ui, id: &str) {
        let pal = present::pal();
        let Some(r) = self.sweep_record(id) else { return };
        let m = self.lab.manifests.get(r["of"].as_str().unwrap_or("")).cloned();
        let members = self.sweep_members(id);
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            let title = m.as_ref().and_then(|m| m["present"]["title"].as_str()).unwrap_or(r["of"].as_str().unwrap_or("?")).to_string();
            ui.add(egui::Label::new(RichText::new(format!("Sweep of {title}")).size(20.0).strong().color(pal.ink)).wrap());
            let v = &r["values"];
            let of = v["members"].as_u64().map(|n| format!(" of {n}")).unwrap_or_default();
            ui.label(RichText::new(format!("{id}  ·  running: {}{of} runs landed, {} did not finish", v["landed"], v["failed"])).size(11.5).color(pal.muted));
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new("The kernel writes the sweep's record (what it varies and collects, its statistics, its criterion) when the last member ends. Until then the window shows each member as it lands; the varied inputs are those that differ between them.").size(12.0).italics().color(pal.muted)).wrap());
            section(ui, "Members so far");
            for mm in members.iter().rev().take(40) {
                let txt = format!("{}  {}", mm.id, mm.readings.first().and_then(|x| x.first()).map(|x| present::fmt_num(*x, 5)).unwrap_or_else(|| "did not finish".into()));
                if ui.add(egui::Label::new(RichText::new(txt).size(12.0).color(if mm.ok { pal.ink } else { pal.bad })).sense(Sense::click())).clicked() {
                    clicked = Some(mm.id.clone());
                }
            }
        });
        if let Some(c) = clicked {
            self.select(&c);
        }
    }

    /// Following, on every poll: the ticker's new lines (and admissions still waiting on the
    /// kernel's word), then what to show.
    fn follow_poll(&mut self, now: f64) {
        let now_unix = unix_now();
        let ctx = follow::Ctx { manifests: &self.lab.manifests, admissions: &self.lab.admissions, now_unix };
        let j = &self.lab.journal;
        for i in self.ticked.min(j.len())..j.len() {
            if let Some(t) = follow::tick(j, i, &ctx) {
                self.ticker.put(t, now_unix, i);
            }
        }
        self.ticked = j.len();
        for i in self.ticker.unsettled() {
            if let Some(t) = follow::tick(j, i, &ctx) {
                self.ticker.put(t, now_unix, i);
            }
        }
        if let Some(t) = self.follower.step(&self.lab.journal, &self.lab.studies, now) {
            self.follow_to(t);
        }
    }
}

/// A review verdict's colours (ink, fill).
fn verdict_colors(w: &str, pal: &present::Palette) -> (Color32, Color32) {
    match w {
        "survived" => (pal.ok, pal.ok_fill),
        "weakened" => (pal.warn, pal.warn_fill),
        "collapsed" | "unsupported" => (pal.bad, pal.bad_fill),
        _ => (pal.muted, pal.unknown_fill),
    }
}

/// `text` cut with "..." to fit `width` points in `font`.
fn fit(p: &egui::Painter, text: &str, font: &egui::FontId, width: f32) -> String {
    let w = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if w(text) <= width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().collect::<String>() + "...";
        if w(&s) <= width { lo = mid } else { hi = mid - 1 }
    }
    chars[..lo].iter().collect::<String>().trim_end().to_string() + "..."
}

/// The amber "stale" or grey "not checked" chip, right-aligned at `right`. Returns its left edge.
fn chip(p: &egui::Painter, right: Pos2, mark: Mark, small: bool) -> f32 {
    let pal = present::pal();
    let (text, fill, ink) = match mark {
        Mark::Stale => ("stale", pal.stale_fill, pal.stale),
        Mark::Unknown => ("not checked", pal.unknown_fill, pal.muted),
    };
    let f = egui::FontId::proportional(if small { 10.0 } else { 11.0 });
    let g = p.layout_no_wrap(text.to_string(), f, ink);
    let pad = vec2(6.0, 2.0);
    let r = Rect::from_min_size(pos2(right.x - g.size().x - 2.0 * pad.x, right.y - g.size().y / 2.0 - pad.y), g.size() + 2.0 * pad);
    p.rect_filled(r, 8.0, fill);
    p.galley(r.min + pad, g, ink);
    r.left()
}

/// A section heading in the inspector.
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(title.to_uppercase()).size(11.0).strong().color(present::pal().muted));
    ui.add_space(2.0);
}

/// The small grey line under a title: the run, what it came from, how long it took.
fn run_tag(r: &Value) -> String {
    let mut parts = vec![r["id"].as_str().unwrap_or("").to_string()];
    let from = sources(r);
    if !from.is_empty() {
        parts.push(format!("from {}", from.join(", ")));
    }
    if let Some(p) = r["parent"].as_str() {
        parts.push(format!("replay of {p}"));
    }
    if let Some(d) = r["duration_s"].as_f64() {
        parts.push(format!("{} s", present::fmt_num(d, 2)));
    }
    parts.join("  ·  ")
}

/// The runs a run's inputs take readings or files from (`@r0012:key`, `@r0012/file`).
fn sources(r: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for v in r["inputs"].as_object().into_iter().flat_map(|m| m.values()) {
        if let Some(s) = v.as_str().and_then(|s| s.strip_prefix('@')) {
            let id: String = s.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if !id.is_empty() && !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// A reading that is a table: an object of two or more rows, each an object of plain values (a
/// parts list, a joint budget).
fn as_table(o: &Map<String, Value>) -> Option<Vec<String>> {
    if o.len() < 2 || !o.values().all(|r| r.as_object().is_some_and(|f| !f.is_empty() && f.values().all(|x| !x.is_object() && !x.is_array()))) {
        return None;
    }
    let mut cols: Vec<String> = vec![];
    for r in o.values().filter_map(Value::as_object) {
        for k in r.keys() {
            // The row's name is its label already.
            if k != "name" && !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    Some(cols)
}

/// The first table row named `want`, anywhere in the readings, as a highlight.
fn find_row(v: &Value, want: &str) -> Option<(String, Vec<(String, String)>)> {
    let o = v.as_object()?;
    if let Some(cols) = as_table(o) {
        for (rk, row) in o {
            let row = row.as_object()?;
            if part_name(rk, row).eq_ignore_ascii_case(want) {
                return Some((part_name(rk, row), cols.iter().filter(|c| c.as_str() != "name").filter_map(|c| row.get(c).map(|x| (c.clone(), short(x)))).collect()));
            }
        }
    }
    o.values().find_map(|x| find_row(x, want))
}

/// A row name as the scene names its meshes ("J2_shoulder" is "J2 shoulder").
fn part_name(key: &str, row: &Map<String, Value>) -> String {
    row.get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| key.replace('_', " "))
}

/// The readings: nested objects fold, tables show as tables whose rows pick a part. Returns the
/// row clicked, if any: its part name and fields.
fn tree(ui: &mut egui::Ui, m: &Map<String, Value>, depth: usize, current: Option<&str>) -> Option<(String, Vec<(String, String)>)> {
    let mut picked = None;
    for (k, v) in m {
        match v {
            Value::Object(o) if depth < 3 => {
                if let Some(cols) = as_table(o) {
                    egui::CollapsingHeader::new(format!("{k}  ({} rows - click one to see it in 3D)", o.len())).id_salt((k, depth)).default_open(depth == 0).show(ui, |ui| {
                        egui::ScrollArea::horizontal().id_salt(("t", k, depth)).show(ui, |ui| {
                            egui::Grid::new(("grid", k, depth)).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
                                ui.label(egui::RichText::new("").strong());
                                for c in &cols {
                                    ui.label(egui::RichText::new(c).small().strong());
                                }
                                ui.end_row();
                                for (rk, row) in o {
                                    let Some(row) = row.as_object() else { continue };
                                    let name = part_name(rk, row);
                                    let bad = row.get("ok") == Some(&Value::Bool(false));
                                    let text = egui::RichText::new(&name).color(if bad { Color32::from_rgb(180, 40, 30) } else { ui.visuals().text_color() });
                                    if ui.selectable_label(current == Some(name.as_str()), text).clicked() {
                                        let fields = cols.iter().filter(|c| c.as_str() != "name").filter_map(|c| row.get(c).map(|x| (c.clone(), short(x)))).collect();
                                        picked = Some((name.clone(), fields));
                                    }
                                    for c in &cols {
                                        let x = row.get(c).unwrap_or(&Value::Null);
                                        let mut t = egui::RichText::new(short(x)).small();
                                        if c == "ok" || (c == "margin" && bad) {
                                            t = t.color(if bad { Color32::from_rgb(180, 40, 30) } else { Color32::from_rgb(30, 130, 60) });
                                        }
                                        ui.label(t);
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                    });
                } else {
                    egui::CollapsingHeader::new(k).id_salt((k, depth)).default_open(depth == 0 && o.len() <= 12).show(ui, |ui| {
                        if let Some(p) = tree(ui, o, depth + 1, current) {
                            picked = Some(p);
                        }
                    });
                }
            }
            _ => {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(k).weak());
                    ui.label(short(v));
                });
            }
        }
    }
    picked
}

impl eframe::App for BenchApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        let now = ctx.input(|i| i.time);
        if self.stale.poll() || (!self.stale.running() && !self.stale.ready) {
            self.stale.request(&self.bench, &self.lab.root, &self.lab.instruments);
            self.last_stale = now;
        }
        // A person's click, key or scroll pauses following for a few seconds.
        if self.follower.on {
            let touched = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. } | egui::Event::Key { pressed: true, .. } | egui::Event::MouseWheel { .. })));
            if touched {
                self.follower.touch(now);
                self.fly = None;
            }
        }
        let every = if self.follower.on { 0.25 } else { 0.7 };
        if now - self.last_poll > every {
            self.last_poll = now;
            let grew = self.lab.refresh();
            if grew {
                self.members.clear();
                self.live.clear();
                self.stale_due = true;
            }
            // Again when the journal grows (at most every 5 s while following: a sweep grows it
            // several times a second), and every half minute (instruments change too).
            if (self.stale_due && (!self.follower.on || now - self.last_stale > 5.0)) || now - self.last_stale > 30.0 {
                self.stale.request(&self.bench, &self.lab.root, &self.lab.instruments);
                self.last_stale = now;
                self.stale_due = false;
            }
            if self.follower.on {
                self.follow_poll(now);
            }
            // Follow a run the window started, as soon as the journal holds it (taken once).
            let target = self.rerun.lock().ok().and_then(|mut g| g.as_mut().and_then(|r| if r.done { r.run.take() } else { None }));
            if let Some(id) = target {
                if self.run(&id).is_some() {
                    self.select(&id);
                } else if let Ok(mut g) = self.rerun.lock() {
                    if let Some(r) = g.as_mut() {
                        r.run = Some(id);
                    }
                }
            }
        }
        // Smooth while something moves (the fly-in, the turntable, a fresh ticker line, the
        // pause countdown); otherwise a few looks a second.
        let fresh = self.ticker.lines.first().is_some_and(|(_, born, _)| unix_now() - born < 45.0);
        let moving = self.follower.on && (self.fly.is_some() || self.spinning(now) || self.follower.paused(now) || fresh);
        // The hologram styles move (scan band, pulses): smooth whenever one is on.
        let moving = moving || self.style.is_holo();
        ctx.request_repaint_after(std::time::Duration::from_millis(if moving { 33 } else if self.follower.on { 250 } else { 700 }));
        if let Some(sn) = self.snap.as_mut() {
            if self.frame > 10 && now - sn.last >= sn.every {
                sn.last = now;
                sn.n += 1;
                let path = sn.dir.join(format!("snap-{:04}-{}.png", sn.n, self.selected.clone().unwrap_or_else(|| "none".into())));
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Some(i) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                        if let Err(e) = i.save(&path) {
                            eprintln!("bench-view: snap {}: {e}", path.display());
                        }
                    }
                })));
            }
        }
        if self.frame == 3 {
            if let (Some(want), Some(id)) = (self.script_highlight.take(), self.selected.clone()) {
                let r = self.run(&id).cloned();
                let present = r.as_ref().and_then(|r| self.lab.manifest(r["instrument"].as_str().unwrap_or(""))).map(|m| m["present"].clone());
                self.highlight = r.as_ref().and_then(|r| present.as_ref().and_then(|p| present::find_row(p, &r["values"], &want)).or_else(|| find_row(&r["values"], &want)));
            }
        }
        if self.frame == 5 && (self.script_rerun || !self.script_sets.is_empty()) {
            if let Some((_, inputs)) = self.edit.as_mut() {
                for (path, v) in &self.script_sets {
                    set_path(inputs, path, v.clone());
                }
            }
            let instrument = self.selected.as_deref().and_then(|id| self.run(id)).and_then(|r| r["instrument"].as_str().map(String::from));
            if let (true, Some(i)) = (self.script_rerun, instrument) {
                self.start_rerun(i);
            }
        }
        // A scripted re-run: take the picture once its run is in the window.
        let waiting = (self.script_rerun && self.rerun.lock().ok().is_some_and(|g| g.as_ref().is_none_or(|r| !r.done || r.run.is_some())))
            || (self.screenshot.is_some() && !self.stale.ready);
        if waiting && self.frame >= 29 && self.frame < 3000 {
            self.frame = 29;
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        if let Some(path) = self.screenshot.clone() {
            if self.frame == 30 {
                let slot = self.shot_taken.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    let r = image::RgbaImage::from_raw(w as u32, h as u32, bytes).ok_or_else(|| "bad screenshot".to_string()).and_then(|i| i.save(&path).map_err(|e| e.to_string()));
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(r);
                    }
                })));
            }
            if self.frame < 30 {
                ctx.request_repaint();
            }
            let taken = self.shot_taken.lock().ok().and_then(|g| g.clone());
            if let Some(r) = taken {
                if let Err(e) = r {
                    eprintln!("bench-view: screenshot: {e}");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.frame >= 30 {
                ctx.request_repaint();
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The side panels follow the hologram style.
        let dark = self.style.is_holo();
        let gate = matches!(self.style, crate::render::Style::Gate);
        if dark != present::dark() || gate != present::gate() || self.frame <= 1 {
            present::set_dark(dark);
            present::set_gate(gate);
            let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            if gate {
                // Shrine gate: ink panels, wine for what is picked, rose for lines, blush for text.
                let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
                v.panel_fill = rgb([16, 18, 30]);
                v.window_fill = rgb([22, 20, 34]);
                v.extreme_bg_color = rgb([10, 11, 20]);
                v.faint_bg_color = rgb([28, 22, 36]);
                v.code_bg_color = rgb([28, 22, 36]);
                v.selection.bg_fill = rgb([88, 36, 48]);
                v.selection.stroke = Stroke::new(1.0, rgb([226, 211, 206]));
                v.hyperlink_color = rgb([197, 123, 113]);
                v.window_stroke = Stroke::new(1.0, rgb([60, 40, 52]));
                let blush = rgb([226, 211, 206]);
                let w = &mut v.widgets;
                w.noninteractive.bg_fill = rgb([16, 18, 30]);
                w.noninteractive.weak_bg_fill = rgb([16, 18, 30]);
                w.noninteractive.bg_stroke = Stroke::new(1.0, rgb([52, 36, 48]));
                w.noninteractive.fg_stroke = Stroke::new(1.0, rgb([200, 184, 180]));
                for (st, bg, line) in [(&mut w.inactive, [40, 28, 42], [70, 44, 56]), (&mut w.hovered, [64, 34, 46], [197, 123, 113]), (&mut w.active, [124, 45, 50], [226, 211, 206]), (&mut w.open, [45, 24, 39], [124, 45, 50])] {
                    st.bg_fill = rgb(bg);
                    st.weak_bg_fill = rgb(bg);
                    st.bg_stroke = Stroke::new(1.0, rgb(line));
                    st.fg_stroke = Stroke::new(1.0, blush);
                }
                v.override_text_color = None;
            } else if dark {
                v.panel_fill = Color32::from_rgb(8, 20, 27);
                v.window_fill = Color32::from_rgb(10, 24, 32);
                v.extreme_bg_color = Color32::from_rgb(4, 12, 18);
                v.faint_bg_color = Color32::from_rgb(14, 32, 42);
                v.selection.bg_fill = Color32::from_rgb(20, 80, 104);
                v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(79, 216, 255));
                v.hyperlink_color = Color32::from_rgb(79, 216, 255);
                v.override_text_color = None;
            }
            ui.ctx().set_visuals(v);
        }
        let now = ui.input(|i| i.time);
        egui::Panel::top("bench-top").show(ui, |ui| {
            if self.present {
                ui.add_space(4.0);
            }
            self.top_bar(ui, now);
            if self.present {
                ui.add_space(4.0);
            }
        });
        if self.present {
            // The recording look: no journal, a card on the right, the middle as large as it goes.
            let w = (ui.available_width() * 0.28).clamp(280.0, 460.0);
            egui::Panel::right("bench-card").default_size(w).size_range(w..=w).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_max_width(ui.available_width() - 8.0);
                    self.present_panel(ui);
                });
            });
            let bg = if present::dark() { { let d = dark_bg(); Color32::from_rgb(d[0], d[1], d[2]) } } else { Color32::from_rgb(BG[0], BG[1], BG[2]) };
            let bg = if matches!(self.shown, Shown::Sweep(_) | Shown::Card(_) | Shown::Nothing) { present::pal().panel } else { bg };
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bg)).show(ui, |ui| self.viewport(ui));
            return;
        }
        egui::Panel::left("bench-journal").default_size(340.0).size_range(220.0..=520.0).show(ui, |ui| self.journal_panel(ui));
        egui::Panel::right("bench-inspector").default_size(400.0).size_range(300.0..=720.0).show(ui, |ui| self.inspector(ui));
        let flat = matches!(self.shown, Shown::Sweep(_) | Shown::Card(_));
        let bg = if flat { present::pal().panel } else if present::dark() { { let d = dark_bg(); Color32::from_rgb(d[0], d[1], d[2]) } } else { Color32::from_rgb(BG[0], BG[1], BG[2]) };
        let bg = if flat && !present::dark() { Color32::from_rgb(244, 245, 243) } else { bg };
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bg)).show(ui, |ui| self.viewport(ui));
    }
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let root = arg(args, "--lab").map(PathBuf::from).or_else(|| std::env::var_os("INVNTR_LAB").or_else(|| std::env::var_os("BENCH_LAB")).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("lab"));
    let inst = arg(args, "--instruments").map(PathBuf::from).or_else(|| std::env::var_os("INVNTR_INSTRUMENTS").or_else(|| std::env::var_os("BENCH_INSTRUMENTS")).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("instruments"));
    let root = std::path::absolute(&root).map_err(|e| e.to_string())?;
    let inst = std::path::absolute(&inst).map_err(|e| e.to_string())?;
    let study = arg(args, "--follow-study").map(String::from);
    let follow_on = args.iter().any(|a| a == "--follow") || study.is_some();
    let present_on = args.iter().any(|a| a == "--present");
    // Following may start before the lab's first record: it waits for the journal.
    if !follow_on && !Path::new(&root).join("journal.jsonl").exists() {
        return Err(format!("no lab at {} (no journal.jsonl): pass --lab or set INVNTR_LAB, or --follow to wait for one", root.display()));
    }
    let select = arg(args, "--select").map(String::from);
    let select_given = select.is_some();
    let screenshot = arg(args, "--screenshot").map(PathBuf::from);
    let lab = Lab::open(root, inst);
    let sets: Vec<(String, Value)> = args
        .windows(2)
        .filter(|w| w[0] == "--set")
        .filter_map(|w| w[1].split_once('=').map(|(k, v)| (k.to_string(), serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_string())))))
        .collect();
    let rerun = args.iter().any(|a| a == "--rerun");
    let highlight = arg(args, "--highlight").map(String::from);
    let bench = stale::bench_program(arg(args, "--bench"));
    // Sweeps to show opened in the journal (`--open r0629`, repeatable).
    let open: Vec<String> = args.windows(2).filter(|w| w[0] == "--open").map(|w| w[1].clone()).collect();
    let style = match arg(args, "--style") {
        Some(s) => crate::render::Style::parse(s).ok_or_else(|| format!("unknown style {s}: studio, hologram or gate"))?,
        None if present_on => crate::render::Style::Hologram,
        None => crate::render::Style::Studio,
    };
    let size = match arg(args, "--size") {
        Some(s) => s.split_once('x').and_then(|(a, b)| Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?))).ok_or_else(|| format!("--size {s}: write WxH, e.g. 1280x720"))?,
        None if present_on => (1280.0, 720.0),
        None => (1440.0, 900.0),
    };
    let snap = match arg(args, "--snap-dir") {
        Some(d) => {
            std::fs::create_dir_all(d).map_err(|e| format!("--snap-dir {d}: {e}"))?;
            let every = arg(args, "--snap-every").and_then(|v| v.parse::<f64>().ok()).unwrap_or(2.0).max(0.2);
            Some(Snap { dir: PathBuf::from(d), every, last: 0.0, n: 0 })
        }
        None => None,
    };
    let title = if follow_on { format!("Invntr · following {}", lab.name()) } else { "Invntr".into() };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([size.0, size.1]).with_title(title),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Invntr", options, Box::new(move |cc| {
        if present_on && size.0 > 1280.0 {
            // The recording look is laid out for 1280 points across: a larger window is the
            // same picture, drawn larger (1920x1080 reads like 1280x720, sharper).
            cc.egui_ctx.set_zoom_factor(size.0 / 1280.0);
        }
        let mut app = BenchApp::new(cc, lab, select, screenshot);
        app.script_sets = sets;
        app.script_rerun = rerun;
        app.script_highlight = highlight;
        app.style = style;
        app.bench = bench;
        let open_given = open.clone();
        for s in open {
            app.open_sweeps.insert(s);
        }
        app.present = present_on;
        app.snap = snap;
        app.follower = follow::Follower::new(follow_on, study);
        if follow_on {
            // The ticker starts empty; the window shows the newest record (unless --select said).
            app.ticked = app.lab.journal.len();
            if app.selected.is_none() || !select_given {
                // Forget the window's own first pick (it may have opened a sweep's members).
                app.selected = None;
                app.shown = Shown::Nothing;
                app.open_sweeps.retain(|s| open_given.contains(s));
                if let Some(t) = app.follower.start(&app.lab.journal, &app.lab.studies) {
                    app.follow_to(t);
                }
            } else {
                app.follower.from = app.lab.journal.len();
            }
        }
        Ok(Box::new(app))
    })).map_err(|e| e.to_string())
}

#[allow(dead_code)]
fn _unused(_: Pos2) {}

/// The reading that says most about a run, for its journal line: a peak, a fit, a count; looked
/// for in the readings and one level down.
pub(crate) fn headline(v: &Value) -> String {
    // A design check: whether everything passes, and the tightest margin.
    if let Some(ok) = v["all_ok"].as_bool() {
        let n = v["warnings"].as_array().map_or(0, Vec::len);
        let m = v["min_torque_margin"].as_f64().map(|m| format!(", min margin {m:.2}")).unwrap_or_default();
        return if ok { format!("all checks pass{m}") } else { format!("{n} check{} fail{m}", if n == 1 { "" } else { "s" }) };
    }
    // An FEA run: the refined peak the part is judged by, as the mesh check reports it.
    if let Some(points) = v["summary"]["convergence"]["points"].as_array() {
        let pick = points.iter().find(|p| p["label"] == "peak away from supports").or_else(|| points.first());
        if let Some(p) = pick {
            if let Some(x) = p["values"].as_array().and_then(|a| a.last()) {
                return format!("peak {} ({})", short(x), p["status"].as_str().unwrap_or(""));
            }
        }
    }
    const PREFER: [&str; 13] = ["peakVonMises", "maxVonMisesFree", "maxVonMises", "max_deflection", "rss", "strouhal", "mw", "formula", "count", "points", "completed", "exit", "max_moment"];
    let top = v.as_object();
    let nested = top.into_iter().flat_map(|m| m.values()).filter_map(|x| x.as_object());
    let maps: Vec<&Map<String, Value>> = top.into_iter().chain(nested).collect();
    for k in PREFER {
        for m in &maps {
            if let Some(x) = m.get(k).filter(|x| x.is_number() || x.is_string()) {
                return format!("{k} {}", short(x));
            }
        }
    }
    maps.iter().flat_map(|m| m.iter()).find(|(_, x)| x.is_number()).map(|(k, x)| format!("{k} {}", short(x))).unwrap_or_default()
}

/// One input as a form row: numbers drag, choices drop down, text edits; an object opens into its
/// own rows; a short list edits as JSON, a long one (a profile's points) is summarised.
fn field(ui: &mut egui::Ui, key: &str, v: &mut Value, schema: &Value, depth: usize) {
    let unit = schema["unit"].as_str().map(|u| format!(" ({u})")).unwrap_or_default();
    let indent = "    ".repeat(depth);
    match v {
        Value::Object(m) if depth < 3 => {
            ui.label(egui::RichText::new(format!("{indent}{key}")).strong());
            ui.label("");
            ui.end_row();
            for (k, x) in m.iter_mut() {
                field(ui, k, x, &Value::Null, depth + 1);
            }
            return;
        }
        _ => {}
    }
    ui.label(format!("{indent}{key}{unit}"));
    match v {
        Value::Number(n) if schema["type"] == "integer" || n.is_i64() => {
            let mut x = n.as_i64().unwrap_or(0);
            if ui.add(egui::DragValue::new(&mut x)).changed() {
                *v = serde_json::json!(x);
            }
        }
        Value::Number(n) => {
            let mut x = n.as_f64().unwrap_or(0.0);
            let speed = (x.abs() * 0.01).max(1e-6);
            if ui.add(egui::DragValue::new(&mut x).speed(speed).max_decimals(9)).changed() {
                *v = serde_json::json!(x);
            }
        }
        Value::Bool(b) => {
            ui.checkbox(b, "");
        }
        Value::String(s) => {
            if let Some(opts) = schema["enum"].as_array() {
                egui::ComboBox::from_id_salt((key, depth)).selected_text(s.clone()).show_ui(ui, |ui| {
                    for o in opts.iter().filter_map(|o| o.as_str()) {
                        ui.selectable_value(s, o.to_string(), o);
                    }
                });
            } else if s.contains('\n') || s.len() > 40 {
                ui.add(egui::TextEdit::multiline(s).desired_rows(3).desired_width(200.0));
            } else {
                ui.add(egui::TextEdit::singleline(s).desired_width(200.0));
            }
        }
        Value::Array(a) if !a.is_empty() && a.len() <= 8 && a.iter().all(Value::is_number) => {
            // A short list of numbers (a pose, a point): one drag box each.
            ui.horizontal(|ui| {
                for x in a.iter_mut() {
                    let mut f = x.as_f64().unwrap_or(0.0);
                    let speed = (f.abs() * 0.01).max(0.1);
                    if ui.add(egui::DragValue::new(&mut f).speed(speed).max_decimals(6)).changed() {
                        *x = serde_json::json!(f);
                    }
                }
            });
        }
        other => {
            let text = serde_json::to_string(other).unwrap_or_default();
            if text.len() > 120 {
                let n = other.as_array().map(|a| a.len()).unwrap_or(0);
                let points = text.matches('[').count().saturating_sub(1);
                ui.label(egui::RichText::new(format!("{n} items, {points} lists, {} chars", text.len())).weak());
            } else {
                let mut t = text;
                if ui.add(egui::TextEdit::singleline(&mut t).desired_width(200.0).font(egui::TextStyle::Monospace)).changed() {
                    if let Ok(nv) = serde_json::from_str::<Value>(&t) {
                        *other = nv;
                    }
                }
            }
        }
    }
    ui.end_row();
}

/// Sets `a.b.c` in a JSON object (making objects on the way).
fn set_path(m: &mut Map<String, Value>, path: &str, v: Value) {
    let mut parts = path.split('.').peekable();
    let mut cur = m;
    while let Some(k) = parts.next() {
        if parts.peek().is_none() {
            cur.insert(k.to_string(), v);
            return;
        }
        let next = cur.entry(k.to_string()).or_insert_with(|| Value::Object(Map::new()));
        let Some(obj) = next.as_object_mut() else { return };
        cur = obj;
    }
}
