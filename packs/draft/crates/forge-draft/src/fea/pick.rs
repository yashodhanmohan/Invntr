//! Picking supports, loads, contact pairs and material zones on the drawing: the prompts FEA.SUPPORT,
//! FEA.LOAD, FEA.CONTACT and FEA.ZONE show when started without parameters (a button, a menu or
//! the command line). A click takes the study boundary edge nearest to it, a whole circle when the
//! loop is one; each machine ends by running its command with the parameters an agent would send,
//! so a study set up by hand and one set up over MCP are the same study.

use bench_draft_doc::EntityKind;
use bench_fea::Study;
use bench_draft_geom::Vec2;
use serde_json::{Value, json};

use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// A boundary piece a click can take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Segment(Vec2, Vec2),
    Circle(Vec2, f64),
}

impl Edge {
    fn distance(&self, p: Vec2) -> f64 {
        match *self {
            Edge::Segment(a, b) => p.dist(project(a, b, p)),
            Edge::Circle(c, r) => (p.dist(c) - r).abs(),
        }
    }
    /// The selector parameters for this edge (`segment` or `circle`).
    pub fn selector(&self) -> Value {
        match *self {
            Edge::Segment(a, b) => json!({ "segment": [[a.x, a.y], [b.x, b.y]] }),
            Edge::Circle(c, r) => json!({ "circle": { "center": [c.x, c.y], "radius": r } }),
        }
    }
    fn segments(&self) -> Vec<(Vec2, Vec2)> {
        match *self {
            Edge::Segment(a, b) => vec![(a, b)],
            Edge::Circle(c, r) => (0..48)
                .map(|i| {
                    let t = |k: usize| std::f64::consts::TAU * k as f64 / 48.0;
                    let at = |k: usize| Vec2::new(c.x + r * t(k).cos(), c.y + r * t(k).sin());
                    (at(i), at(i + 1))
                })
                .collect(),
        }
    }
    /// The edge as a band `w` wide (2D solids), so it shows over the outline it lies on.
    fn band(&self, w: f64) -> Vec<EntityKind> {
        let v3 = |p: Vec2| bench_draft_geom::Vec3::new(p.x, p.y, 0.0);
        self.segments()
            .into_iter()
            .filter_map(|(a, b)| {
                let d = b - a;
                let l = d.x.hypot(d.y);
                (l > 0.0).then(|| {
                    let n = Vec2::new(-d.y, d.x) * (0.5 * w / l);
                    EntityKind::Solid(bench_draft_doc::Solid { corners: [v3(a - n), v3(a + n), v3(b - n), v3(b + n)] })
                })
            })
            .collect()
    }
}

/// The point of segment `a`–`b` nearest `p`.
fn project(a: Vec2, b: Vec2, p: Vec2) -> Vec2 {
    let d = b - a;
    let l2 = d.x * d.x + d.y * d.y;
    if l2 <= 0.0 {
        return a;
    }
    let t = (((p.x - a.x) * d.x + (p.y - a.y) * d.y) / l2).clamp(0.0, 1.0);
    a + d * t
}

/// A loop that is a circle: at least 12 points, all at one distance from their centroid.
fn as_circle(lp: &[[f64; 2]]) -> Option<(Vec2, f64)> {
    if lp.len() < 12 {
        return None;
    }
    let n = lp.len() as f64;
    let c = Vec2::new(lp.iter().map(|q| q[0]).sum::<f64>() / n, lp.iter().map(|q| q[1]).sum::<f64>() / n);
    let r: Vec<f64> = lp.iter().map(|q| Vec2::new(q[0], q[1]).dist(c)).collect();
    let mean = r.iter().sum::<f64>() / n;
    (mean > 0.0 && r.iter().all(|ri| (ri - mean).abs() <= 1e-3 * mean)).then_some((c, mean))
}

/// Every boundary piece of the study: each loop's sides, or the loop itself when it is a circle.
pub fn edges(study: &Study) -> Vec<Edge> {
    let mut out = Vec::new();
    for lp in &study.loops {
        if let Some((c, r)) = as_circle(lp) {
            out.push(Edge::Circle(c, r));
            continue;
        }
        for (i, a) in lp.iter().enumerate() {
            let Some(b) = lp.get((i + 1) % lp.len()) else { continue };
            out.push(Edge::Segment(Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])));
        }
    }
    out
}

