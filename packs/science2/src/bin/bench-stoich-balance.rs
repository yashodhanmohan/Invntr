#![forbid(unsafe_code)]
//! bench-stoich-balance: balance a chemical equation (ionic ones too) by an exact integer null
//! space of the composition matrix (one row per element, one for charge), molar masses from
//! formulas with brackets and hydrates, limiting reagent, theoretical and percent yield, excess.
//!
//! Reading a species: `Ca3(PO4)2`, `K4[Fe(CN)6]`, `CuSO4.5H2O` (also `·` or `*`), phase labels
//! `(s) (l) (g) (aq)` are dropped, a leading coefficient is ignored (it is computed), `e-` is the
//! electron. Charge: `SO4^2-`, `SO4(2-)`, `Fe^3+`; without a caret a trailing `<digits><sign>`
//! is a charge only for a lone element (`Fe2+`, `Mn2+`, `S2-`) or after a square bracket
//! (`[Fe(CN)6]4-`), otherwise the digits are a subscript and the charge is one (`MnO4-`, `NH4+`).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Electron mass in u (CODATA 2022). An ion's molar mass is its atoms' less charge times this.
const ELECTRON_MASS_U: f64 = 5.485_799_090_441e-4;

/// IUPAC abridged standard atomic weights (CIAAW 2021, five significant figures), g/mol.
/// Elements without a standard atomic weight are not listed: give them in `atomic_weights`.
const STD_WEIGHTS: &[(&str, f64)] = &[
    ("H", 1.008), ("He", 4.0026), ("Li", 6.94), ("Be", 9.0122), ("B", 10.81), ("C", 12.011),
    ("N", 14.007), ("O", 15.999), ("F", 18.998), ("Ne", 20.180), ("Na", 22.990), ("Mg", 24.305),
    ("Al", 26.982), ("Si", 28.085), ("P", 30.974), ("S", 32.06), ("Cl", 35.45), ("Ar", 39.95),
    ("K", 39.098), ("Ca", 40.078), ("Sc", 44.956), ("Ti", 47.867), ("V", 50.942), ("Cr", 51.996),
    ("Mn", 54.938), ("Fe", 55.845), ("Co", 58.933), ("Ni", 58.693), ("Cu", 63.546), ("Zn", 65.38),
    ("Ga", 69.723), ("Ge", 72.630), ("As", 74.922), ("Se", 78.971), ("Br", 79.904), ("Kr", 83.798),
    ("Rb", 85.468), ("Sr", 87.62), ("Y", 88.906), ("Zr", 91.224), ("Nb", 92.906), ("Mo", 95.95),
    ("Ru", 101.07), ("Rh", 102.91), ("Pd", 106.42), ("Ag", 107.87), ("Cd", 112.41), ("In", 114.82),
    ("Sn", 118.71), ("Sb", 121.76), ("Te", 127.60), ("I", 126.90), ("Xe", 131.29), ("Cs", 132.91),
    ("Ba", 137.33), ("La", 138.91), ("Ce", 140.12), ("Pr", 140.91), ("Nd", 144.24), ("Sm", 150.36),
    ("Eu", 151.96), ("Gd", 157.25), ("Tb", 158.93), ("Dy", 162.50), ("Ho", 164.93), ("Er", 167.26),
    ("Tm", 168.93), ("Yb", 173.05), ("Lu", 174.97), ("Hf", 178.49), ("Ta", 180.95), ("W", 183.84),
    ("Re", 186.21), ("Os", 190.23), ("Ir", 192.22), ("Pt", 195.08), ("Au", 196.97), ("Hg", 200.59),
    ("Tl", 204.38), ("Pb", 207.2), ("Bi", 208.98), ("Th", 232.04), ("Pa", 231.04), ("U", 238.03),
];

const MAX_SPECIES: usize = 40;
const MAX_SUBSCRIPT: i64 = 1_000_000;
const MAX_AMOUNT: f64 = 1e12;

type Res<T> = Result<T, (String, String)>;

fn err<T>(e: impl Into<String>, h: impl Into<String>) -> Res<T> {
    Err((e.into(), h.into()))
}

fn bail(e: &str, h: &str) -> ! {
    fail(e, Some(h))
}

#[derive(Clone)]
struct Species {
    /// As written, without spaces, coefficient or phase label.
    text: String,
    atoms: BTreeMap<String, i64>,
    charge: i64,
}

/// Unicode subscripts, superscripts, minus signs and hydrate dots brought to plain ASCII forms.
fn clean(s: &str) -> String {
    let mut o = String::new();
    let mut in_sup = false;
    for c in s.chars() {
        let sup = match c {
            '⁰' => Some('0'),
            '¹' => Some('1'),
            '²' => Some('2'),
            '³' => Some('3'),
            '⁴' => Some('4'),
            '⁵' => Some('5'),
            '⁶' => Some('6'),
            '⁷' => Some('7'),
            '⁸' => Some('8'),
            '⁹' => Some('9'),
            '⁺' => Some('+'),
            '⁻' => Some('-'),
            _ => None,
        };
        if let Some(a) = sup {
            if !in_sup {
                o.push('^');
                in_sup = true;
            }
            o.push(a);
            continue;
        }
        in_sup = false;
        o.push(match c {
            '₀'..='₉' => char::from_u32('0' as u32 + (c as u32 - '₀' as u32)).unwrap_or(c),
            '−' | '–' => '-',
            '∙' | '•' | '⋅' => '·',
            _ => c,
        });
    }
    o
}

