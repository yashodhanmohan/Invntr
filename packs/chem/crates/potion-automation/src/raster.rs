//! PNG renders of the drawing for agents and the CLI: the same SVG the export writes, rasterised
//! with resvg on a white page.

use bench_potion_engine::Document;
use bench_potion_engine::file_cmds::svg_text;

use crate::budgets::{MAX_PNG_SIDE, check_png};
use crate::{AutomationError, Rendered, bad};

/// Smallest and largest bond length in pixels a render accepts.
const PX_PER_BOND: std::ops::RangeInclusive<f64> = 8.0..=120.0;

pub fn render_png(doc: &Document, px_per_bond: Option<f64>) -> Result<Rendered, AutomationError> {
    let m = &doc.molecule;
    if m.is_empty() && doc.scheme.is_empty() {
        return Err(bad("the drawing is empty: nothing to render"));
    }
    let mut px = px_per_bond.filter(|v| v.is_finite()).unwrap_or(40.0).clamp(*PX_PER_BOND.start(), *PX_PER_BOND.end());
    // Large drawings shrink to fit the PNG budget rather than failing.
    if let Some((lo, hi)) = m.bounds() {
        let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]) + 1.0;
        px = px.min(f64::from(MAX_PNG_SIDE) / extent).max(1.0);
    }
    let svg = svg_text(doc, px);
    let mut options = resvg::usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_str(&svg, &options).map_err(|e| AutomationError::Other(format!("cannot read the drawing's SVG: {e}")))?;
    let size = tree.size().to_int_size();
    let (w, h) = (size.width().clamp(1, MAX_PNG_SIDE), size.height().clamp(1, MAX_PNG_SIDE));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| bad("render size is out of range"))?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    let png = pixmap.encode_png().map_err(|e| AutomationError::Other(format!("PNG encoding failed: {e}")))?;
    check_png(png.len())?;
    Ok(Rendered { width: w, height: h, png })
}
