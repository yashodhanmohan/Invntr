#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, finite_json, solve_linear, write_line_plot};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::f64::consts::{E, PI};

#[derive(Clone, Copy, Debug)]
struct C64(f64, f64);

impl C64 {
    fn r(x: f64) -> Self { C64(x, 0.0) }
    fn add(self, o: Self) -> Self { C64(self.0 + o.0, self.1 + o.1) }
    fn sub(self, o: Self) -> Self { C64(self.0 - o.0, self.1 - o.1) }
    fn mul(self, o: Self) -> Self { C64(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0) }
    fn div(self, o: Self) -> Self {
        let d = o.0 * o.0 + o.1 * o.1;
        C64((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
    }
    fn neg(self) -> Self { C64(-self.0, -self.1) }
    fn exp(self) -> Self { let e = self.0.exp(); C64(e * self.1.cos(), e * self.1.sin()) }
    fn ln(self) -> Self { C64(self.0.hypot(self.1).ln(), self.1.atan2(self.0)) }
    fn pow(self, o: Self) -> Self {
        if self.0 == 0.0 && self.1 == 0.0 {
            if o.0 > 0.0 { C64::r(0.0) } else if o.0 == 0.0 { C64::r(1.0) } else { C64::r(f64::NAN) }
        } else if o.1 == 0.0 && o.0.fract() == 0.0 && o.0.abs() <= 16.0 {
            let n = o.0 as i32;
            let mut res = C64::r(1.0);
            let mut base = if n < 0 { C64::r(1.0).div(self) } else { self };
            let mut k = n.unsigned_abs();
            while k > 0 {
                if k & 1 == 1 { res = res.mul(base); }
                base = base.mul(base);
                k >>= 1;
            }
            res
        } else {
            self.ln().mul(o).exp()
        }
    }
    fn sqrt(self) -> Self { self.pow(C64::r(0.5)) }
    fn sin(self) -> Self { C64(self.0.sin() * self.1.cosh(), self.0.cos() * self.1.sinh()) }
    fn cos(self) -> Self { C64(self.0.cos() * self.1.cosh(), -self.0.sin() * self.1.sinh()) }
    fn tan(self) -> Self { self.sin().div(self.cos()) }
    fn tanh(self) -> Self {
        let e2 = self.mul(C64::r(2.0)).exp();
        e2.sub(C64::r(1.0)).div(e2.add(C64::r(1.0)))
    }
    fn atan(self) -> Self {
        let i = C64(0.0, 1.0);
        let one = C64::r(1.0);
        let iz = i.mul(self);
        one.add(iz).div(one.sub(iz)).ln().mul(C64(0.0, -0.5))
    }
}

#[derive(Clone, Debug)]
enum Tok { Num(f64), Ident(String), Plus, Minus, Star, Slash, Pow, LParen, RParen }

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_whitespace() { i += 1; continue; }
        if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') { i += 1; }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                i += 1;
                if i < b.len() && (b[i] == b'+' || b[i] == b'-') { i += 1; }
                while i < b.len() && b[i].is_ascii_digit() { i += 1; }
            }
            let v: f64 = s[st..i].parse().map_err(|_| format!("bad number '{}'", &s[st..i]))?;
            out.push(Tok::Num(v));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') { i += 1; }
            out.push(Tok::Ident(s[st..i].to_string()));
        } else {
            match c {
                '+' => { out.push(Tok::Plus); i += 1; }
                '-' => { out.push(Tok::Minus); i += 1; }
                '*' => {
                    if i + 1 < b.len() && b[i + 1] == b'*' { out.push(Tok::Pow); i += 2; }
                    else { out.push(Tok::Star); i += 1; }
                }
                '/' => { out.push(Tok::Slash); i += 1; }
                '^' => { out.push(Tok::Pow); i += 1; }
                '(' => { out.push(Tok::LParen); i += 1; }
                ')' => { out.push(Tok::RParen); i += 1; }
                _ => return Err(format!("unexpected char '{c}' in model")),
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
enum Expr {
    Num(f64),
    Var(String),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(String, Box<Expr>),
}

struct Parser<'a> { toks: &'a [Tok], pos: usize }
impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> { self.toks.get(self.pos) }
    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_mul()?;
        while let Some(t) = self.peek() {
            match t {
                Tok::Plus => { self.pos += 1; lhs = Expr::Bin('+', Box::new(lhs), Box::new(self.parse_mul()?)); }
                Tok::Minus => { self.pos += 1; lhs = Expr::Bin('-', Box::new(lhs), Box::new(self.parse_mul()?)); }
                _ => break,
            }
        }
        Ok(lhs)
    }
    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_unary()?;
        while let Some(t) = self.peek() {
            match t {
                Tok::Star => { self.pos += 1; lhs = Expr::Bin('*', Box::new(lhs), Box::new(self.parse_unary()?)); }
                Tok::Slash => { self.pos += 1; lhs = Expr::Bin('/', Box::new(lhs), Box::new(self.parse_unary()?)); }
                _ => break,
            }
        }
        Ok(lhs)
    }
    fn parse_unary(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Some(Tok::Minus)) {
            self.pos += 1;
            return Ok(Expr::Neg(Box::new(self.parse_unary()?)));
        }
        if matches!(self.peek(), Some(Tok::Plus)) {
            self.pos += 1;
            return self.parse_unary();
        }
        self.parse_pow()
    }
    fn parse_pow(&mut self) -> Result<Expr, String> {
        let lhs = self.parse_atom()?;
        if matches!(self.peek(), Some(Tok::Pow)) {
            self.pos += 1;
            let rhs = self.parse_unary()?;
            return Ok(Expr::Bin('^', Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }
    fn parse_atom(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Tok::Num(v)) => { self.pos += 1; Ok(Expr::Num(v)) }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if matches!(self.peek(), Some(Tok::LParen)) {
                    self.pos += 1;
                    let arg = self.parse_add()?;
                    if !matches!(self.peek(), Some(Tok::RParen)) { return Err("expected ')'".into()); }
                    self.pos += 1;
                    Ok(Expr::Call(name, Box::new(arg)))
                } else {
                    Ok(Expr::Var(name))
                }
            }
            Some(Tok::LParen) => {
                self.pos += 1;
                let e = self.parse_add()?;
                if !matches!(self.peek(), Some(Tok::RParen)) { return Err("expected ')'".into()); }
                self.pos += 1;
                Ok(e)
            }
            _ => Err("unexpected token in model expression".into()),
        }
    }
}

