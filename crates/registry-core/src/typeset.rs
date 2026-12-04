//! Typesetting for people: math written as plain text, shown the way a person writes it.
//!
//! Manifests, readings and labels are plain text, because agents read the same text over MCP and
//! it is fingerprinted. People see it through this pass instead: `x^2` → x², `sqrt(` → √(,
//! `lambda` → λ, `1e-6` → 10⁻⁶, `+-` → ±, `x0` → x₀, `H2O` → H₂O, `10 kohm` → 10 kΩ,
//! `60 deg` → 60°, `100 x 10` → 100 × 10. The source text never changes; only what is shown.
//!
//! **Math is marked.** Text written with `$…$` has its math parsed ([`crate::math`]): MathML on web
//! pages, one line of Unicode elsewhere, and nothing outside the `$…$` is guessed at. Text without
//! any `$` (written before math was marked) still gets the old guesses below, which are frozen:
//! new notation goes into the math subset, never into the guesses.
//!
//! [`plain`] gives text for any surface (the viewer, its HUD, terminals); [`html`] escapes it, sets
//! math as MathML and file names and `snake_case` names in `<code>`; [`check`] is the package rule;
//! [`sentences`] splits a summary so the first sentence can lead. The site calls the same code
//! (`invntr typeset`), so every surface shows the same thing.

/// A piece of text: words, or math written between `$…$`.
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    Text(String),
    Math(String),
}

/// Split text at unescaped `$` (`\$` is a dollar sign). `None` when the `$` are unbalanced.
pub fn segments(s: &str) -> Option<Vec<Segment>> {
    let b: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut cur = String::new();
    let mut in_math = false;
    let mut i = 0;
    while i < b.len() {
        if b[i] == '\\' && b.get(i + 1) == Some(&'$') {
            cur.push_str(if in_math { "\\$" } else { "$" });
            i += 2;
            continue;
        }
        if b[i] == '$' {
            let piece = std::mem::take(&mut cur);
            if in_math {
                out.push(Segment::Math(piece));
            } else if !piece.is_empty() {
                out.push(Segment::Text(piece));
            }
            in_math = !in_math;
            i += 1;
            continue;
        }
        cur.push(b[i]);
        i += 1;
    }
    if in_math {
        return None;
    }
    if !cur.is_empty() {
        out.push(Segment::Text(cur));
    }
    Some(out)
}

/// Whether the text marks its math with `$…$` (then nothing outside the math is guessed at).
fn marked(s: &str) -> bool {
    s.contains('$')
}

/// Check every `$…$` in a text: balanced, and inside Invntr's math subset ([`crate::math`]).
pub fn check(s: &str) -> Result<(), String> {
    if !marked(s) {
        return Ok(());
    }
    let segs = segments(s).ok_or_else(|| "a $ opens math that is never closed (write a dollar sign as \\$)".to_string())?;
    for seg in segs {
        if let Segment::Math(m) = seg {
            crate::math::parse(&m).map_err(|e| format!("in ${m}$: {e}"))?;
        }
    }
    Ok(())
}

