#![forbid(unsafe_code)]
//! Measurement uncertainty budget after the GUM (JCGM 100:2008) with a Monte Carlo cross-check
//! after GUM Supplement 1 (JCGM 101:2008).
//!
//! A formula over named input quantities, each with a best estimate, a standard uncertainty and
//! optional degrees of freedom, plus optional correlation coefficients, gives:
//! - the estimate y = f(x), the sensitivities c_i = df/dx_i (central differences with one
//!   Richardson step, error O(h^4)),
//! - the combined standard uncertainty u_c^2 = sum_ij c_i c_j u_i u_j r_ij (GUM eq. 13),
//! - the effective degrees of freedom by Welch-Satterthwaite (GUM G.2b), truncated to the next
//!   lower integer (GUM G.6.4), the coverage factor k from Student's t (or the normal for
//!   infinite dof) and the expanded uncertainty U = k u_c,
//! - a contribution table, and
//! - a Monte Carlo propagation with a fixed seed (xoshiro256**, Box-Muller, Cholesky for the
//!   correlations): mean, standard deviation with its sampling error, and the probabilistically
//!   symmetric coverage interval.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};

// ---------------------------------------------------------------- formula parser

#[derive(Clone, Copy, Debug)]
enum Func {
    Sqrt,
    Exp,
    Ln,
    Log10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Abs,
    Pow,
    Hypot,
    Atan2,
}