fn eval_c64(e: &Expr, x: C64, env: &HashMap<String, C64>) -> Result<C64, String> {
    Ok(match e {
        Expr::Num(v) => C64::r(*v),
        Expr::Var(n) => match n.as_str() {
            "x" => x,
            "pi" => C64::r(PI),
            "e" => C64::r(E),
            _ => *env.get(n).ok_or_else(|| format!("unknown symbol '{n}'"))?,
        },
        Expr::Neg(a) => eval_c64(a, x, env)?.neg(),
        Expr::Bin(op, a, b) => {
            let va = eval_c64(a, x, env)?;
            let vb = eval_c64(b, x, env)?;
            match op {
                '+' => va.add(vb),
                '-' => va.sub(vb),
                '*' => va.mul(vb),
                '/' => va.div(vb),
                '^' => va.pow(vb),
                _ => unreachable!(),
            }
        }
        Expr::Call(f, a) => {
            let v = eval_c64(a, x, env)?;
            match f.as_str() {
                "exp" => v.exp(),
                "log" => v.ln(),
                "log10" => v.ln().div(C64::r(10.0_f64.ln())),
                "sqrt" => v.sqrt(),
                "sin" => v.sin(),
                "cos" => v.cos(),
                "tan" => v.tan(),
                "tanh" => v.tanh(),
                "arctan" => v.atan(),
                "abs" => C64::r(v.0.abs()),
                _ => return Err(format!("unknown function '{f}'")),
            }
        }
    })
}

