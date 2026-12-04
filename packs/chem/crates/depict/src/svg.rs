//! SVG export of a [`Drawing`]: black lines and labels on a transparent page, sized to the
//! structure. Text uses the reader's sans-serif font; label layout uses [`crate::GLYPH_EM`].

use std::fmt::Write as _;

use crate::{Drawing, SMALL, Script, Stroke, Style};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `px_per_bond` is the drawn length of one bond in SVG pixels (30 is a comfortable default).
pub fn to_svg(d: &Drawing, style: &Style, px_per_bond: f64) -> String {
    let k = if px_per_bond.is_finite() && px_per_bond > 0.0 { px_per_bond } else { 30.0 };
    let (lo, hi) = d.bounds(style).unwrap_or(([0.0, 0.0], [1.0, 1.0]));
    let (w, h) = ((hi[0] - lo[0]) * k, (hi[1] - lo[1]) * k);
    // Drawing y points up, SVG y points down.
    let x = |v: f64| (v - lo[0]) * k;
    let y = |v: f64| (hi[1] - v) * k;
    let mut s = String::new();
    let _ = writeln!(s, r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.1}" height="{h:.1}" viewBox="0 0 {w:.1} {h:.1}">"#);
    let _ = writeln!(s, r#"<g stroke="black" stroke-width="{:.2}" stroke-linecap="round" fill="none">"#, style.line_width * k);
    for l in &d.lines {
        let dash = if l.stroke == Stroke::Dashed { format!(r#" stroke-dasharray="{:.1} {:.1}""#, 0.1 * k, 0.08 * k) } else { String::new() };
        let _ = writeln!(s, r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}"{dash}/>"#, x(l.a[0]), y(l.a[1]), x(l.b[0]), y(l.b[1]));
    }
    s.push_str("</g>\n");
    for w in &d.wedges {
        if w.hashed {
            let _ = writeln!(s, r#"<g stroke="black" stroke-width="{:.2}" stroke-linecap="butt">"#, style.line_width * k);
            for (a, b) in w.rungs(7) {
                let _ = writeln!(s, r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}"/>"#, x(a[0]), y(a[1]), x(b[0]), y(b[1]));
            }
            s.push_str("</g>\n");
        } else {
            let _ = writeln!(
                s,
                r#"<polygon points="{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}" fill="black"/>"#,
                x(w.tip[0]),
                y(w.tip[1]),
                x(w.base[0][0]),
                y(w.base[0][1]),
                x(w.base[1][0]),
                y(w.base[1][1])
            );
        }
    }
    if !d.strokes.is_empty() {
        let _ = writeln!(s, r#"<g stroke="black" stroke-width="{:.2}" stroke-linecap="round">"#, style.line_width * k);
        for st in &d.strokes {
            let _ = writeln!(s, r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}"/>"#, x(st.a[0]), y(st.a[1]), x(st.b[0]), y(st.b[1]));
        }
        s.push_str("</g>\n");
    }
    for h in &d.heads {
        let p = h.points;
        let _ = writeln!(
            s,
            r#"<polygon points="{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}" fill="black"/>"#,
            x(p[0][0]),
            y(p[0][1]),
            x(p[1][0]),
            y(p[1][1]),
            x(p[2][0]),
            y(p[2][1])
        );
    }
    let font = style.font_size * k;
    for t in &d.texts {
        let size = font * 0.6;
        let lines: Vec<&str> = t.text.lines().collect();
        let n = lines.len().max(1) as f64;
        for (i, line) in lines.iter().enumerate() {
            let dy = (i as f64 - (n - 1.0) / 2.0) * size * 1.2 + 0.35 * size;
            let _ = writeln!(
                s,
                r#"<text x="{:.2}" y="{:.2}" font-family="Arial, Helvetica, sans-serif" font-size="{size:.1}" text-anchor="middle" fill="black">{}</text>"#,
                x(t.at[0]),
                y(t.at[1]) + dy,
                esc(line)
            );
        }
    }
    for n in &d.notes {
        let _ = writeln!(
            s,
            r#"<text x="{:.2}" y="{:.2}" font-family="Arial, Helvetica, sans-serif" font-size="{:.1}" font-style="italic" text-anchor="middle" fill="black">{}</text>"#,
            x(n.at[0]),
            y(n.at[1]) + 0.2 * font,
            font * 0.6,
            esc(&n.text)
        );
    }
    let _ = writeln!(s, r#"<g font-family="Arial, Helvetica, sans-serif" font-size="{font:.1}">"#);
    for label in &d.labels {
        let x0 = x(label.extent(style.font_size).0);
        // Centre the capitals on the atom: cap height is about 0.7 em.
        let baseline = y(label.at[1]) + 0.35 * font;
        let fill = if label.warning { "#d0021b" } else { "black" };
        let _ = write!(s, r#"<text x="{x0:.2}" y="{baseline:.2}" fill="{fill}">"#);
        for r in &label.runs {
            let (size, dy) = match r.script {
                Script::Normal => (font, 0.0),
                Script::Sub => (font * SMALL, 0.25 * font),
                Script::Super => (font * SMALL, -0.4 * font),
            };
            let _ = write!(s, r#"<tspan font-size="{size:.1}" dy="{dy:.2}">{}</tspan>"#, esc(&r.text));
            // Return to the baseline for the next run.
            if dy != 0.0 {
                let _ = write!(s, r#"<tspan dy="{:.2}"></tspan>"#, -dy);
            }
        }
        s.push_str("</text>\n");
    }
    s.push_str("</g>\n</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::depict;
    use bench_chem::{Atom, BondOrder, Element, Molecule};

    #[test]
    fn writes_lines_and_labels() {
        let mut m = Molecule::new();
        let c = m.add_atom(Atom::new(Element::C, [0.0, 0.0])).unwrap();
        let o = m.add_atom(Atom::new(Element::O, [0.87, 0.5])).unwrap();
        m.add_bond(c, o, BondOrder::Double).unwrap();
        let svg = to_svg(&depict(&m, &Style::default()), &Style::default(), 30.0);
        assert!(svg.starts_with("<svg"));
        assert_eq!(svg.matches("<line").count(), 2);
        assert!(svg.contains(">O<"));
        assert!(svg.trim_end().ends_with("</svg>"));
    }

    #[test]
    fn empty_drawing_is_still_valid() {
        let svg = to_svg(&Drawing::default(), &Style::default(), f64::NAN);
        assert!(svg.contains("viewBox"));
    }
}