impl Func {
    fn from_name(s: &str) -> Option<(Func, usize)> {
        Some(match s {
            "sqrt" => (Func::Sqrt, 1),
            "exp" => (Func::Exp, 1),
            "ln" | "log" => (Func::Ln, 1),
            "log10" => (Func::Log10, 1),
            "sin" => (Func::Sin, 1),
            "cos" => (Func::Cos, 1),
            "tan" => (Func::Tan, 1),
            "asin" => (Func::Asin, 1),
            "acos" => (Func::Acos, 1),
            "atan" => (Func::Atan, 1),
            "sinh" => (Func::Sinh, 1),
            "cosh" => (Func::Cosh, 1),
            "tanh" => (Func::Tanh, 1),
            "abs" => (Func::Abs, 1),
            "pow" => (Func::Pow, 2),
            "hypot" => (Func::Hypot, 2),
            "atan2" => (Func::Atan2, 2),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
enum Node {
    Num(f64),
    Var(usize),
    Neg(Box<Node>),
    Add(Box<Node>, Box<Node>),
    Sub(Box<Node>, Box<Node>),
    Mul(Box<Node>, Box<Node>),
    Div(Box<Node>, Box<Node>),
    Pow(Box<Node>, Box<Node>),
    Call(Func, Vec<Node>),
}

impl Node {
    fn eval(&self, x: &[f64]) -> f64 {
        match self {
            Node::Num(v) => *v,
            Node::Var(i) => x[*i],
            Node::Neg(a) => -a.eval(x),
            Node::Add(a, b) => a.eval(x) + b.eval(x),
            Node::Sub(a, b) => a.eval(x) - b.eval(x),
            Node::Mul(a, b) => a.eval(x) * b.eval(x),
            Node::Div(a, b) => a.eval(x) / b.eval(x),
            Node::Pow(a, b) => pow(a.eval(x), b.eval(x)),
            Node::Call(f, args) => {
                let a = args[0].eval(x);
                match f {
                    Func::Sqrt => a.sqrt(),
                    Func::Exp => a.exp(),
                    Func::Ln => a.ln(),
                    Func::Log10 => a.log10(),
                    Func::Sin => a.sin(),
                    Func::Cos => a.cos(),
                    Func::Tan => a.tan(),
                    Func::Asin => a.asin(),
                    Func::Acos => a.acos(),
                    Func::Atan => a.atan(),
                    Func::Sinh => a.sinh(),
                    Func::Cosh => a.cosh(),
                    Func::Tanh => a.tanh(),
                    Func::Abs => a.abs(),
                    Func::Pow => pow(a, args[1].eval(x)),
                    Func::Hypot => a.hypot(args[1].eval(x)),
                    Func::Atan2 => {
                        // The lab's convention (issue #5): a zero y of either sign is read as +0,
                        // so an angle exactly on the cut (y = 0, x < 0) is +pi, never -pi.
                        let (y, xv) = (a + 0.0, args[1].eval(x));
                        let id = args.as_ptr() as usize;
                        if let Some((forced, angle)) = CUT.with(|c| c.borrow().force) {
                            if forced == id {
                                return angle;
                            }
                        }
                        if xv < 0.0 && !y.is_nan() {
                            CUT.with(|c| c.borrow_mut().near_cut(id, y < 0.0));
                        }
                        y.atan2(xv)
                    }
                }
            }
        }
    }
}

/// What the Monte Carlo learns about the cut of each atan2 call (the negative x axis), each call
/// keyed by where its arguments live, which is fixed while the formula is evaluated.
///
/// A call's angle jumps by 2 pi when its draws cross the cut. That matters only if the result
/// jumps with it: `atan2(v, w)` and `atan2(v, w) / 2` do, `cos(atan2(v, w))` and
/// `sin(2 * atan2(v, w))` do not. So, on every draw where a call's x is negative, the whole formula
/// is evaluated again with that call's angle set to +pi and then to -pi (everything else as drawn):
/// the two results are the two sides of the cut. Where they differ, the result is not continuous
/// there.
#[derive(Default)]
struct Cut {
    /// Record sides and calls on the cut (only while the draw's own value is evaluated).
    recording: bool,
    /// While set, the call with this key returns this angle.
    force: Option<(usize, f64)>,
    /// Per call: 1 = a draw had y >= 0 with x < 0 (angle near +pi), 2 = y < 0 (near -pi).
    sides: std::collections::BTreeMap<usize, u8>,
    /// Calls whose x was negative in the current draw.
    this_draw: Vec<usize>,
    /// Per call: the largest gap between the results at +pi and at -pi, after a rounding allowance,
    /// and that pair of results.
    jump: std::collections::BTreeMap<usize, (f64, f64, f64)>,
}

impl Cut {
    fn near_cut(&mut self, id: usize, below: bool) {
        if self.recording {
            *self.sides.entry(id).or_insert(0) |= if below { 2 } else { 1 };
            if !self.this_draw.contains(&id) {
                self.this_draw.push(id);
            }
        }
    }
}

thread_local! {
    static CUT: std::cell::RefCell<Cut> = std::cell::RefCell::new(Cut::default());
}

/// Evaluates one Monte Carlo draw, and for each atan2 call whose x is negative in it, the result on
/// both sides of that call's cut (see [`Cut`]).
fn eval_draw(f: &Node, x: &[f64]) -> f64 {
    CUT.with(|c| {
        let mut c = c.borrow_mut();
        c.recording = true;
        c.this_draw.clear();
    });
    let v = f.eval(x);
    let calls = CUT.with(|c| {
        let mut c = c.borrow_mut();
        c.recording = false;
        std::mem::take(&mut c.this_draw)
    });
    for id in calls {
        let side = |angle: f64| {
            CUT.with(|c| c.borrow_mut().force = Some((id, angle)));
            let r = f.eval(x);
            CUT.with(|c| c.borrow_mut().force = None);
            r
        };
        let (above, below) = (side(std::f64::consts::PI), side(-std::f64::consts::PI));
        // Where the result is continuous at the cut the two sides are equal before rounding, and
        // each carries the rounding of the operations that form it: half a unit in the last place
        // of the result per operation where the result's own size dominates. 16 units in the last
        // place of the larger side allows 16 such operations on each side. Cancelling larger terms
        // rounds more; that is left to the comparison with the spread below. Two equal sides are
        // no jump (also two equal infinities, as log(0) on both sides); a side with no value
        // against one with a value is a jump.
        let m = above.abs().max(below.abs());
        let gap = if above == below || (above.is_nan() && below.is_nan()) {
            0.0
        } else if m.is_finite() {
            (above - below).abs() - 16.0 * (m.next_up() - m)
        } else {
            f64::INFINITY
        };
        CUT.with(|c| {
            let mut c = c.borrow_mut();
            let e = c.jump.entry(id).or_insert((0.0, above, below));
            if gap > e.0 {
                *e = (gap, above, below);
            }
        });
    }
    v
}

/// Integer exponents use powi so a negative base keeps its sign (x^2, x^3 of negative x).
fn pow(a: f64, b: f64) -> f64 {
    if b.fract() == 0.0 && b.abs() <= 64.0 { a.powi(b as i32) } else { a.powf(b) }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Op(char),
    LParen,
    RParen,
    Comma,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut t = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && (c[i] == 'e' || c[i] == 'E') {
                let mut j = i + 1;
                if j < c.len() && (c[j] == '+' || c[j] == '-') {
                    j += 1;
                }
                if j < c.len() && c[j].is_ascii_digit() {
                    i = j;
                    while i < c.len() && c[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let txt: String = c[st..i].iter().collect();
            let v: f64 = txt.parse().map_err(|_| format!("'{txt}' is not a number"))?;
            t.push(Tok::Num(v));
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            t.push(Tok::Name(c[st..i].iter().collect()));
        } else if ch == '*' && i + 1 < c.len() && c[i + 1] == '*' {
            t.push(Tok::Op('^'));
            i += 2;
        } else if "+-*/^".contains(ch) {
            t.push(Tok::Op(ch));
            i += 1;
        } else if ch == '(' {
            t.push(Tok::LParen);
            i += 1;
        } else if ch == ')' {
            t.push(Tok::RParen);
            i += 1;
        } else if ch == ',' {
            t.push(Tok::Comma);
            i += 1;
        } else {
            return Err(format!("character '{ch}' at position {} is not allowed", i + 1));
        }
    }
    Ok(t)
}

struct Parser<'a> {
    t: Vec<Tok>,
    p: usize,
    names: &'a [String],
    used: Vec<bool>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.p)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.p).cloned();
        self.p += 1;
        t
    }
    fn expr(&mut self) -> Result<Node, String> {
        let mut a = self.term()?;
        while let Some(Tok::Op(o)) = self.peek().cloned() {
            if o != '+' && o != '-' {
                break;
            }
            self.p += 1;
            let b = self.term()?;
            a = if o == '+' { Node::Add(Box::new(a), Box::new(b)) } else { Node::Sub(Box::new(a), Box::new(b)) };
        }
        Ok(a)
    }
    fn term(&mut self) -> Result<Node, String> {
        let mut a = self.unary()?;
        while let Some(Tok::Op(o)) = self.peek().cloned() {
            if o != '*' && o != '/' {
                break;
            }
            self.p += 1;
            let b = self.unary()?;
            a = if o == '*' { Node::Mul(Box::new(a), Box::new(b)) } else { Node::Div(Box::new(a), Box::new(b)) };
        }
        Ok(a)
    }
    fn unary(&mut self) -> Result<Node, String> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.p += 1;
                Ok(Node::Neg(Box::new(self.unary()?)))
            }
            Some(Tok::Op('+')) => {
                self.p += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }
    fn power(&mut self) -> Result<Node, String> {
        let base = self.primary()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.p += 1;
            let e = self.unary()?;
            return Ok(Node::Pow(Box::new(base), Box::new(e)));
        }
        Ok(base)
    }
    fn primary(&mut self) -> Result<Node, String> {
        match self.next() {
            Some(Tok::Num(v)) => Ok(Node::Num(v)),
            Some(Tok::LParen) => {
                let e = self.expr()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(e),
                    _ => Err("a '(' is not closed".into()),
                }
            }
            Some(Tok::Name(n)) => {
                if let Some(Tok::LParen) = self.peek() {
                    let (f, arity) = Func::from_name(&n).ok_or_else(|| {
                        format!("'{n}(' is not a known function (sqrt exp ln log10 sin cos tan asin acos atan sinh cosh tanh abs pow hypot atan2)")
                    })?;
                    self.p += 1;
                    let mut args = vec![self.expr()?];
                    while let Some(Tok::Comma) = self.peek() {
                        self.p += 1;
                        args.push(self.expr()?);
                    }
                    match self.next() {
                        Some(Tok::RParen) => {}
                        _ => return Err(format!("'{n}(' is not closed")),
                    }
                    if args.len() != arity {
                        return Err(format!("{n} takes {arity} argument(s), got {}", args.len()));
                    }
                    return Ok(Node::Call(f, args));
                }
                if let Some(i) = self.names.iter().position(|q| *q == n) {
                    self.used[i] = true;
                    return Ok(Node::Var(i));
                }
                match n.as_str() {
                    "pi" => Ok(Node::Num(std::f64::consts::PI)),
                    "e" => Ok(Node::Num(std::f64::consts::E)),
                    _ => Err(format!("'{n}' is used in the formula but is not one of the quantities")),
                }
            }
            Some(t) => Err(format!("unexpected {t:?} in the formula")),
            None => Err("the formula ends too early".into()),
        }
    }
}