fn invert(a: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, String> {
    let n = a.len();
    let mut inv = vec![vec![0.0; n]; n];
    for col in 0..n {
        let mut e = vec![0.0; n];
        e[col] = 1.0;
        let sol = solve_linear(a.to_vec(), e)?;
        for r in 0..n { inv[r][col] = sol[r]; }
    }
    Ok(inv)
}

fn cond_est(js: &[Vec<f64>]) -> f64 {
    // Condition number of J_s via eigenvalues of J_s^T J_s (power + inverse power)
    let m = js.len();
    let p = js[0].len();
    let mut g = vec![vec![0.0; p]; p];
    for i in 0..m {
        for a in 0..p {
            for b in 0..p {
                g[a][b] += js[i][a] * js[i][b];
            }
        }
    }
    let Ok(ginv) = invert(&g) else { return f64::INFINITY; };
    let norm_inf = |mat: &[Vec<f64>]| -> f64 {
        mat.iter().map(|r| r.iter().map(|v| v.abs()).sum::<f64>()).fold(0.0_f64, f64::max)
    };
    (norm_inf(&g) * norm_inf(&ginv)).sqrt()
}

fn main() {
    let req = Request::read();
    let text = if let Some(p) = req.str("csv") {
        std::fs::read_to_string(p).unwrap_or_else(|e| fail(&format!("cannot read csv: {e}"), None))
    } else if let Some(d) = req.str("data") {
        d.to_string()
    } else {
        fail("no data", Some("pass csv or data"))
    };
    let skip_rows = req.inputs.get("skip_rows").and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut lines = text.lines().skip(skip_rows).filter(|l| !l.trim().is_empty());
    let header: Vec<String> = lines.next().unwrap_or("").split(',').map(|s| s.trim().trim_matches('"').to_string()).collect();
    let xc = req.str("x").unwrap_or(&header[0]).to_string();
    let yc = req.str("y").unwrap_or(header.get(1).map(String::as_str).unwrap_or("")).to_string();
    let xi = header.iter().position(|h| h == &xc).unwrap_or_else(|| fail(&format!("no column '{xc}'; header has: {}", header.join(", ")), Some("if the CSV starts with metadata rows before the header, pass skip_rows=<N>")));
    let yi = header.iter().position(|h| h == &yc).unwrap_or_else(|| fail(&format!("no column '{yc}'; header has: {}", header.join(", ")), Some("if the CSV starts with metadata rows before the header, pass skip_rows=<N>")));

    let mut x = Vec::new();
    let mut y = Vec::new();
    for l in lines {
        let cols: Vec<&str> = l.split(',').collect();
        if let (Some(Ok(xv)), Some(Ok(yv))) = (cols.get(xi).map(|s| s.trim().trim_matches('"').parse::<f64>()), cols.get(yi).map(|s| s.trim().trim_matches('"').parse::<f64>())) {
            x.push(xv);
            y.push(yv);
        }
    }

    let params_obj = req.inputs.get("params").and_then(Value::as_object).unwrap_or_else(|| fail("no parameters", None));
    let names: Vec<String> = params_obj.keys().cloned().collect();
    let b0: Vec<f64> = names.iter().map(|k| params_obj[k].as_f64().unwrap_or(0.0)).collect();
    let model_str = req.str("model").unwrap_or_else(|| fail("missing model", None));
    let toks = tokenize(model_str).unwrap_or_else(|e| fail(&e, None));
    let mut parser = Parser { toks: &toks, pos: 0 };
    let ast = parser.parse_add().unwrap_or_else(|e| fail(&e, None));
    let max_evals = req.inputs.get("max_evaluations").and_then(Value::as_u64).unwrap_or(10000) as usize;
    // One method. Older requests could ask for "auto", "trf" or "dogbox"; a fit by another
    // method under that name would be a false label, so those are refused.
    if let Some(m) = req.str("method") {
        if m != "lm" {
            fail(&format!("method '{m}' is not available"), Some("this instrument has one method: \"lm\" (damped Levenberg-Marquardt)"));
        }
    }

    let n = x.len();
    let p = names.len();
    let dof = n as isize - p as isize;

    let eval_vec = |b: &[f64], xs: &[f64]| -> Result<Vec<f64>, String> {
        let mut env = HashMap::new();
        for (k, &v) in names.iter().zip(b.iter()) { env.insert(k.clone(), C64::r(v)); }
        let mut out = Vec::with_capacity(xs.len());
        for &xv in xs {
            out.push(eval_c64(&ast, C64::r(xv), &env)?.0);
        }
        Ok(out)
    };

    let jac_complex = |b: &[f64]| -> Vec<Vec<f64>> {
        let mut jmat = vec![vec![0.0; p]; n];
        for j in 0..p {
            let h = 1e-30 * b[j].abs().max(1.0);
            let mut env = HashMap::new();
            for (idx, k) in names.iter().enumerate() {
                env.insert(k.clone(), if idx == j { C64(b[idx], h) } else { C64::r(b[idx]) });
            }
            for i in 0..n {
                jmat[i][j] = eval_c64(&ast, C64::r(x[i]), &env).map(|c| c.1 / h).unwrap_or(f64::NAN);
            }
        }
        jmat
    };

    let f0 = eval_vec(&b0, &x).unwrap_or_else(|e| fail(&e, None));
    if f0.iter().any(|v| !v.is_finite()) {
        fail("the model is not finite at the starting values", None);
    }

    // Damped Levenberg-Marquardt with Jacobian column scaling
    let mut b = b0.clone();
    let mut lambda = 1e-3_f64;
    let mut nfev = 1usize;
    let resid_of = |bv: &[f64]| -> (Vec<f64>, f64) {
        let fv = eval_vec(bv, &x).unwrap_or_else(|_| vec![f64::NAN; n]);
        let r: Vec<f64> = fv.iter().zip(y.iter()).map(|(&fi, &yi)| fi - yi).collect();
        let rss: f64 = r.iter().map(|v| v * v).sum();
        (r, rss)
    };
    let (mut res, mut rss) = resid_of(&b);
    let mut converged_opt = false;
    for _ in 0..max_evals.min(2000) {
        let jmat = jac_complex(&b);
        nfev += p;
        let mut jtj = vec![vec![0.0; p]; p];
        let mut jtr = vec![0.0; p];
        for i in 0..n {
            for a in 0..p {
                jtr[a] -= jmat[i][a] * res[i];
                for c in 0..p {
                    jtj[a][c] += jmat[i][a] * jmat[i][c];
                }
            }
        }
        let mut diag_scale = vec![0.0; p];
        for a in 0..p {
            diag_scale[a] = jtj[a][a].max(1e-12);
            jtj[a][a] += lambda * diag_scale[a];
        }
        let Ok(step) = solve_linear(jtj, jtr) else {
            lambda *= 10.0;
            if lambda > 1e16 { break; }
            continue;
        };
        let step_norm: f64 = step.iter().map(|s| s * s).sum::<f64>().sqrt();
        let b_norm: f64 = b.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
        let cand: Vec<f64> = b.iter().zip(step.iter()).map(|(&bi, &si)| bi + si).collect();
        let (cres, crss) = resid_of(&cand);
        nfev += 1;
        if crss.is_finite() && crss < rss {
            let rel_imp = (rss - crss) / rss.max(1e-30);
            b = cand;
            res = cres;
            rss = crss;
            lambda = (lambda * 0.3).max(1e-15);
            if rel_imp < 1e-15 || step_norm < 1e-14 * b_norm {
                converged_opt = true;
                break;
            }
        } else {
            lambda *= 5.0;
            if lambda > 1e16 {
                converged_opt = step_norm < 1e-12 * b_norm;
                break;
            }
        }
    }

    let jmat = jac_complex(&b);
    let mut warnings = Vec::new();
    if !converged_opt {
        warnings.push("the optimiser stopped without converging".into());
    }
    let mut norms = vec![0.0; p];
    for j in 0..p {
        norms[j] = (0..n).map(|i| jmat[i][j].powi(2)).sum::<f64>().sqrt();
    }
    let (se, cond) = if norms.iter().any(|&nv| nv == 0.0 || !nv.is_finite()) {
        warnings.push("the fit does not depend on one or more parameters at the solution".into());
        (vec![f64::NAN; p], f64::INFINITY)
    } else {
        let mut js = vec![vec![0.0; p]; n];
        for i in 0..n {
            for j in 0..p { js[i][j] = jmat[i][j] / norms[j]; }
        }
        let cond = cond_est(&js);
        let mut grad_v = vec![0.0; p];
        for i in 0..n {
            for j in 0..p { grad_v[j] += js[i][j] * res[i]; }
        }
        let grad = grad_v.iter().map(|v| v * v).sum::<f64>().sqrt() / rss.sqrt().max(1e-300);
        let s2 = if dof > 0 { rss / dof as f64 } else { f64::NAN };
        let mut jtj = vec![vec![0.0; p]; p];
        for i in 0..n {
            for a in 0..p {
                for c in 0..p { jtj[a][c] += jmat[i][a] * jmat[i][c]; }
            }
        }
        let se = match invert(&jtj) {
            Ok(inv) => (0..p).map(|j| (s2 * inv[j][j]).sqrt()).collect(),
            Err(_) => vec![f64::NAN; p],
        };
        if cond > 1e12 {
            warnings.push(format!("J^T J is ill-conditioned (condition {cond:.1e})"));
        }
        let yy: f64 = y.iter().map(|v| v * v).sum();
        if rss > 1e-24 * yy.max(1e-300) && grad > 1e-5 {
            warnings.push(format!("the gradient at the solution is not negligible (relative {grad:.1e})"));
        }
        if se.iter().any(|v| !v.is_finite()) {
            warnings.push("standard errors are not finite".into());
        }
        (se, cond)
    };

    let fitted = eval_vec(&b, &x).unwrap_or_else(|_| vec![0.0; n]);
    let mut csv = format!("{xc},{yc},fitted,residual\n");
    for i in 0..n {
        csv.push_str(&format!("{},{},{},{}\n", x[i], y[i], fitted[i], y[i] - fitted[i]));
    }
    let _ = std::fs::write(out("fit.csv"), csv);

    let xmin = x.iter().copied().fold(f64::INFINITY, f64::min);
    let xmax = x.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let xs_plot: Vec<f64> = (0..200).map(|i| xmin + (xmax - xmin) * i as f64 / 199.0).collect();
    let ys_plot = eval_vec(&b, &xs_plot).unwrap_or_else(|_| vec![0.0; 200]);
    write_line_plot(
        &out("fit.png"),
        700,
        450,
        &[
            LineSeries { xs: x.clone(), ys: y.clone(), color: [31, 119, 180], dashed: false },
            LineSeries { xs: xs_plot, ys: ys_plot, color: [214, 39, 40], dashed: false },
        ],
        false,
    );

    let mut params_out = Map::new();
    let mut se_out = Map::new();
    for (k, (&bv, &sv)) in names.iter().zip(b.iter().zip(se.iter())) {
        params_out.insert(k.clone(), finite_json(bv));
        se_out.insert(k.clone(), finite_json(sv));
    }
    let s2 = if dof > 0 { rss / dof as f64 } else { f64::NAN };
    let mut out_v = json!({
        "converged": warnings.is_empty(),
        "method": "lm",
        "status": if warnings.is_empty() { "converged" } else { "stopped with warnings" },
        "evaluations": nfev,
        "n": n,
        "dof": dof,
        "rss": finite_json(rss),
        "residual_sd": if dof > 0 { finite_json(s2.sqrt()) } else { Value::Null },
        "params": params_out,
        "std_errors": se_out,
        "condition": finite_json(cond),
        "derivatives": "exact (complex step)",
        "warnings": warnings,
    });
    if let Some(preds) = req.inputs.get("predict").and_then(Value::as_array) {
        let mut pmap = Map::new();
        for xv in preds {
            if let Some(f) = xv.as_f64() {
                let pv = eval_vec(&b, &[f]).ok().and_then(|v| v.first().copied()).unwrap_or(f64::NAN);
                pmap.insert(format!("{f}"), finite_json(pv));
            }
        }
        out_v["predictions"] = Value::Object(pmap);
    }
    done(out_v);
}