fn read_int(ch: &[char], i: &mut usize) -> Res<Option<i64>> {
    let start = *i;
    let mut n: i64 = 0;
    while *i < ch.len() && ch[*i].is_ascii_digit() {
        n = n * 10 + (ch[*i] as i64 - '0' as i64);
        if n > MAX_SUBSCRIPT {
            return err("a subscript is larger than 1 000 000", "write the formula with ordinary whole-number subscripts");
        }
        *i += 1;
    }
    if *i == start {
        return Ok(None);
    }
    if n == 0 {
        return err(
            "a subscript of 0",
            "subscripts are whole numbers from 1; a non-stoichiometric formula (Fe0.95O) is not handled: scale it to whole numbers (Fe19O20)",
        );
    }
    Ok(Some(n))
}

fn add(m: &mut BTreeMap<String, i64>, sym: &str, n: i64) -> Res<()> {
    let e = m.entry(sym.to_string()).or_insert(0);
    *e = e.checked_add(n).filter(|x| *x <= MAX_SUBSCRIPT * 1000).ok_or_else(|| ("atom counts are too large".to_string(), "use smaller subscripts".to_string()))?;
    Ok(())
}

/// Elements, counts and bracketed groups up to the closing bracket `closer` (or the end).
fn parse_seq(ch: &[char], i: &mut usize, closer: Option<char>, depth: usize) -> Res<BTreeMap<String, i64>> {
    if depth > 16 {
        return err("brackets are nested more than 16 deep", "simplify the formula");
    }
    let mut m = BTreeMap::new();
    while *i < ch.len() {
        let c = ch[*i];
        if c.is_ascii_uppercase() {
            let mut sym = String::from(c);
            *i += 1;
            while *i < ch.len() && ch[*i].is_ascii_lowercase() {
                sym.push(ch[*i]);
                *i += 1;
            }
            if sym.len() > 2 {
                return err(
                    format!("'{sym}' is not an element symbol"),
                    "a symbol is one capital letter and at most one small letter: write HCl, not Hcl; NaOH, not Naoh",
                );
            }
            let n = read_int(ch, i)?.unwrap_or(1);
            add(&mut m, &sym, n)?;
        } else if let Some(cl) = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            _ => None,
        } {
            *i += 1;
            let inner = parse_seq(ch, i, Some(cl), depth + 1)?;
            if *i >= ch.len() || ch[*i] != cl {
                return err(format!("bracket '{c}' is not closed with '{cl}'"), "close every bracket: Ca3(PO4)2, K4[Fe(CN)6]");
            }
            if inner.is_empty() {
                return err("empty brackets", "put a group inside the brackets: Ca(OH)2");
            }
            *i += 1;
            let n = read_int(ch, i)?.unwrap_or(1);
            for (k, v) in inner {
                add(&mut m, &k, v.checked_mul(n).ok_or_else(|| ("atom counts are too large".to_string(), "use smaller subscripts".to_string()))?)?;
            }
        } else if Some(c) == closer {
            return Ok(m);
        } else if c.is_ascii_lowercase() {
            return err(
                format!("small letter '{c}' where an element symbol should start"),
                "element symbols start with a capital letter: write NaCl, not nacl; the electron is e-",
            );
        } else {
            return err(
                format!("unexpected character '{c}'"),
                "use element symbols, whole-number subscripts, brackets, '.' for water of crystallisation and a trailing charge: CuSO4.5H2O, SO4^2-, Fe3+",
            );
        }
    }
    Ok(m)
}

/// "+", "--", "2-", "-2", "3+": a charge. None if the text is anything else.
fn charge_token(t: &str) -> Option<i64> {
    let ch: Vec<char> = t.chars().collect();
    if ch.is_empty() || ch.len() > 4 {
        return None;
    }
    let sign = |c: char| match c {
        '+' => Some(1i64),
        '-' => Some(-1i64),
        _ => None,
    };
    if ch.iter().all(|c| *c == '+') || ch.iter().all(|c| *c == '-') {
        return sign(ch[0]).map(|s| s * ch.len() as i64);
    }
    let (s, digits) = if let Some(s) = sign(ch[ch.len() - 1]) {
        (s, &ch[..ch.len() - 1])
    } else if let Some(s) = sign(ch[0]) {
        (s, &ch[1..])
    } else {
        return None;
    };
    if digits.is_empty() || !digits.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: i64 = digits.iter().collect::<String>().parse().ok()?;
    if n == 0 { None } else { Some(s * n) }
}

fn is_lone_element(s: &str) -> bool {
    let ch: Vec<char> = s.chars().collect();
    !ch.is_empty() && ch.len() <= 2 && ch[0].is_ascii_uppercase() && ch[1..].iter().all(|c| c.is_ascii_lowercase())
}