/// The boundary piece nearest `p`.
pub fn nearest(study: &Study, p: Vec2) -> Option<Edge> {
    edges(study).into_iter().min_by(|a, b| a.distance(p).total_cmp(&b.distance(p)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Support,
    Load,
    Contact,
    Zone,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Picking boundary edges (Enter ends; contact takes one per side).
    Pick,
    WindowFirst,
    WindowSecond(Vec2),
    Point,
    Type,
    Value,
    SpanFirst,
    SpanSecond(Vec2),
    ZoneMaterial,
}

/// The picking machine of one of the four commands.
pub struct PickM {
    kind: Kind,
    phase: Phase,
    /// Selector parameters picked so far.
    picked: Vec<Value>,
    /// The edges behind `picked` (`None` for windows and points), for the preview and the span.
    shapes: Vec<Option<Edge>>,
    /// Contact: the slave side, once picked.
    slave: Option<Value>,
    choice: String,
    value: Option<Value>,
    zone: Option<[Vec2; 2]>,
}

impl PickM {
    pub fn new(kind: Kind) -> Self {
        let phase = if kind == Kind::Zone { Phase::WindowFirst } else { Phase::Pick };
        let choice = match kind {
            Kind::Support => "Fixed",
            Kind::Load => "Pressure",
            _ => "",
        };
        PickM { kind, phase, picked: Vec::new(), shapes: Vec::new(), slave: None, choice: choice.into(), value: None, zone: None }
    }

    fn command(&self) -> &'static str {
        match self.kind {
            Kind::Support => "fea.support",
            Kind::Load => "fea.load",
            Kind::Contact => "fea.contact",
            Kind::Zone => "fea.zone",
        }
    }

    fn study(s: &Session) -> Option<&Study> {
        super::fea_of(s.state().ok()?).study.as_ref()
    }

    /// Take a selector (and the edge it came from); contact moves on after each side.
    fn take(&mut self, s: &mut Session, sel: Value, shape: Option<Edge>) -> Result<Step> {
        self.picked.push(sel);
        self.shapes.push(shape);
        self.phase = Phase::Pick;
        if self.kind == Kind::Contact {
            if self.slave.is_none() {
                self.slave = self.picked.pop();
                return Ok(Step::Continue);
            }
            return self.finish(s);
        }
        Ok(Step::Continue)
    }

    /// After the edges: the type, then the value, then (one straight edge) the span.
    fn after_pick(&mut self, s: &mut Session) -> Result<Step> {
        if self.picked.is_empty() {
            return Ok(Step::Cancel);
        }
        match self.kind {
            Kind::Support | Kind::Load => {
                self.phase = Phase::Type;
                Ok(Step::Continue)
            }
            _ => self.finish(s),
        }
    }

    fn one_segment(&self) -> Option<(Vec2, Vec2)> {
        match self.shapes.as_slice() {
            [Some(Edge::Segment(a, b))] => Some((*a, *b)),
            _ => None,
        }
    }

    fn finish(&mut self, s: &mut Session) -> Result<Step> {
        let c = self.command();
        let mut runs = Vec::new();
        match self.kind {
            Kind::Support => {
                for sel in &self.picked {
                    let ty = match self.choice.as_str() {
                        "RollerX" => "rollerX",
                        "RollerY" => "rollerY",
                        _ => "fixed",
                    };
                    runs.push(with(sel, &[("type", json!(ty))]));
                }
            }
            Kind::Load => {
                for sel in &self.picked {
                    let ty = self.choice.to_ascii_lowercase();
                    let key = match ty.as_str() {
                        "pressure" => "p",
                        "traction" => "t",
                        _ => "f",
                    };
                    runs.push(with(sel, &[("type", json!(ty)), (key, self.value.clone().unwrap_or(Value::Null))]));
                }
            }
            Kind::Contact => {
                let (Some(slave), Some(master)) = (self.slave.clone(), self.picked.last().cloned()) else {
                    return Ok(Step::Cancel);
                };
                runs.push(json!({ "slave": slave, "master": master }));
            }
            Kind::Zone => {
                let Some([a, b]) = self.zone else { return Ok(Step::Cancel) };
                runs.push(json!({ "window": [[a.x.min(b.x), a.y.min(b.y)], [a.x.max(b.x), a.y.max(b.y)]], "material": self.choice }));
            }
        }
        for p in runs {
            let r = s.execute(c, &p)?;
            s.echo(summary(self.kind, &r));
        }
        Ok(Step::Done)
    }
}

/// One line for the command history about what was added.
fn summary(kind: Kind, r: &Value) -> String {
    let label = |key: &str| {
        let v = r.get(key).cloned().unwrap_or(Value::Null);
        let inner = v.as_object().and_then(|o| o.values().next()).cloned().unwrap_or(v.clone());
        inner.get("label").or_else(|| v.get("label")).and_then(Value::as_str).unwrap_or("").to_string()
    };
    match kind {
        Kind::Support => format!("Added {}.", label("support")),
        Kind::Load => format!("Added {}.", label("load")),
        Kind::Contact => format!("Added {}.", label("contact")),
        Kind::Zone => format!("Added {}.", label("zone")),
    }
}

/// The selector `sel` with more parameters.
fn with(sel: &Value, more: &[(&str, Value)]) -> Value {
    let mut m = sel.as_object().cloned().unwrap_or_default();
    for (k, v) in more {
        m.insert((*k).to_string(), v.clone());
    }
    Value::Object(m)
}

/// `x,y` (or `x y`) as a JSON pair.
fn pair(t: &str) -> Option<Value> {
    let v: Vec<f64> = t.split([',', ' ']).filter(|w| !w.is_empty()).map(|w| w.trim().parse::<f64>()).collect::<std::result::Result<_, _>>().ok()?;
    match v.as_slice() {
        [x, y] if x.is_finite() && y.is_finite() => Some(json!([x, y])),
        _ => None,
    }
}

fn other(m: &str) -> EngineError {
    EngineError::Other(m.into())
}

impl Interactive for PickM {
    fn name(&self) -> &'static str {
        match self.kind {
            Kind::Support => "FEA.SUPPORT",
            Kind::Load => "FEA.LOAD",
            Kind::Contact => "FEA.CONTACT",
            Kind::Zone => "FEA.ZONE",
        }
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        if super::solid3::is3d(s) {
            s.echo("3D studies take supports and loads on faces: run the command with parameters (fea.flat returns to 2D).");
            return Ok(Step::Cancel);
        }
        if Self::study(s).is_none() {
            return Err(other("no FEA study: run fea.study first"));
        }
        Ok(Step::Continue)
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.phase {
            Phase::Pick => {
                let msg = match (self.kind, self.slave.is_some()) {
                    (Kind::Contact, false) => "Select the pressing edge (slave)",
                    (Kind::Contact, true) => "Select the edge it presses on (master)",
                    _ if self.picked.is_empty() => "Select boundary edge",
                    _ => "Select boundary edge or Enter to finish",
                };
                let kws: &[&str] = if self.picked.is_empty() { &["Window", "Point"] } else { &["Window", "Point", "Undo"] };
                Prompt::new(msg, Accept::POINT).kw(kws)
            }
            Phase::WindowFirst => {
                Prompt::new(if self.kind == Kind::Zone { "Specify first corner of the zone" } else { "Specify first corner" }, Accept::POINT)
            }
            Phase::WindowSecond(a) => Prompt::new("Specify opposite corner", Accept::POINT).corner(*a),
            Phase::Point => Prompt::new("Specify point", Accept::POINT),
            Phase::Type if self.kind == Kind::Support => {
                Prompt::new("Support type", Accept::TEXT).kw(&["Fixed", "RollerX", "RollerY"]).default(&self.choice)
            }
            Phase::Type => Prompt::new("Load type", Accept::TEXT).kw(&["Pressure", "Traction", "Force"]).default(&self.choice),
            Phase::Value => match self.choice.as_str() {
                "Pressure" => Prompt::new("Pressure (positive pushes into the part)", Accept::NUMBER),
                "Traction" => Prompt::new("Traction tx,ty", Accept::TEXT),
                _ => Prompt::new("Total force fx,fy", Accept::TEXT),
            },
            Phase::SpanFirst => Prompt::new("Specify start of the loaded span", Accept::POINT).default("whole edge"),
            Phase::SpanSecond(a) => Prompt::new("Specify end of the loaded span", Accept::POINT).base(*a),
            Phase::ZoneMaterial => {
                let names: Vec<String> = bench_fea::Material::library().into_iter().map(|m| m.name).collect();
                Prompt::new(format!("Zone material ({})", names.join(", ")), Accept::TEXT).default(names.first().cloned().unwrap_or_default())
            }
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel) {
            return Ok(Step::Cancel);
        }
        match self.phase.clone() {
            Phase::Pick => match i {
                Input::Point(p) => {
                    let e = Self::study(s).and_then(|st| nearest(st, p)).ok_or_else(|| other("the study has no boundary"))?;
                    self.take(s, e.selector(), Some(e))
                }
                Input::Keyword(k) | Input::Text(k) => match k.to_ascii_lowercase().as_str() {
                    "window" | "w" => {
                        self.phase = Phase::WindowFirst;
                        Ok(Step::Continue)
                    }
                    "point" | "p" => {
                        self.phase = Phase::Point;
                        Ok(Step::Continue)
                    }
                    "undo" | "u" => {
                        self.picked.pop();
                        self.shapes.pop();
                        Ok(Step::Continue)
                    }
                    "" => self.after_pick(s),
                    _ => Err(other("Select an edge, or Window, Point or Undo.")),
                },
                Input::Enter => self.after_pick(s),
                _ => Ok(Step::Continue),
            },
            Phase::WindowFirst => match i {
                Input::Point(p) => {
                    self.phase = Phase::WindowSecond(p);
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Phase::WindowSecond(a) => match i {
                Input::Point(b) => {
                    if self.kind == Kind::Zone {
                        self.zone = Some([a, b]);
                        self.phase = Phase::ZoneMaterial;
                        return Ok(Step::Continue);
                    }
                    let sel = json!({ "window": [[a.x.min(b.x), a.y.min(b.y)], [a.x.max(b.x), a.y.max(b.y)]] });
                    self.take(s, sel, None)
                }
                _ => Ok(Step::Continue),
            },
            Phase::Point => match i {
                Input::Point(p) => self.take(s, json!({ "point": [p.x, p.y] }), None),
                _ => Ok(Step::Continue),
            },
            Phase::Type => {
                let opts: &[&str] = if self.kind == Kind::Support { &["Fixed", "RollerX", "RollerY"] } else { &["Pressure", "Traction", "Force"] };
                match i {
                    Input::Keyword(k) | Input::Text(k) if !k.trim().is_empty() => {
                        let k = k.trim().to_ascii_lowercase();
                        let pick = opts.iter().find(|o| o.to_ascii_lowercase() == k || o.to_ascii_lowercase().starts_with(&k));
                        self.choice = pick.ok_or_else(|| other(&format!("Choose {}.", opts.join(", "))))?.to_string();
                    }
                    _ => {}
                }
                if self.kind == Kind::Support {
                    return self.finish(s);
                }
                self.phase = Phase::Value;
                Ok(Step::Continue)
            }
            Phase::Value => {
                let t = match i {
                    Input::Text(t) | Input::Keyword(t) => t,
                    _ => return Ok(Step::Continue),
                };
                self.value = Some(if self.choice == "Pressure" {
                    let v = t.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| other("Requires a number."))?;
                    json!(v)
                } else {
                    pair(&t).ok_or_else(|| other("Requires two numbers: x,y."))?
                });
                if self.one_segment().is_some() {
                    self.phase = Phase::SpanFirst;
                    return Ok(Step::Continue);
                }
                self.finish(s)
            }
            Phase::SpanFirst => match i {
                Input::Point(p) => {
                    let (a, b) = self.one_segment().ok_or_else(|| other("no edge"))?;
                    self.phase = Phase::SpanSecond(project(a, b, p));
                    Ok(Step::Continue)
                }
                _ => self.finish(s),
            },
            Phase::SpanSecond(q0) => match i {
                Input::Point(p) => {
                    let (a, b) = self.one_segment().ok_or_else(|| other("no edge"))?;
                    let q1 = project(a, b, p);
                    if q0.dist(q1) <= 1e-9 * a.dist(b).max(1.0) {
                        return Err(other("The span needs two different points."));
                    }
                    self.picked = vec![json!({ "segment": [[q0.x, q0.y], [q1.x, q1.y]] })];
                    self.shapes = vec![Some(Edge::Segment(q0, q1))];
                    self.finish(s)
                }
                _ => self.finish(s),
            },
            Phase::ZoneMaterial => {
                if let Input::Text(t) | Input::Keyword(t) = &i
                    && !t.trim().is_empty()
                {
                    let lib = bench_fea::Material::library();
                    let t = t.trim().to_ascii_lowercase();
                    let m = lib
                        .iter()
                        .find(|m| m.name.to_ascii_lowercase() == t)
                        .or_else(|| lib.iter().find(|m| m.name.to_ascii_lowercase().contains(&t)));
                    self.choice = m.ok_or_else(|| other("Not a library material (fea.materials lists them)."))?.name.clone();
                } else {
                    self.choice = bench_fea::Material::library().first().map(|m| m.name.clone()).unwrap_or_default();
                }
                self.finish(s)
            }
        }
    }

    fn preview(&self, _s: &Session, cursor: Vec2) -> Vec<EntityKind> {
        match (&self.phase, self.one_segment()) {
            (Phase::SpanSecond(a), Some((p, q))) => vec![super::super::helpers::line(*a, project(p, q, cursor))],
            _ => Vec::new(),
        }
    }

    /// The picked edges in orange (a contact pair's slave side too) and the edge under the
    /// cursor in blue, so they stand out from the outline they lie on.
    fn preview_objects(&self, s: &Session, cursor: Vec2) -> Vec<bench_draft_doc::Entity> {
        // About 3 pixels of the current view.
        let w = s.state().map(|st| st.view().height / 300.0).unwrap_or(0.0);
        let paint = |e: &Edge, rgb: (u8, u8, u8)| -> Vec<bench_draft_doc::Entity> {
            let kinds =
                if w > 0.0 && w.is_finite() { e.band(w) } else { e.segments().into_iter().map(|(a, b)| super::super::helpers::line(a, b)).collect() };
            kinds
                .into_iter()
                .map(|k| {
                    let mut ent = bench_draft_doc::Entity::new(bench_draft_doc::Handle::default(), k);
                    ent.common.color = bench_draft_doc::color::Color::True(bench_draft_doc::color::Rgb(rgb.0, rgb.1, rgb.2));
                    ent.common.lineweight = bench_draft_doc::Lineweight::Mm100(50);
                    ent
                })
                .collect()
        };
        const PICKED: (u8, u8, u8) = (0xff, 0x8c, 0x1a);
        const HOVER: (u8, u8, u8) = (0x3c, 0xa0, 0xff);
        let mut out: Vec<bench_draft_doc::Entity> = self.shapes.iter().flatten().flat_map(|e| paint(e, PICKED)).collect();
        if self.phase == Phase::Pick
            && let Some(e) = Self::study(s).and_then(|st| nearest(st, cursor))
        {
            out.extend(paint(&e, HOVER));
        }
        out
    }
}

pub fn support(_: &Session) -> Result<Box<dyn Interactive>> {
    Ok(Box::new(PickM::new(Kind::Support)))
}
pub fn load(_: &Session) -> Result<Box<dyn Interactive>> {
    Ok(Box::new(PickM::new(Kind::Load)))
}
pub fn contact(_: &Session) -> Result<Box<dyn Interactive>> {
    Ok(Box::new(PickM::new(Kind::Contact)))
}
pub fn zone(_: &Session) -> Result<Box<dyn Interactive>> {
    Ok(Box::new(PickM::new(Kind::Zone)))
}
