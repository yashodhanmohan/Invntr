//! The virtual gel (S3 spec §3.7, §3.8): `gel.lanes` turns lists of fragment lengths into lanes of
//! bands. It reads no document, so a digest, a PCR product or chosen documents can all be drawn;
//! the caller brings the lengths (`digest.fragments` gives them as `length`).

use bench_bio::{Ladder, Sample, gel, gel_size_warnings};
use serde_json::{Value as J, json};

use crate::args::text;
use crate::commands::{CommandSpec, always, bad};
use crate::digest_cmds::bio_err;
use crate::{Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "gel.lanes",
        "Simulate a gel",
        [],
        None,
        "{samples: [{name?, lengths: [bp]}], percent?, ladder?} \u{2192} {lanes: [{name, bands: [{length, y, mass, clipped}]}]}. A drawing of approximate migration, not a measurement. `percent` is the agarose percentage: 0.5, 0.8, 1.0 (default), 1.5 or 2.0. `ladder` is \"1kb\" (default), \"100bp\" or \"none\"; a ladder is the first lane, named Ladder. Lengths are double-stranded bp (the `length` of digest.fragments); a length twice is two copies. `y` is 0 at the well and 1 at the bottom; `mass` is 0 to 1, the brightest band of its lane being 1; `clipped` means the gel cannot resolve that length and the band sits at the top or bottom. Bands run longest first. `warnings` names a sample whose sizes are all under 10 bp (most often kb typed as bp) and any size over 1,000,000 bp; the bands are still drawn",
        always,
        lanes
    )]
}

fn ladder(p: &J) -> Result<Ladder> {
    match text("gel.lanes", p, "ladder")? {
        None | Some("1kb") => Ok(Ladder::OneKb),
        Some("100bp") => Ok(Ladder::HundredBp),
        Some("none") => Ok(Ladder::None),
        Some(other) => Err(bad("gel.lanes", format!("`ladder` is \"1kb\", \"100bp\" or \"none\", not {other:?}"))),
    }
}

fn percent(p: &J) -> Result<f64> {
    match p.get("percent").filter(|v| !v.is_null()) {
        None => Ok(1.0),
        Some(v) => v.as_f64().ok_or_else(|| bad("gel.lanes", format!("`percent` must be a number, not {v}"))),
    }
}

fn samples(p: &J) -> Result<Vec<Sample>> {
    const CMD: &str = "gel.lanes";
    let list = p.get("samples").and_then(J::as_array).ok_or_else(|| bad(CMD, "`samples` (a list of {name?, lengths: [bp]}) is required"))?;
    let mut out = Vec::with_capacity(list.len().min(bench_bio::MAX_GEL_LANES));
    for (i, s) in list.iter().enumerate() {
        let number = i.saturating_add(1);
        let name = match s.get("name") {
            None | Some(J::Null) => format!("Sample {number}"),
            Some(J::String(n)) => n.clone(),
            Some(v) => return Err(bad(CMD, format!("sample {number}: `name` must be a string, not {v}"))),
        };
        let lengths = s
            .get("lengths")
            .and_then(J::as_array)
            .ok_or_else(|| bad(CMD, format!("sample {number}: `lengths` must be a list of whole numbers of bp")))?
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| bad(CMD, format!("sample {number}: a length must be a whole number of bp, not {v}")))
            })
            .collect::<Result<Vec<usize>>>()?;
        out.push(Sample { name, lengths });
    }
    Ok(out)
}

fn lanes(s: &mut Session, p: &J) -> Result<J> {
    let samples = samples(p)?;
    let lanes = gel(&samples, percent(p)?, ladder(p)?).map_err(|e| bio_err("gel.lanes", e))?;
    // a sample all under 10 bp, or a size over 1 Mb, is kept and drawn, and said: most often kb typed as bp
    let warnings = gel_size_warnings(&samples);
    for w in &warnings {
        s.log(format!("{}gel: {w}", crate::WARNING_PREFIX));
    }
    let rows: Vec<J> = lanes
        .iter()
        .map(|l| {
            let bands: Vec<J> = l.bands.iter().map(|b| json!({"length": b.length, "y": b.y, "mass": b.mass, "clipped": b.clipped})).collect();
            json!({"name": l.name, "bands": bands})
        })
        .collect();
    Ok(json!({"lanes": rows, "warnings": warnings}))
}