/// A number as a person writes it: plain decimals in the middle range (0.345454, 1995.3), powers
/// of ten outside it (10⁻⁶, 2.5 × 10¹¹, −3 × 10⁻⁹). Up to 6 significant figures, no trailing zeros.
pub fn number(x: f64) -> String {
    if !x.is_finite() {
        return if x.is_nan() { "not a number".into() } else if x > 0.0 { "∞".into() } else { "−∞".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    let a = x.abs();
    let sign = if x < 0.0 { "−" } else { "" };
    if (1e-3..1e7).contains(&a) {
        let digits = (5 - a.log10().floor() as i32).clamp(0, 9) as usize;
        let t = format!("{a:.digits$}");
        let t = if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t };
        return format!("{sign}{t}");
    }
    let mut e = a.log10().floor() as i32;
    let mut m = a / 10f64.powi(e);
    let mut ms = format!("{m:.5}");
    if ms.starts_with("10") {
        e += 1;
        m /= 10.0;
        ms = format!("{m:.5}");
    }
    let ms = ms.trim_end_matches('0').trim_end_matches('.').to_string();
    let exp = format!("{}{}", if e < 0 { "⁻" } else { "" }, sup(&e.abs().to_string()).unwrap_or_default());
    if ms == "1" { format!("{sign}10{exp}") } else { format!("{sign}{ms} × 10{exp}") }
}

/// Text for any surface that shows one line of Unicode (the viewer, its HUD, terminals).
pub fn plain(s: &str) -> String {
    if !marked(s) {
        return s.to_string();
    }
    let Some(segs) = segments(s) else { return s.to_string() };
    segs.iter()
        .map(|seg| match seg {
            Segment::Text(t) => t.clone(),
            Segment::Math(m) => crate::math::parse(m).map(|n| crate::math::linear(&n)).unwrap_or_else(|_| format!("${m}$")),
        })
        .collect()
}

/// [`plain`] for surfaces with a small font (the viewer, its HUD): math in the small-font form
/// ([`crate::math::linear_basic`]).
pub fn plain_basic(s: &str) -> String {
    if !marked(s) {
        return s.to_string();
    }
    let Some(segs) = segments(s) else { return s.to_string() };
    segs.iter()
        .map(|seg| match seg {
            Segment::Text(t) => t.clone(),
            Segment::Math(m) => crate::math::parse(m).map(|n| crate::math::linear_basic(&n)).unwrap_or_else(|_| format!("${m}$")),
        })
        .collect()
}

/// Text for a web page: escaped, math as MathML, file names and `snake_case` names in `<code>`.
pub fn html(s: &str) -> String {
    if !marked(s) {
        return code_spans(&escape(s));
    }
    let Some(segs) = segments(s) else { return code_spans(&escape(s)) };
    segs.iter()
        .map(|seg| match seg {
            Segment::Text(t) => code_spans(&escape(t)),
            Segment::Math(m) => crate::math::parse(m).map(|n| crate::math::mathml(&n, false)).unwrap_or_else(|_| format!("<code>${}$</code>", escape(m))),
        })
        .collect()
}

pub fn escape(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#x27;")
}

/// Sentences of a summary, split at ". " / "; " boundaries that start a new sentence, never at
/// abbreviations (e.g., i.e., vs., et al.) or inside brackets.
pub fn sentences(s: &str) -> Vec<String> {
    const ABBR: &[&str] = &["e.g", "i.e", "vs", "etc", "al", "approx", "Fig", "Eq", "eq", "Ref", "No", "cf", "resp", "incl"];
    let b: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut start = 0;
    let mut depth = 0i32;
    let mut in_math = false;
    for i in 0..b.len() {
        if b[i] == '$' && (i == 0 || b[i - 1] != '\\') {
            in_math = !in_math;
            continue;
        }
        if in_math {
            continue;
        }
        match b[i] {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            '.' if depth == 0 && i + 2 < b.len() && b[i + 1] == ' ' && (b[i + 2].is_uppercase() || b[i + 2].is_ascii_digit()) => {
                let word: String = b[start..i].iter().collect::<String>().rsplit(|c: char| c == ' ' || c == '(').next().unwrap_or("").to_string();
                let single_initial = word.chars().count() == 1 && word.chars().all(|c| c.is_uppercase());
                if ABBR.iter().any(|a| word.eq_ignore_ascii_case(a)) || single_initial || word.ends_with(char::is_numeric) && b[i + 2].is_ascii_digit() {
                    continue;
                }
                out.push(b[start..=i].iter().collect::<String>().trim().to_string());
                start = i + 2;
            }
            _ => {}
        }
    }
    let rest: String = b[start..].iter().collect::<String>().trim().to_string();
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

// ---------------------------------------------------------------- units and numbers

const SUP: &[(char, char)] = &[('0', '⁰'), ('1', '¹'), ('2', '²'), ('3', '³'), ('4', '⁴'), ('5', '⁵'), ('6', '⁶'), ('7', '⁷'), ('8', '⁸'), ('9', '⁹'), ('+', '⁺'), ('-', '⁻')];

fn sup(s: &str) -> Option<String> {
    s.chars().map(|c| SUP.iter().find(|(a, _)| *a == c).map(|(_, b)| *b)).collect()
}

/// A unit string as people write it. Units have a grammar (the kernel's `units.rs`: symbols with
/// an SI prefix and a power, multiplied by spaces, divided by `/`), so this is exact, not a guess:
/// `m^2` → m², `kg/m^3` → kg/m³, `s^-1` → s⁻¹, `m2` → m², `deg` → °, `degC` → °C, `ohm` → Ω,
/// `kohm` → kΩ, `um` → µm, `us` → µs, `Angstrom` → Å. `1` (a plain number) shows as nothing.
pub fn unit(u: &str) -> String {
    let u = u.trim();
    if u == "1" {
        return String::new();
    }
    let b: Vec<char> = u.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_alphabetic() || b[i] == '%' {
            let start = i;
            while i < b.len() && (b[i].is_alphabetic() || b[i] == '%') {
                i += 1;
            }
            let word: String = b[start..i].iter().collect();
            out += &unit_symbol(&word);
            // a power: ^2, ^-1, or digits right after the symbol (m2, mm3)
            let mut j = i;
            if j < b.len() && b[j] == '^' {
                j += 1;
            }
            let ds = j;
            if j < b.len() && (b[j] == '-' || b[j] == '+') {
                j += 1;
            }
            let dd = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > dd && (ds > i || ds == i) {
                let p: String = b[ds..j].iter().collect();
                out += &sup(&p).unwrap_or(p);
                i = j;
            }
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn unit_symbol(w: &str) -> String {
    const MICRO: &[&str] = &["m", "s", "F", "H", "A", "V", "W", "L", "M", "mol", "g", "N", "Pa", "rad", "J", "S", "T", "C", "Hz"];
    match w {
        "deg" | "degree" | "degrees" => "°".into(),
        "degC" => "°C".into(),
        "degF" => "°F".into(),
        "ohm" | "Ohm" | "ohms" => "Ω".into(),
        "kohm" | "kOhm" => "kΩ".into(),
        "Mohm" | "MOhm" => "MΩ".into(),
        "mohm" | "mOhm" => "mΩ".into(),
        "Angstrom" | "Angstroms" | "angstrom" => "Å".into(),
        w if w.len() > 1 && w.starts_with('u') && MICRO.contains(&&w[1..]) => format!("µ{}", &w[1..]),
        w => w.to_string(),
    }
}

// ---------------------------------------------------------------- html

/// File names (`out/poles.csv`) and `snake_case` names (`rel_tol`) in `<code>`.
fn code_spans(s: &str) -> String {
    const EXT: &[&str] = &["csv", "png", "glb", "json", "pdb", "cif", "step", "stp", "stl", "svg", "txt", "gb", "fasta", "xyz", "mol", "sdf", "dxf", "dwg", "pdf", "md", "py", "rs", "toml", "wav", "html"];
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 16);
    let mut i = 0;
    let tokch = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-' | '*' | '@');
    while i < b.len() {
        if tokch(b[i]) && (i == 0 || !tokch(b[i - 1])) {
            let mut j = i;
            while j < b.len() && tokch(b[j]) {
                j += 1;
            }
            // a sentence's full stop is not part of the name
            let mut end = j;
            while end > i && matches!(b[end - 1], '.' | '-' | '/') {
                end -= 1;
            }
            let tok: String = b[i..end].iter().collect();
            let is_file = tok.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && EXT.contains(&ext) && stem.chars().any(|c| c.is_ascii_alphabetic()));
            let is_snake = tok.contains('_') && tok.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '*')) && tok.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '*');
            if is_file || is_snake {
                out += &format!("<code>{tok}</code>");
                out.extend(&b[end..j]);
            } else {
                out.extend(&b[i..j]);
            }
            i = j;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases both sites must show the same way (the site's Python port reads this file too).
    #[test]
    fn numbers() {
        for (x, want) in [(1e-6, "10⁻⁶"), (2.5e11, "2.5 × 10¹¹"), (-3e-9, "−3 × 10⁻⁹"), (0.345454, "0.345454"), (1995.3, "1995.3"), (2.0, "2"),
                          (9.9999999e-5, "10⁻⁴"), (1.25e-3, "0.00125"), (6.02214076e23, "6.02214 × 10²³"), (0.0, "0"), (-0.5, "−0.5")] {
            assert_eq!(number(x), want, "{x}");
        }
    }

    #[test]
    fn shared_cases() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../tests/typeset_cases.json")).unwrap();
        let mut bad = vec![];
        for c in cases["plain"].as_array().unwrap() {
            let (src, want) = (c[0].as_str().unwrap(), c[1].as_str().unwrap());
            let got = plain(src);
            if got != want {
                bad.push(format!("plain({src:?})\n   got  {got:?}\n   want {want:?}"));
            }
        }
        for c in cases["html"].as_array().unwrap() {
            let (src, want) = (c[0].as_str().unwrap(), c[1].as_str().unwrap());
            let got = html(src);
            if got != want {
                bad.push(format!("html({src:?})\n   got  {got:?}\n   want {want:?}"));
            }
        }
        for c in cases["units"].as_array().unwrap() {
            let (src, want) = (c[0].as_str().unwrap(), c[1].as_str().unwrap());
            if unit(src) != want {
                bad.push(format!("unit({src:?})\n   got  {:?}\n   want {want:?}", unit(src)));
            }
        }
        for c in cases["sentences"].as_array().unwrap() {
            let src = c[0].as_str().unwrap();
            let want: Vec<String> = c[1].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
            let got = sentences(src);
            if got != want {
                bad.push(format!("sentences({src:?})\n   got  {got:?}\n   want {want:?}"));
            }
        }
        assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    }
}