fn parse(formula: &str, names: &[String]) -> Result<(Node, Vec<bool>), String> {
    let t = tokenize(formula)?;
    if t.is_empty() {
        return Err("the formula is empty".into());
    }
    let mut p = Parser { t, p: 0, names, used: vec![false; names.len()] };
    let n = p.expr()?;
    if p.p < p.t.len() {
        return Err(format!("unexpected {:?} after the end of the formula", p.t[p.p]));
    }
    Ok((n, p.used))
}

// ---------------------------------------------------------------- special functions

fn ln_gamma(x: f64) -> f64 {
    // Lanczos, g = 7, n = 9 (Godfrey's coefficients): about 1e-15 relative.
    const G: f64 = 7.0;
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = C[0];
    let t = x + G + 0.5;
    for (i, c) in C.iter().enumerate().skip(1) {
        a += c / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Regularised lower incomplete gamma P(a, x).
fn gamma_p(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let gln = ln_gamma(a);
    if x < a + 1.0 {
        let mut ap = a;
        let mut sum = 1.0 / a;
        let mut del = sum;
        for _ in 0..1000 {
            ap += 1.0;
            del *= x / ap;
            sum += del;
            if del.abs() < sum.abs() * 1e-17 {
                break;
            }
        }
        sum * (-x + a * x.ln() - gln).exp()
    } else {
        // Continued fraction for Q (modified Lentz).
        let tiny = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / tiny;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..1000 {
            let an = -(i as f64) * (i as f64 - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < tiny {
                d = tiny;
            }
            c = b + an / c;
            if c.abs() < tiny {
                c = tiny;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-17 {
                break;
            }
        }
        1.0 - (-x + a * x.ln() - gln).exp() * h
    }
}

/// Continued fraction for the incomplete beta (modified Lentz).
fn betacf(a: f64, b: f64, x: f64) -> f64 {
    let tiny = 1e-300;
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < tiny {
        d = tiny;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..10000 {
        let m = m as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < tiny {
            d = tiny;
        }
        c = 1.0 + aa / c;
        if c.abs() < tiny {
            c = tiny;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < tiny {
            d = tiny;
        }
        c = 1.0 + aa / c;
        if c.abs() < tiny {
            c = tiny;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-16 {
            break;
        }
    }
    h
}

/// Regularised incomplete beta I_x(a, b).
fn betai(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let bt = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    if x < (a + 1.0) / (a + b + 2.0) { bt * betacf(a, b, x) / a } else { 1.0 - bt * betacf(b, a, 1.0 - x) / b }
}

fn norm_cdf(z: f64) -> f64 {
    let p = gamma_p(0.5, 0.5 * z * z);
    if z >= 0.0 { 0.5 + 0.5 * p } else { 0.5 - 0.5 * p }
}

fn t_cdf(t: f64, nu: f64) -> f64 {
    let ib = betai(0.5 * nu, 0.5, nu / (nu + t * t));
    if t >= 0.0 { 1.0 - 0.5 * ib } else { 0.5 * ib }
}

/// Upper quantile (q > 0.5) of a symmetric distribution by bisection to machine precision.
fn quantile(q: f64, cdf: impl Fn(f64) -> f64) -> f64 {
    let mut lo = 0.0;
    let mut hi = 1.0;
    while cdf(hi) < q && hi < 1e12 {
        lo = hi;
        hi *= 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if cdf(mid) < q { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

// ---------------------------------------------------------------- random numbers

struct Rng {
    s: [u64; 4],
    spare: Option<f64>,
}

impl Rng {
    fn new(seed: u64) -> Rng {
        let mut z = seed;
        let mut s = [0u64; 4];
        for v in s.iter_mut() {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            *v = x ^ (x >> 31);
        }
        Rng { s, spare: None }
    }
    fn next_u64(&mut self) -> u64 {
        let r = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        r
    }
    /// Uniform on (0, 1].
    fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 1.0) * (1.0 / (1u64 << 53) as f64)
    }
    fn normal(&mut self) -> f64 {
        if let Some(z) = self.spare.take() {
            return z;
        }
        let r = (-2.0 * self.uniform().ln()).sqrt();
        let th = 2.0 * std::f64::consts::PI * self.uniform();
        self.spare = Some(r * th.sin());
        r * th.cos()
    }
}

// ---------------------------------------------------------------- the budget

struct Quantity {
    name: String,
    value: f64,
    u: f64,
    dof: Option<f64>,
    rect: bool,
}

fn num_field(o: &Map<String, Value>, k: &str, who: &str) -> Result<Option<f64>, String> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Ok(Some(x)),
            _ => Err(format!("quantity '{who}': '{k}' must be a finite number")),
        },
    }
}

fn read_quantities(v: &Value) -> Result<Vec<Quantity>, (String, String)> {
    let hint = r#"quantities = {"m": {"value": 0.5, "u": 0.001}, "r": {"value": 0.02, "u_rel": 0.005, "dof": 9, "dist": "rectangular"}}"#;
    let obj = v.as_object().ok_or_else(|| ("quantities must be an object of named quantities".to_string(), hint.to_string()))?;
    if obj.is_empty() {
        return Err(("quantities is empty".into(), hint.into()));
    }
    if obj.len() > 50 {
        return Err((format!("{} quantities; at most 50 are allowed", obj.len()), "merge minor contributions into one quantity".into()));
    }
    let mut qs = Vec::new();
    for (name, q) in obj {
        let ok_name = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok_name || Func::from_name(name).is_some() {
            return Err((format!("'{name}' is not a usable quantity name"), "use letters, digits and _ starting with a letter, and not a function name such as sin or ln".into()));
        }
        let o = q.as_object().ok_or_else(|| (format!("quantity '{name}' must be an object"), hint.to_string()))?;
        let e = |m: String| (m, hint.to_string());
        let value = num_field(o, "value", name).map_err(e)?.ok_or_else(|| (format!("quantity '{name}' has no 'value'"), hint.to_string()))?;
        let u_abs = num_field(o, "u", name).map_err(e)?;
        let u_rel = num_field(o, "u_rel", name).map_err(e)?;
        let u = match (u_abs, u_rel) {
            (Some(u), None) => u,
            (None, Some(r)) => r * value.abs(),
            (Some(_), Some(_)) => return Err((format!("quantity '{name}' gives both 'u' and 'u_rel'"), "give one of them".into())),
            (None, None) => return Err((format!("quantity '{name}' has no standard uncertainty"), "add \"u\" (same unit as value) or \"u_rel\" (fraction of value)".into())),
        };
        if u < 0.0 {
            return Err((format!("quantity '{name}': the standard uncertainty is negative ({u})"), "a standard uncertainty is >= 0".into()));
        }
        let dof = num_field(o, "dof", name).map_err(e)?;
        if let Some(d) = dof
            && d <= 0.0
        {
            return Err((format!("quantity '{name}': dof = {d} must be > 0"), "leave dof out for an exactly known (infinite dof) uncertainty".into()));
        }
        let rect = match o.get("dist").and_then(Value::as_str).unwrap_or("normal") {
            "normal" | "gaussian" => false,
            "rectangular" | "uniform" => true,
            d => return Err((format!("quantity '{name}': dist '{d}' is not known"), "write \"normal\" or \"rectangular\"".into())),
        };
        qs.push(Quantity { name: name.clone(), value, u, dof, rect });
    }
    Ok(qs)
}

/// Lower Cholesky factor of a positive semi-definite matrix. Zero pivots (full correlation) are
/// allowed; a clearly negative pivot means the matrix is not a correlation matrix.
fn cholesky_psd(a: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let n = a.len();
    let mut l = vec![vec![0.0; n]; n];
    for j in 0..n {
        let mut d = a[j][j];
        for k in 0..j {
            d -= l[j][k] * l[j][k];
        }
        if d < -1e-10 {
            return None;
        }
        if d <= 1e-14 {
            l[j][j] = 0.0;
            for i in j + 1..n {
                let mut s = a[i][j];
                for k in 0..j {
                    s -= l[i][k] * l[j][k];
                }
                if s.abs() > 1e-8 {
                    return None;
                }
            }
            continue;
        }
        let dj = d.sqrt();
        l[j][j] = dj;
        for i in j + 1..n {
            let mut s = a[i][j];
            for k in 0..j {
                s -= l[i][k] * l[j][k];
            }
            l[i][j] = s / dj;
        }
    }
    Some(l)
}

fn sensitivity(f: &Node, x: &[f64], i: usize, u: f64) -> f64 {
    let scale = x[i].abs().max(u);
    let h = if scale > 0.0 { 1e-4 * scale } else { 1e-6 };
    let d = |h: f64| {
        let mut xp = x.to_vec();
        let mut xm = x.to_vec();
        xp[i] += h;
        xm[i] -= h;
        (f.eval(&xp) - f.eval(&xm)) / (2.0 * h)
    };
    let d1 = d(h);
    let d2 = d(0.5 * h);
    (4.0 * d2 - d1) / 3.0
}

fn main() {
    let req = Request::read();
    let formula = req.str("formula").unwrap_or("").to_string();
    if formula.trim().is_empty() {
        fail("formula is missing", Some("formula = \"m/(pi*r^2*h)\" over the names in quantities"));
    }
    let qv = req.inputs.get("quantities").cloned().unwrap_or(Value::Null);
    let qs = read_quantities(&qv).unwrap_or_else(|(e, h)| fail(&e, Some(&h)));
    let n = qs.len();
    let names: Vec<String> = qs.iter().map(|q| q.name.clone()).collect();
    let (f, used) = parse(&formula, &names).unwrap_or_else(|e| {
        fail(&format!("formula: {e}"), Some("operators + - * / ^ (or **), parentheses, pi, e and functions sqrt exp ln log10 sin cos tan asin acos atan sinh cosh tanh abs pow hypot atan2"))
    });
    let p = req.f64("coverage_p").unwrap_or(0.95);
    if !(0.5..=0.9999).contains(&p) {
        fail(&format!("coverage_p = {p} is outside 0.5 .. 0.9999"), Some("coverage_p = 0.95 for the usual 95 % interval"));
    }
    let m = req.f64("mc_samples").unwrap_or(200_000.0);
    if !(m.fract() == 0.0 && (10_000.0..=2_000_000.0).contains(&m)) {
        fail(&format!("mc_samples = {m} must be a whole number in 10000 .. 2000000"), Some("mc_samples = 200000"));
    }
    let m = m as usize;
    let seed = req.f64("seed").unwrap_or(1.0);
    if !(seed.fract() == 0.0 && (0.0..=1e15).contains(&seed)) {
        fail(&format!("seed = {seed} must be a whole number in 0 .. 1e15"), Some("seed = 1"));
    }
    let y_unit = req.str("y_unit").unwrap_or("1").to_string();

    // Correlation matrix.
    let mut r = vec![vec![0.0; n]; n];
    for (i, row) in r.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    let corr = req.inputs.get("correlations").cloned().unwrap_or(json!([]));
    let chint = r#"correlations = [{"a": "x1", "b": "x2", "r": 0.5}]"#;
    let carr = corr.as_array().cloned().unwrap_or_else(|| fail("correlations must be a list", Some(chint)));
    let mut set = vec![vec![false; n]; n];
    for c in &carr {
        let a = c["a"].as_str().unwrap_or("");
        let b = c["b"].as_str().unwrap_or("");
        let rv = c["r"].as_f64();
        let ia = names.iter().position(|q| q == a);
        let ib = names.iter().position(|q| q == b);
        let (Some(ia), Some(ib), Some(rv)) = (ia, ib, rv) else {
            fail(&format!("correlation {c} does not name two quantities and a coefficient r"), Some(chint));
        };
        if ia == ib {
            fail(&format!("correlation of '{a}' with itself"), Some("name two different quantities"));
        }
        if !(-1.0..=1.0).contains(&rv) {
            fail(&format!("correlation r = {rv} between '{a}' and '{b}' is outside -1 .. 1"), Some("a correlation coefficient lies in -1 .. 1"));
        }
        if set[ia][ib] {
            fail(&format!("correlation between '{a}' and '{b}' is given twice"), Some("give each pair once"));
        }
        set[ia][ib] = true;
        set[ib][ia] = true;
        r[ia][ib] = rv;
        r[ib][ia] = rv;
    }
    let l = cholesky_psd(&r).unwrap_or_else(|| {
        fail("the correlation coefficients are not consistent (the matrix is not positive semi-definite)", Some("check the signs and sizes: e.g. a~b and b~c at 0.9 cannot go with a~c at -0.9"))
    });
    let correlated = !carr.is_empty();

    // Estimate and sensitivities.
    let x0: Vec<f64> = qs.iter().map(|q| q.value).collect();
    let y = f.eval(&x0);
    if !y.is_finite() {
        fail(&format!("the formula gives {y} at the given values"), Some("check the values: division by zero, sqrt or ln of a negative number"));
    }
    let mut c = vec![0.0; n];
    for i in 0..n {
        c[i] = sensitivity(&f, &x0, i, qs[i].u);
        if !c[i].is_finite() {
            fail(&format!("the sensitivity to '{}' is not finite (the formula is not smooth there)", names[i]), Some("move the value away from a pole or domain edge (sqrt(0), ln(0), 1/0)"));
        }
    }
    let ui: Vec<f64> = (0..n).map(|i| c[i] * qs[i].u).collect();
    let mut var_diag = 0.0;
    let mut var_cross = 0.0;
    let mut scale = 0.0;
    for i in 0..n {
        for j in 0..n {
            let t = ui[i] * ui[j] * r[i][j];
            scale += t.abs();
            if i == j { var_diag += t } else { var_cross += t }
        }
    }
    let mut var = var_diag + var_cross;
    if var < 0.0 {
        if var < -1e-9 * scale {
            fail("the combined variance comes out negative", Some("the correlations are not consistent with each other"));
        }
        var = 0.0;
    }
    let uc = var.sqrt();
    let mut warnings: Vec<String> = Vec::new();

    // Welch-Satterthwaite.
    let mut den = 0.0;
    for i in 0..n {
        if let Some(d) = qs[i].dof {
            den += ui[i].powi(4) / d;
        }
    }
    let nu_eff = if den > 0.0 && uc > 0.0 { Some(uc.powi(4) / den) } else { None };
    let nu_used = nu_eff.map(|v| (v + 1e-9).floor().max(1.0));
    let q = 0.5 * (1.0 + p);
    let k = match nu_used {
        Some(nu) if nu < 1e7 => quantile(q, |t| t_cdf(t, nu)),
        _ => quantile(q, norm_cdf),
    };
    if let Some(v) = nu_eff
        && v + 1e-9 < 1.0
    {
        warnings.push(format!("effective dof {v:.3} is below 1: k is taken at 1 degree of freedom and U is likely understated"));
    }
    if correlated && nu_eff.is_some() {
        warnings.push("Welch-Satterthwaite assumes uncorrelated inputs; with correlations the effective dof is approximate".into());
    }
    for (i, q) in qs.iter().enumerate() {
        if !used[i] {
            warnings.push(format!("quantity '{}' is not used in the formula", q.name));
        }
    }
    let big_u = k * uc;

    // Monte Carlo.
    CUT.with(|c| *c.borrow_mut() = Cut::default());
    let mut rng = Rng::new(seed as u64);
    let mut ys: Vec<f64> = Vec::with_capacity(m);
    let mut z = vec![0.0; n];
    let mut x = vec![0.0; n];
    let mut nonfinite = 0usize;
    let sqrt3 = 3f64.sqrt();
    for _ in 0..m {
        let g: Vec<f64> = (0..n).map(|_| rng.normal()).collect();
        for i in 0..n {
            let mut s = 0.0;
            for k in 0..=i {
                s += l[i][k] * g[k];
            }
            z[i] = s;
        }
        for i in 0..n {
            let q = &qs[i];
            x[i] = if q.rect { q.value + q.u * sqrt3 * (2.0 * norm_cdf(z[i]) - 1.0) } else { q.value + q.u * z[i] };
        }
        let v = eval_draw(&f, &x);
        if v.is_finite() { ys.push(v) } else { nonfinite += 1 }
    }
    if ys.len() < m / 2 {
        fail(&format!("{nonfinite} of {m} Monte Carlo draws give no finite result"), Some("the uncertainties reach outside the formula's domain (a negative under sqrt, a zero divisor): reduce them or reformulate"));
    }
    if nonfinite > 0 {
        warnings.push(format!("{nonfinite} of {m} Monte Carlo draws gave no finite result and were dropped"));
    }
    if correlated && qs.iter().any(|q| q.rect) {
        warnings.push("rectangular inputs under correlation are drawn through a Gaussian copula: their correlation is close to, not exactly, r".into());
    }
    let nm = ys.len() as f64;
    let mean = ys.iter().sum::<f64>() / nm;
    let (mut m2, mut m4) = (0.0, 0.0);
    for v in &ys {
        let d = v - mean;
        m2 += d * d;
        m4 += d * d * d * d;
    }
    let sd = (m2 / (nm - 1.0)).sqrt();
    // A call whose draws cross its cut, where the result is not the same on both sides of the cut:
    // the result jumps between draws, and its mean, spread and interval would mean nothing. A gap
    // below 1e-6 of the spread cannot move them.
    let crossing_jump = CUT.with(|c| {
        let c = c.borrow();
        c.sides.iter().filter(|(_, s)| **s == 3).filter_map(|(id, _)| c.jump.get(id).copied()).find(|(gap, _, _)| *gap > 1e-6 * sd)
    });
    if let Some((_, above, below)) = crossing_jump {
        fail(
            &format!(
                "atan2(y, x) crosses its branch cut and the result jumps there: some draws have y below zero and others y at or above zero while x is negative, and the formula gives {above:.6e} with the angle at +pi but {below:.6e} at -pi, so its mean, spread and interval would mean nothing"
            ),
            Some("the check moves one atan2 call to each side of its cut and keeps everything else as drawn: a result the same on both sides is answered (cos or sin of the angle, or of a whole multiple of it). It cannot see two calls cross together, or a factor that is 0 at the cut, so atan2(v, w) - atan2(v, w2), atan2(v, w) + atan2(-v, w) and atan2(v, w)*v are refused although continuous. For an angle near pi, write atan2(-y, -x) + pi, which lies in (0, 2 pi]"),
        );
    }
    let kurt = if m2 > 0.0 { (m4 / nm) / (m2 / nm).powi(2) } else { 3.0 };
    let sd_se = sd * ((kurt - 1.0).max(0.0) / (4.0 * nm)).sqrt();
    let mean_se = sd / nm.sqrt();
    ys.sort_by(|a, b| a.total_cmp(b));
    let qi = |pr: f64| {
        let idx = ((pr * nm).round() as usize).clamp(1, ys.len()) - 1;
        ys[idx]
    };
    let mc_low = qi(0.5 * (1.0 - p));
    let mc_high = qi(0.5 * (1.0 + p));
    // Validation after GUM S1 section 8: the GUM interval y +/- z u_c (the Monte Carlo draws the
    // inputs with standard deviation u and does not use dof, so it is compared with the normal
    // interval) against the Monte Carlo interval, numerical tolerance delta = half a unit in the
    // second significant digit of u_c, widened by three sampling errors of each Monte Carlo
    // endpoint (order-statistic error under a normal approximation).
    let zq = quantile(q, norm_cdf);
    let floor = 1e-12 * (y.abs() + uc);
    let delta = if uc > 0.0 { 0.5 * 10f64.powf(uc.log10().floor() - 1.0) } else { 0.0 };
    let phi = (-0.5 * zq * zq).exp() / (2.0 * std::f64::consts::PI).sqrt();
    let se_end = sd * ((1.0 - q) * q / nm).sqrt() / phi;
    let tol = delta + 3.0 * se_end + floor;
    let d_low = (y - zq * uc - mc_low).abs();
    let d_high = (y + zq * uc - mc_high).abs();
    let mc_agrees = d_low <= tol && d_high <= tol;
    if !mc_agrees {
        warnings.push(format!(
            "Monte Carlo interval [{mc_low:.6e}, {mc_high:.6e}] differs from the GUM y +/- z u_c = [{:.6e}, {:.6e}] by more than {tol:.3e}: the linearised budget is not validated (non-linear over the uncertainty range)",
            y - zq * uc,
            y + zq * uc
        ));
    }

    // Contribution table.
    let mut contrib = Map::new();
    let mut csv = String::from("name,value,u,dof,dist,sensitivity,rel_sensitivity,u_y,share_pct\n");
    for i in 0..n {
        let q = &qs[i];
        let share = if var > 0.0 { Some(100.0 * ui[i] * ui[i] / var) } else { None };
        let rel_c = if y != 0.0 { Some(c[i] * q.value / y) } else { None };
        contrib.insert(
            q.name.clone(),
            json!({
                "value": finite_json(q.value),
                "u": finite_json(q.u),
                "dof": q.dof.map(finite_json).unwrap_or(Value::Null),
                "dist": if q.rect { "rectangular" } else { "normal" },
                "sensitivity": finite_json(c[i]),
                "rel_sensitivity": rel_c.map(finite_json).unwrap_or(Value::Null),
                "u_y": finite_json(ui[i].abs()),
                "share_pct": share.map(finite_json).unwrap_or(Value::Null),
            }),
        );
        let opt = |v: Option<f64>| v.map(|x| format!("{x:.10e}")).unwrap_or_default();
        csv.push_str(&format!(
            "{},{:.10e},{:.10e},{},{},{:.10e},{},{:.10e},{}\n",
            q.name,
            q.value,
            q.u,
            opt(q.dof),
            if q.rect { "rectangular" } else { "normal" },
            c[i],
            opt(rel_c),
            ui[i].abs(),
            opt(share)
        ));
    }
    let _ = std::fs::write(out("contributions.csv"), csv);

    // Histogram of the Monte Carlo output with the GUM normal for comparison.
    let lo = qi(0.0005);
    let hi = qi(0.9995);
    if hi > lo {
        let bins = 60;
        let w = (hi - lo) / bins as f64;
        let mut counts = vec![0usize; bins];
        for v in &ys {
            if *v >= lo && *v <= hi {
                let b = (((v - lo) / w) as usize).min(bins - 1);
                counts[b] += 1;
            }
        }
        let mut h = String::from("y,mc_density,gum_normal_density\n");
        for (b, cnt) in counts.iter().enumerate() {
            let yc = lo + (b as f64 + 0.5) * w;
            let dens = *cnt as f64 / (nm * w);
            let g = if uc > 0.0 { (-0.5 * ((yc - y) / uc).powi(2)).exp() / (uc * (2.0 * std::f64::consts::PI).sqrt()) } else { 0.0 };
            h.push_str(&format!("{yc:.10e},{dens:.10e},{g:.10e}\n"));
        }
        let _ = std::fs::write(out("mc_histogram.csv"), h);
    }

    let opt = |v: Option<f64>| v.map(finite_json).unwrap_or(Value::Null);
    done(json!({
        "formula": formula,
        "y_unit": y_unit,
        "y": finite_json(y),
        "u_c": finite_json(uc),
        "u_rel": if y != 0.0 { finite_json(uc / y.abs()) } else { Value::Null },
        "nu_eff": opt(nu_eff),
        "nu_used": opt(nu_used),
        "coverage_p": p,
        "k": finite_json(k),
        "U": finite_json(big_u),
        "low": finite_json(y - big_u),
        "high": finite_json(y + big_u),
        "correlation_share_pct": if var > 0.0 { finite_json(100.0 * var_cross / var) } else { Value::Null },
        "contributions": Value::Object(contrib),
        "mc_samples": m,
        "mc_seed": seed,
        "mc_mean": finite_json(mean),
        "mc_u": finite_json(sd),
        "mc_u_se": finite_json(sd_se),
        "mc_low": finite_json(mc_low),
        "mc_high": finite_json(mc_high),
        "mc_mean_se": finite_json(mean_se),
        "mc_u_rel_diff": if uc > 0.0 { finite_json((sd - uc) / uc) } else { Value::Null },
        "mc_check_delta": finite_json(delta),
        "mc_check_tol": finite_json(tol),
        "mc_d_low": finite_json(d_low),
        "mc_d_high": finite_json(d_high),
        "mc_nonfinite": nonfinite,
        "mc_agrees": mc_agrees,
        "warnings": warnings,
    }));
}