fn parse_species(raw: &str) -> Res<Species> {
    // "H2 +" (a joining '+' with nothing after it) is not the ion H2^2+.
    let trimmed = clean(raw);
    let trimmed = trimmed.trim();
    let tail: Vec<char> = trimmed.chars().rev().skip_while(|c| *c == '+' || *c == '-').take(1).collect();
    if trimmed.len() > 1 && (trimmed.ends_with('+') || trimmed.ends_with('-')) && tail.first().is_some_and(|c| c.is_whitespace()) {
        return err(
            format!("'{trimmed}' ends in a sign set apart by a space: a '+' with no species after it, or a loose charge"),
            "write a species after every '+' (H2 + O2 -> H2O) and the charge against its formula (Fe3+, SO4^2-)",
        );
    }
    let mut s: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if s.is_empty() {
        return err("an empty species", "write a formula between the '+' signs: H2 + O2 -> H2O");
    }
    // A leading coefficient is ignored: the balance computes it.
    let nd = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if nd > 0 {
        s = s[nd..].to_string();
        if s.is_empty() {
            return err("a number with no formula after it", "write the charge after the symbol (Fe2+ or Fe^2+, not Fe+2), and a formula after every coefficient");
        }
        if s.starts_with('/') || s.starts_with('.') || s.starts_with(',') {
            return err("a fractional coefficient", "leave the coefficients out: they are computed as the smallest whole numbers");
        }
    }
    loop {
        let before = s.len();
        for lbl in ["(aq)", "(s)", "(l)", "(g)"] {
            if s.len() > lbl.len() && s.ends_with(lbl) {
                s.truncate(s.len() - lbl.len());
            }
        }
        if s.len() == before {
            break;
        }
    }
    let text = s.clone();
    if s == "e-" || s == "e" || s == "e^-" {
        return Ok(Species { text: "e-".to_string(), atoms: BTreeMap::new(), charge: -1 });
    }
    // Charge.
    let (core, charge): (String, i64) = if let Some(p) = s.find('^') {
        let tok = s[p + 1..].trim_matches(|c| c == '{' || c == '}' || c == '(' || c == ')');
        match charge_token(tok) {
            Some(q) => (s[..p].to_string(), q),
            None => return err(format!("'{}' after '^' is not a charge", &s[p + 1..]), "write the charge as ^2-, ^3+, ^- or ^+"),
        }
    } else {
        let ch: Vec<char> = s.chars().collect();
        let last = ch[ch.len() - 1];
        if last == '+' || last == '-' {
            let signs = ch.iter().rev().take_while(|c| **c == last).count();
            let rest: String = ch[..ch.len() - signs].iter().collect();
            if rest.ends_with('+') || rest.ends_with('-') {
                return err("mixed '+' and '-' at the end of a species", "give one charge: Fe3+, SO4^2-");
            }
            let unit = if last == '+' { 1 } else { -1 };
            if signs > 1 {
                (rest, unit * signs as i64)
            } else {
                let dn = rest.chars().rev().take_while(|c| c.is_ascii_digit()).count();
                let base = &rest[..rest.len() - dn];
                let digits = &rest[rest.len() - dn..];
                if dn > 0 && dn <= 2 && (base.ends_with(']') || is_lone_element(base)) {
                    let n: i64 = digits.parse().unwrap_or(0);
                    if n == 0 {
                        return err("a charge of 0 with a sign", "write the species without a charge");
                    }
                    (base.to_string(), unit * n)
                } else {
                    (rest, unit)
                }
            }
        } else if last == ')' || last == '}' {
            let open = if last == ')' { '(' } else { '{' };
            match s.rfind(open) {
                Some(p) => match charge_token(&s[p + 1..s.len() - 1]) {
                    Some(q) => (s[..p].to_string(), q),
                    None => (s.clone(), 0),
                },
                None => (s.clone(), 0),
            }
        } else {
            (s.clone(), 0)
        }
    };
    if core.is_empty() {
        return err("a charge with no formula", "write the formula before the charge: Fe3+, e- for the electron");
    }
    if charge.abs() > 99 {
        return err("a charge beyond 99", "check the charge");
    }
    // Parts joined by a hydrate dot, each with an optional multiplier.
    let mut atoms: BTreeMap<String, i64> = BTreeMap::new();
    for part in core.split(['.', '·', '*']) {
        let ch: Vec<char> = part.chars().collect();
        if ch.is_empty() {
            return err("nothing on one side of a '.'", "write a hydrate as CuSO4.5H2O");
        }
        let mut i = 0;
        let mult = read_int(&ch, &mut i)?.unwrap_or(1);
        if i >= ch.len() {
            return err("a multiplier with no formula after it", "write a hydrate as CuSO4.5H2O");
        }
        let m = parse_seq(&ch, &mut i, None, 0)?;
        if i < ch.len() {
            return err(format!("bracket '{}' closes nothing", ch[i]), "open every bracket you close: Ca3(PO4)2");
        }
        for (k, v) in m {
            add(&mut atoms, &k, v.checked_mul(mult).ok_or_else(|| ("atom counts are too large".to_string(), "use smaller subscripts".to_string()))?)?;
        }
    }
    Ok(Species { text, atoms, charge })
}

