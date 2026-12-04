use super::{Bounds2, Builder, Color, Ctx, Drawing, Ink, Rgb, ink};

/// The text style of an entity (Standard defaults when missing).
pub(crate) fn text_style(d: &Drawing, name: &str) -> bench_draft_doc::TextStyle {
    d.text_style(name).cloned().unwrap_or_default()
}

/// The font a text style draws with: its font file (TrueType, or an SHX font found by name),
/// its big font and its vertical flag.
pub fn style_font(ts: &bench_draft_doc::TextStyle) -> bench_draft_fonts::TextFont {
    bench_draft_fonts::TextFont::resolve_style(&ts.font, &ts.big_font, ts.vertical)
}

/// Shape a TEXT / ATTRIB / ATTDEF with its style's font and generation flags.
pub fn place_text_entity(d: &Drawing, t: &bench_draft_doc::Text, value: &str) -> (bench_draft_fonts::Shaped, Bounds2) {
    let ts = text_style(d, &t.style);
    let font = style_font(&ts);
    let (h, v) = align(t.halign, t.valign);
    let p = bench_draft_fonts::TextParams {
        insert: t.insert.xy(),
        align_pt: t.align_pt.map(|p| p.xy()),
        height: t.height,
        rotation: t.rotation,
        width_factor: t.width_factor,
        oblique: t.oblique,
        h,
        v,
        backwards: ts.backwards,
        upside_down: ts.upside_down,
    };
    bench_draft_fonts::place(&font, value, &p)
}

/// Lay out an MTEXT with its style's font.
pub fn layout_mtext_entity(d: &Drawing, t: &bench_draft_doc::MText) -> bench_draft_fonts::MTextLayout {
    let ts = text_style(d, &t.style);
    let params = bench_draft_fonts::MTextParams {
        insert: t.insert.xy(),
        height: t.height,
        width: t.width,
        attach: t.attach,
        rotation: t.rotation,
        line_spacing: t.line_spacing,
        line_spacing_exact: t.line_spacing_exact,
        font: style_font(&ts),
        width_factor: ts.width_factor,
        oblique: ts.oblique,
        columns: t.columns.as_ref().map(|c| bench_draft_fonts::MTextColumnSpec {
            dynamic: c.kind == bench_draft_doc::MTextColumnType::Dynamic,
            count: usize::from(c.count.max(1)),
            gutter: c.gutter,
            height: c.height,
            heights: if c.kind == bench_draft_doc::MTextColumnType::Dynamic && !c.auto_height { c.heights.clone() } else { Vec::new() },
            reversed: c.flow_reversed,
        }),
    };
    bench_draft_fonts::layout_mtext_with(&t.contents, &params)
}

fn mtext_color(c: Option<bench_draft_fonts::MTextColor>, rgb: Ink) -> Ink {
    match c {
        Some(bench_draft_fonts::MTextColor::Aci(i)) => {
            u8::try_from(i).ok().filter(|i| *i > 0).map(|i| ink(Color::Index(i), Color::Index(7), Color::Index(7))).unwrap_or(rgb)
        }
        Some(bench_draft_fonts::MTextColor::Rgb(v)) => {
            Ink { rgb: Rgb(((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8), aci7: false, aci: 0 }
        }
        None => rgb,
    }
}

pub(crate) fn mtext(b: &mut Builder, ctx: &Ctx, t: &bench_draft_doc::MText, rgb: Ink, lw: f32) {
    let l = layout_mtext_entity(ctx.d, t);
    for p in &l.pieces {
        b.shaped(ctx, mtext_color(p.color, rgb), lw, &p.shaped);
    }
}

/// A TEXT's justification as the fonts' alignment (used where text is placed outside a build).
pub fn text_align(h: bench_draft_doc::HAlign, v: bench_draft_doc::VAlign) -> (bench_draft_fonts::Align, bench_draft_fonts::VAlign) {
    align(h, v)
}

fn align(h: bench_draft_doc::HAlign, v: bench_draft_doc::VAlign) -> (bench_draft_fonts::Align, bench_draft_fonts::VAlign) {
    use bench_draft_fonts::{Align as A, VAlign as V};
    let ha = match h {
        bench_draft_doc::HAlign::Left => A::Left,
        bench_draft_doc::HAlign::Center => A::Center,
        bench_draft_doc::HAlign::Right => A::Right,
        bench_draft_doc::HAlign::Aligned => A::Aligned,
        bench_draft_doc::HAlign::Middle => A::Middle,
        bench_draft_doc::HAlign::Fit => A::Fit,
    };
    let va = match v {
        bench_draft_doc::VAlign::Baseline => V::Baseline,
        bench_draft_doc::VAlign::Bottom => V::Bottom,
        bench_draft_doc::VAlign::Middle => V::Middle,
        bench_draft_doc::VAlign::Top => V::Top,
    };
    (ha, va)
}