/// Splits one side at the '+' signs that join species, leaving the ones that are charges.
fn split_side(side: &str) -> Vec<String> {
    let ch: Vec<char> = side.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    for i in 0..ch.len() {
        let c = ch[i];
        if c == '+' {
            let prev = if i > 0 { ch[i - 1] } else { ' ' };
            let rest: String = ch[i + 1..].iter().filter(|x| !x.is_whitespace()).collect();
            let phase = ["(aq)", "(s)", "(l)", "(g)"].iter().any(|l| rest.starts_with(l));
            let starts = rest.chars().next().is_some_and(|n| n.is_ascii_uppercase() || n.is_ascii_digit() || n == '(' || n == '[' || n == '{' || n == 'e');
            if prev != '^' && starts && !phase {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
        }
        cur.push(c);
    }
    parts.push(cur);
    parts
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn overflow() -> (String, String) {
    ("numbers overflowed while balancing".to_string(), "use smaller subscripts or fewer species".to_string())
}

/// Smallest whole-number coefficients: the one-dimensional null space of the composition matrix
/// (rows: elements and charge; columns: species, products entered negative), by exact integer
/// Gauss-Jordan elimination. Refuses an equation with no balance or with more than one.
/// With `given` coefficients it only checks that they conserve every element and the charge.
fn balance(sp: &[Species], n_react: usize, given: Option<&[i64]>) -> Res<(Vec<i64>, Vec<String>, Vec<Vec<i128>>)> {
    let n = sp.len();
    let mut elems: Vec<String> = sp.iter().flat_map(|s| s.atoms.keys().cloned()).collect();
    elems.sort();
    elems.dedup();
    let signed = |j: usize, c: i64| if j < n_react { c as i128 } else { -(c as i128) };
    let mut rows: Vec<Vec<i128>> = elems.iter().map(|e| (0..n).map(|j| signed(j, *sp[j].atoms.get(e).unwrap_or(&0))).collect()).collect();
    rows.push((0..n).map(|j| signed(j, sp[j].charge)).collect());
    let a0 = rows.clone();
    if let Some(g) = given {
        if g.len() != n {
            return err(
                format!("coefficients has {} numbers; the equation has {n} species", g.len()),
                format!("give one whole number per species, in the order written: {}", sp.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(", ")),
            );
        }
        for (k, row) in a0.iter().enumerate() {
            let mut sum = 0i128;
            for j in 0..n {
                sum = row[j].checked_mul(g[j] as i128).and_then(|t| sum.checked_add(t)).ok_or_else(overflow)?;
            }
            if sum != 0 {
                let what = if k < elems.len() { format!("element {}", elems[k]) } else { "charge".to_string() };
                return err(
                    format!("the coefficients given do not conserve {what}: reactants minus products = {sum}"),
                    "correct the coefficients, or leave coefficients out to have them computed",
                );
            }
        }
        return Ok((g.to_vec(), elems, a0));
    }
    for (k, e) in elems.iter().enumerate() {
        let l = (0..n_react).any(|j| a0[k][j] != 0);
        let r = (n_react..n).any(|j| a0[k][j] != 0);
        if l != r {
            return err(
                format!("element {e} appears only among the {}", if l { "reactants" } else { "products" }),
                format!("add the species that carries {e} on the other side, or correct a formula"),
            );
        }
    }
    let mut piv: Vec<usize> = Vec::new();
    let mut r = 0;
    for c in 0..n {
        if r >= rows.len() {
            break;
        }
        let Some(p) = (r..rows.len()).find(|&i| rows[i][c] != 0) else { continue };
        rows.swap(r, p);
        let b = rows[r][c];
        for i in 0..rows.len() {
            if i == r || rows[i][c] == 0 {
                continue;
            }
            let a = rows[i][c];
            let mut g = 0i128;
            for j in 0..n {
                let x = rows[i][j].checked_mul(b).and_then(|x| rows[r][j].checked_mul(a).and_then(|y| x.checked_sub(y))).ok_or_else(overflow)?;
                rows[i][j] = x;
                g = gcd(g, x);
            }
            if g > 1 {
                for j in 0..n {
                    rows[i][j] /= g;
                }
            }
        }
        piv.push(c);
        r += 1;
    }
    let nullity = n - piv.len();
    if nullity == 0 {
        return err(
            "no set of coefficients conserves both atoms and charge",
            "check formulas and charges; a species may be missing (H2O, H+, OH- or e- in a redox equation)",
        );
    }
    if nullity > 1 {
        return err(
            format!("the equation has {nullity} independent balances: atoms and charge alone do not fix the coefficients"),
            "it holds more than one reaction (split it, or remove a species), or the formulas share a ratio (every species CxHyOz with H = 2 O): then give the coefficients you know, coefficients=[1,1,1,1] in the order written, and they are checked",
        );
    }
    let Some(f) = (0..n).find(|c| !piv.contains(c)) else {
        return err("internal: no free column", "report this equation");
    };
    let mut l: i128 = 1;
    for (k, &c) in piv.iter().enumerate() {
        let (p, q) = (rows[k][c], rows[k][f]);
        let d = (p / gcd(p, q)).abs();
        l = (l / gcd(l, d)).checked_mul(d).ok_or_else(overflow)?;
    }
    let mut x = vec![0i128; n];
    x[f] = l;
    for (k, &c) in piv.iter().enumerate() {
        x[c] = -(rows[k][f].checked_mul(l).ok_or_else(overflow)?) / rows[k][c];
    }
    let g = x.iter().fold(0i128, |g, &v| gcd(g, v));
    if g > 1 {
        for v in x.iter_mut() {
            *v /= g;
        }
    }
    if x.iter().filter(|v| **v < 0).count() > x.iter().filter(|v| **v > 0).count() {
        for v in x.iter_mut() {
            *v = -*v;
        }
    }
    for row in &a0 {
        let mut sum = 0i128;
        for j in 0..n {
            sum = row[j].checked_mul(x[j]).and_then(|t| sum.checked_add(t)).ok_or_else(overflow)?;
        }
        if sum != 0 {
            return err("internal: the coefficients found do not conserve atoms", "report this equation");
        }
    }
    let zero: Vec<&str> = (0..n).filter(|&j| x[j] == 0).map(|j| sp[j].text.as_str()).collect();
    if !zero.is_empty() {
        return err(
            format!("the only balance leaves out {}: its coefficient is 0", zero.join(", ")),
            "remove it, or correct a formula so that it takes part",
        );
    }
    let neg: Vec<&str> = (0..n).filter(|&j| x[j] < 0).map(|j| sp[j].text.as_str()).collect();
    if !neg.is_empty() {
        return err(
            format!("the only balance needs {} on the other side of the arrow", neg.join(", ")),
            "move it across, or correct a formula or a charge",
        );
    }
    let mut coef = Vec::with_capacity(n);
    for v in &x {
        coef.push(i64::try_from(*v).map_err(|_| overflow())?);
    }
    Ok((coef, elems, a0))
}

fn molar_mass(s: &Species, w: &BTreeMap<String, f64>) -> Res<f64> {
    let mut m = -(s.charge as f64) * ELECTRON_MASS_U;
    for (el, n) in &s.atoms {
        let Some(a) = w.get(el) else {
            return err(
                format!("no standard atomic weight for element '{el}' (in {})", s.text),
                format!("check the symbol's spelling and capitals, or give its weight: atomic_weights={{\"{el}\": 98.0}}"),
            );
        };
        m += *n as f64 * a;
    }
    Ok(m)
}

fn weights(req: &Request) -> BTreeMap<String, f64> {
    let mut w: BTreeMap<String, f64> = STD_WEIGHTS.iter().map(|(s, m)| (s.to_string(), *m)).collect();
    match req.inputs.get("atomic_weights") {
        None | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            for (k, val) in o {
                if !is_lone_element(k) {
                    bail(&format!("atomic_weights: '{k}' is not an element symbol"), "use a capital letter and at most one small letter: {\"Tc\": 98.0}");
                }
                let Some(x) = val.as_f64().filter(|x| x.is_finite() && *x > 0.0 && *x <= 1000.0) else {
                    bail(&format!("atomic_weights.{k} must be a number above 0 and at most 1000 g/mol"), "write for example {\"D\": 2.014}");
                };
                w.insert(k.clone(), x);
            }
        }
        Some(_) => bail("atomic_weights must be an object", "write for example atomic_weights={\"H\": 1.0, \"O\": 16.0}"),
    }
    w
}

/// Hill order: C, H, then the rest by the alphabet; all by the alphabet without carbon.
fn hill(s: &Species) -> String {
    let mut keys: Vec<&String> = s.atoms.keys().collect();
    if s.atoms.contains_key("C") {
        keys.sort_by_key(|k| (if k.as_str() == "C" { 0 } else if k.as_str() == "H" { 1 } else { 2 }, k.to_string()));
    }
    let mut o = String::new();
    for k in keys {
        o.push_str(k);
        if s.atoms[k] != 1 {
            o.push_str(&s.atoms[k].to_string());
        }
    }
    if o.is_empty() {
        o.push('e');
    }
    if s.charge != 0 {
        o.push('^');
        if s.charge.abs() != 1 {
            o.push_str(&s.charge.abs().to_string());
        }
        o.push(if s.charge > 0 { '+' } else { '-' });
    }
    o
}

fn find_species(key: &str, sp: &[Species]) -> Res<usize> {
    let k = parse_species(key)?;
    if let Some(i) = sp.iter().position(|s| s.text == k.text) {
        return Ok(i);
    }
    let m: Vec<usize> = (0..sp.len()).filter(|&i| sp[i].atoms == k.atoms && sp[i].charge == k.charge).collect();
    if m.len() == 1 {
        Ok(m[0])
    } else {
        err(
            format!("'{key}' is not a species of the equation"),
            format!("use one of: {}", sp.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(", ")),
        )
    }
}

fn csv_num(x: Option<f64>) -> String {
    match x {
        Some(v) if v.is_finite() => format!("{v}"),
        _ => String::new(),
    }
}

fn opt(x: Option<f64>) -> Value {
    x.map(finite_json).unwrap_or(Value::Null)
}

fn main() {
    let req = Request::read();
    let equation = req.str("equation").unwrap_or("").trim().to_string();
    let formula = req.str("formula").unwrap_or("").trim().to_string();
    if equation.is_empty() && formula.is_empty() {
        bail(
            "nothing to do: 'equation' and 'formula' are both empty",
            "write equation=\"C3H8 + O2 -> CO2 + H2O\" to balance, or formula=\"CuSO4.5H2O\" for a molar mass",
        );
    }
    if equation.chars().count() > 2000 || formula.chars().count() > 500 {
        bail("the text is too long (equation: 2000 characters at most, formula: 500)", "give one reaction, one formula");
    }
    let w = weights(&req);
    let mut v = Map::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut ok = true;

    // One formula: molar mass and composition.
    if formula.is_empty() {
        for k in ["formula_hill", "molar_mass_g_per_mol", "formula_charge", "composition"] {
            v.insert(k.to_string(), Value::Null);
        }
    } else {
        let s = parse_species(&formula).unwrap_or_else(|(e, h)| bail(&format!("formula '{formula}': {e}"), &h));
        let m = molar_mass(&s, &w).unwrap_or_else(|(e, h)| bail(&e, &h));
        let mut rows = Vec::new();
        let mut csv = String::from("element,count,mass_g_per_mol,mass_pct\n");
        for (el, n) in &s.atoms {
            let part = *n as f64 * w[el];
            let pct = 100.0 * part / m;
            rows.push(json!({"name": el, "count": n, "atomic_weight_g_per_mol": w[el], "mass_g_per_mol": finite_json(part), "mass_pct": finite_json(pct)}));
            csv.push_str(&format!("{el},{n},{part},{pct}\n"));
        }
        let _ = std::fs::write(out("composition.csv"), csv);
        v.insert("formula_hill".into(), json!(hill(&s)));
        v.insert("molar_mass_g_per_mol".into(), finite_json(m));
        v.insert("formula_charge".into(), json!(s.charge));
        v.insert("composition".into(), Value::Array(rows));
    }

    let eq_keys = [
        "balanced_equation", "coefficients", "coefficients_given", "species", "coefficient_sum", "charge_per_side", "limiting_reagent", "extent_mol", "product",
        "theoretical_yield_g", "theoretical_yield_mol", "percent_yield_pct", "excess_left_g", "atom_economy_pct", "species_table", "atom_balance",
    ];
    if equation.is_empty() {
        for k in eq_keys {
            v.insert(k.to_string(), Value::Null);
        }
        let unused: Vec<&str> = ["masses_g", "moles_mol", "actual_yield_g", "coefficients"]
            .into_iter()
            .filter(|k| match req.inputs.get(*k) {
                None | Some(Value::Null) => false,
                Some(Value::Object(o)) => !o.is_empty(),
                Some(Value::Array(a)) => !a.is_empty(),
                Some(_) => true,
            })
            .chain(req.str("product").filter(|p| !p.trim().is_empty()).map(|_| "product"))
            .collect();
        if !unused.is_empty() {
            warnings.push(format!("{} not used: there is no equation", unused.join(", ")));
        }
    } else {
        let mut eqn = clean(&equation);
        for a in ["<=>", "<->", "=>", "→", "⟶", "⇌", "⇄", "↔"] {
            eqn = eqn.replace(a, "->");
        }
        while eqn.contains(" -->") {
            eqn = eqn.replace(" -->", " ->");
        }
        let sides: Vec<&str> = if eqn.contains("->") { eqn.split("->").collect() } else { eqn.split('=').collect() };
        if sides.len() != 2 {
            bail(
                &format!("the equation needs exactly one arrow; found {}", sides.len().saturating_sub(1)),
                "write reactants -> products, for example \"H2 + O2 -> H2O\" ('=' also works)",
            );
        }
        let mut sp: Vec<Species> = Vec::new();
        let mut n_react = 0;
        for (si, side) in sides.iter().enumerate() {
            let name = if si == 0 { "reactant" } else { "product" };
            if side.trim().is_empty() {
                bail(&format!("no {name}s: one side of the arrow is empty"), "write reactants -> products, for example \"H2 + O2 -> H2O\"");
            }
            for part in split_side(side) {
                let s = parse_species(&part).unwrap_or_else(|(e, h)| bail(&format!("{name} '{}': {e}", part.trim()), &h));
                if let Some(j) = sp.iter().position(|o| o.text == s.text) {
                    if (j < n_react) == (si == 0) || si == 0 {
                        bail(&format!("{} is written twice among the {name}s", s.text), "write each species once; the coefficients are computed");
                    }
                    bail(
                        &format!("{} is on both sides of the arrow", s.text),
                        "cancel it: a catalyst, solvent or spectator ion does not belong in the balance",
                    );
                }
                sp.push(s);
            }
            if si == 0 {
                n_react = sp.len();
            }
        }
        let n = sp.len();
        if n > MAX_SPECIES {
            bail(&format!("{n} species; at most {MAX_SPECIES}"), "give one reaction");
        }
        let given: Option<Vec<i64>> = match req.inputs.get("coefficients") {
            None | Some(Value::Null) => None,
            Some(Value::Array(a)) if a.is_empty() => None,
            Some(Value::Array(a)) => Some(
                a.iter()
                    .map(|x| {
                        x.as_i64().filter(|c| *c >= 1 && *c <= MAX_SUBSCRIPT).unwrap_or_else(|| {
                            bail(
                                &format!("coefficients: {x} is not a whole number from 1 to 1 000 000"),
                                "give positive whole numbers, one per species in the order written: coefficients=[2,1,2]",
                            )
                        })
                    })
                    .collect(),
            ),
            Some(_) => bail("coefficients must be a list of whole numbers", "write for example coefficients=[2,1,2], or leave it out to have them computed"),
        };
        let coefficients_given = given.is_some();
        let (coef, elems, a0) = balance(&sp, n_react, given.as_deref()).unwrap_or_else(|(e, h)| bail(&e, &h));
        let mm: Vec<f64> = sp.iter().map(|s| molar_mass(s, &w).unwrap_or_else(|(e, h)| bail(&e, &h))).collect();

        let term = |j: usize| if coef[j] == 1 { sp[j].text.clone() } else { format!("{} {}", coef[j], sp[j].text) };
        let balanced = format!(
            "{} -> {}",
            (0..n_react).map(term).collect::<Vec<_>>().join(" + "),
            (n_react..n).map(term).collect::<Vec<_>>().join(" + ")
        );
        let charge_side: Option<i64> = (0..n_react)
            .try_fold(0i128, |a, j| (coef[j] as i128).checked_mul(sp[j].charge as i128).and_then(|t| a.checked_add(t)))
            .and_then(|q| i64::try_from(q).ok());

        // Amounts of reactants.
        let mut given_mol: Vec<Option<f64>> = vec![None; n];
        for (inp, is_mass, unit) in [("masses_g", true, "g"), ("moles_mol", false, "mol")] {
            match req.inputs.get(inp) {
                None | Some(Value::Null) => {}
                Some(Value::Object(o)) => {
                    for (k, val) in o {
                        let j = find_species(k, &sp).unwrap_or_else(|(e, h)| bail(&format!("{inp}: {e}"), &h));
                        if j >= n_react {
                            bail(
                                &format!("{inp}: {} is a product; amounts are given for reactants", sp[j].text),
                                "give the measured mass of the product as actual_yield_g, and name it in 'product'",
                            );
                        }
                        let Some(x) = val.as_f64().filter(|x| x.is_finite() && *x > 0.0 && *x <= MAX_AMOUNT) else {
                            bail(&format!("{inp}.{k} must be a number above 0 and at most 1e12 {unit}"), &format!("write for example {inp}={{\"{k}\": 4.0}}; leave a reactant out to treat it as in excess"));
                        };
                        if given_mol[j].is_some() {
                            bail(&format!("the amount of {} is given twice", sp[j].text), "give each reactant once, in masses_g or in moles_mol");
                        }
                        given_mol[j] = Some(if is_mass { x / mm[j] } else { x });
                    }
                }
                Some(_) => bail(&format!("{inp} must be an object"), &format!("write for example {inp}={{\"H2\": 4.0, \"O2\": 16.0}}")),
            }
        }
        let mut lim: Option<(f64, usize)> = None;
        for j in 0..n_react {
            if let Some(nm) = given_mol[j] {
                let e = nm / coef[j] as f64;
                if lim.is_none_or(|(b, _)| e < b) {
                    lim = Some((e, j));
                }
            }
        }
        // The product whose yield is reported.
        let pj = match req.str("product").map(str::trim).filter(|p| !p.is_empty()) {
            None => n_react,
            Some(p) => {
                let j = find_species(p, &sp).unwrap_or_else(|(e, h)| bail(&format!("product: {e}"), &h));
                if j < n_react {
                    bail(
                        &format!("product: {} is a reactant", sp[j].text),
                        &format!("name one of the products: {}", sp[n_react..].iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(", ")),
                    );
                }
                j
            }
        };
        let actual = match req.inputs.get("actual_yield_g") {
            None | Some(Value::Null) => None,
            Some(a) => match a.as_f64().filter(|x| x.is_finite() && *x >= 0.0 && *x <= MAX_AMOUNT) {
                Some(x) => Some(x),
                None => bail("actual_yield_g must be a number from 0 to 1e12 g", "give the mass of product you weighed, in grams"),
            },
        };
        let xi = lim.map(|(e, _)| e);
        let theo_mol = xi.map(|e| e * coef[pj] as f64);
        let theo_g = theo_mol.map(|m| m * mm[pj]);
        let mut pct = None;
        if let Some(a) = actual {
            match theo_g {
                Some(t) if t > 0.0 => {
                    let p = 100.0 * a / t;
                    pct = Some(p);
                    if p > 100.0 * (1.0 + 1e-9) {
                        ok = false;
                        warnings.push(format!(
                            "the actual yield of {} ({a} g) is above the theoretical yield ({t:.6} g): the product is wet or impure, or an amount is wrong",
                            sp[pj].text
                        ));
                    }
                }
                _ => warnings.push("actual_yield_g is not used: no reactant amounts were given (masses_g or moles_mol)".to_string()),
            }
        }
        let react_mass: f64 = (0..n_react).map(|j| coef[j] as f64 * mm[j]).sum();
        let economy = if react_mass > 0.0 { Some(100.0 * coef[pj] as f64 * mm[pj] / react_mass) } else { None };

        let mut excess_total = None;
        let mut rows = Vec::new();
        let mut csv = String::from("species,side,coefficient,charge,molar_mass_g_per_mol,given_g,given_mol,reacts_g,reacts_mol,final_g,final_mol,limiting\n");
        if let Some((e, lj)) = lim {
            let missing: Vec<&str> = (0..n_react).filter(|&j| given_mol[j].is_none()).map(|j| sp[j].text.as_str()).collect();
            if !missing.is_empty() {
                warnings.push(format!("no amount given for {}: taken to be in excess", missing.join(", ")));
            }
            let tied: Vec<&str> = (0..n_react)
                .filter(|&j| j != lj && given_mol[j].is_some_and(|nm| (nm / coef[j] as f64 - e).abs() <= 1e-9 * e))
                .map(|j| sp[j].text.as_str())
                .collect();
            if !tied.is_empty() {
                warnings.push(format!("{} and {} are in the exact ratio of the equation: neither is left over", sp[lj].text, tied.join(", ")));
            }
        }
        for j in 0..n {
            let is_react = j < n_react;
            let reacts_mol = xi.map(|e| e * coef[j] as f64);
            let reacts_g = reacts_mol.map(|m| m * mm[j]);
            let is_lim = lim.is_some_and(|(_, lj)| lj == j);
            let final_mol = if !is_react {
                reacts_mol
            } else if is_lim {
                Some(0.0)
            } else {
                match (given_mol[j], reacts_mol) {
                    (Some(g), Some(r)) => Some((g - r).max(0.0)),
                    _ => None,
                }
            };
            let final_g = final_mol.map(|m| m * mm[j]);
            if is_react && given_mol[j].is_some() {
                if let Some(fg) = final_g {
                    excess_total = Some(excess_total.unwrap_or(0.0) + fg);
                }
            }
            let given_g = given_mol[j].map(|m| m * mm[j]);
            let side = if is_react { "reactant" } else { "product" };
            rows.push(json!({
                "name": sp[j].text, "side": side, "coefficient": coef[j], "charge": sp[j].charge,
                "molar_mass_g_per_mol": finite_json(mm[j]),
                "given_g": opt(given_g), "given_mol": opt(given_mol[j]),
                "reacts_g": opt(reacts_g), "reacts_mol": opt(reacts_mol),
                "final_g": opt(final_g), "final_mol": opt(final_mol),
                "limiting": is_lim,
            }));
            csv.push_str(&format!(
                "{},{side},{},{},{},{},{},{},{},{},{},{}\n",
                sp[j].text, coef[j], sp[j].charge, mm[j],
                csv_num(given_g), csv_num(given_mol[j]), csv_num(reacts_g), csv_num(reacts_mol), csv_num(final_g), csv_num(final_mol), is_lim
            ));
        }
        let _ = std::fs::write(out("species.csv"), csv);

        // Atoms and charge on each side, counted with the coefficients found.
        let mut bal_rows = Vec::new();
        let mut bal_csv = String::from("conserved,reactant_side,product_side\n");
        for (k, row) in a0.iter().enumerate() {
            let name = if k < elems.len() { elems[k].clone() } else { "charge".to_string() };
            let l: i128 = (0..n_react).map(|j| row[j] * coef[j] as i128).sum();
            let r: i128 = (n_react..n).map(|j| -row[j] * coef[j] as i128).sum();
            let (l, r) = (l as i64, r as i64);
            bal_rows.push(json!({"name": name, "reactant_side": l, "product_side": r}));
            bal_csv.push_str(&format!("{name},{l},{r}\n"));
        }
        let _ = std::fs::write(out("atom_balance.csv"), bal_csv);

        v.insert("balanced_equation".into(), json!(balanced));
        v.insert("coefficients".into(), json!(coef));
        v.insert("coefficients_given".into(), json!(coefficients_given));
        v.insert("species".into(), json!(sp.iter().map(|s| s.text.clone()).collect::<Vec<_>>()));
        v.insert("coefficient_sum".into(), json!(coef.iter().sum::<i64>()));
        v.insert("charge_per_side".into(), json!(charge_side));
        v.insert("limiting_reagent".into(), lim.map(|(_, j)| json!(sp[j].text)).unwrap_or(Value::Null));
        v.insert("extent_mol".into(), opt(xi));
        v.insert("product".into(), json!(sp[pj].text));
        v.insert("theoretical_yield_g".into(), opt(theo_g));
        v.insert("theoretical_yield_mol".into(), opt(theo_mol));
        v.insert("percent_yield_pct".into(), opt(pct));
        v.insert("excess_left_g".into(), opt(excess_total));
        v.insert("atom_economy_pct".into(), opt(economy));
        v.insert("species_table".into(), Value::Array(rows));
        v.insert("atom_balance".into(), Value::Array(bal_rows));
    }
    v.insert("ok".into(), json!(ok));
    v.insert("warnings".into(), json!(warnings));
    done(Value::Object(v))
}
