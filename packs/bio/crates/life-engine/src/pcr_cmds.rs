//! PCR (S2 spec §3.6): run a primer pair on the document and open the product as a new, unsaved,
//! linear document. The primers are feature numbers (1-based) or `{sequence, name}` oligos.

use bench_bio::{History, Product, Step, StepKind, find_bindings, fingerprint, pcr_products, pcr_record};
use bench_core::{Record, Strand, Topology};
use bench_formats::Format;
use serde_json::{Value as J, json};

use crate::args::{need_ordinal, ordinal, shown};
use crate::commands::{CommandSpec, always, bad};
use crate::feature_cmds::name_param;
use crate::history_cmds::short;
use crate::primer_cmds::{bio_err, oligo_param, primer_at};
use crate::session::warning_json;
use crate::{Result, Session, cmd};

/// A product longer than this gets a "long PCR" warning, bp
const LONG_PCR: usize = 50_000;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "pcr.products",
            "PCR products",
            [],
            None,
            "{doc?, forward, reverse} → {products: [{product, length, start, end}], reason?}: every product the pair gives, 1-based (product numbers for pcr.run's `product`; start/end on the template, start > end across the origin; length with tails). With none, `products` is empty and `reason` says why (pcr.run's refusal text)",
            always,
            products
        ),
        cmd!(
            "pcr.run",
            "PCR",
            [],
            None,
            "{doc?, forward, reverse, product?} → {doc, length, warnings}. forward/reverse: a primer's feature number, or {sequence, name?}. The product opens as a new linear document, unsaved, and becomes active. Several products and no `product` (1-based) is an error listing [{product, length, start, end}] (start/end on the template); warnings may include kind \"long_pcr\" (over 50 kb)",
            always,
            run
        ),
    ]
}

/// The product's construct history (S3 spec §3.6): the template's own steps, then the PCR.
///
/// A product is the first step of most clones, so the step is written here rather than left for
/// whatever cuts or joins the product later; without it, a construct made from a PCR product could
/// not say where those bases came from.
fn record_history(cmd: &str, template: &Record, product: &Product, forward: &str, reverse: &str, rec: &mut Record) -> Result<()> {
    let fp = fingerprint(&template.seq, template.topology);
    let mut history = History::default();
    let parent = History::of_record(template);
    let before = history.steps.len();
    history.adopt(&fp, &parent);
    let refs = history.steps.len().checked_sub(1).filter(|_| history.steps.len() > before);
    history.push(Step {
        kind: StepKind::Pcr,
        keys: vec![
            ("parent".to_string(), short(&template.name)),
            ("fp".to_string(), fp),
            ("region".to_string(), format!("{}..{}", product.template_start.saturating_add(1), product.template_end)),
            ("fwd".to_string(), short(forward)),
            ("rev".to_string(), short(reverse)),
        ],
        refs: refs.into_iter().collect(),
    });
    history.write_to(rec).map_err(|e| bad(cmd, e.to_string()))
}

/// A primer param: its oligo (tail + annealing bases) and name
fn primer_arg(cmd: &str, rec: &Record, p: &J, key: &str) -> Result<(Vec<u8>, String)> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Err(bad(cmd, format!("`{key}` (a primer's feature number, or {{sequence, name?}}) is required"))),
        Some(v) if v.is_object() => {
            let oligo = oligo_param(cmd, v, "sequence").map_err(|e| bad(cmd, format!("`{key}`: {}", strip(&e.to_string(), cmd))))?;
            let name = name_param(cmd, v)?.filter(|n| !n.is_empty()).unwrap_or_else(|| key.to_string());
            Ok((oligo, name))
        }
        Some(_) => {
            let i = need_ordinal(cmd, p, key)?;
            let (_, tail, anneal, name) = primer_at(cmd, rec, i)?;
            let mut oligo = tail;
            oligo.extend_from_slice(&anneal);
            Ok((oligo, name))
        }
    }
}

/// An error's text without its "`cmd`: " prefix
fn strip(e: &str, cmd: &str) -> String {
    e.strip_prefix(&format!("`{cmd}`: ")).unwrap_or(e).to_string()
}

/// Why `fwd` and `rev` give no product on `rec`
fn no_product(rec: &Record, fwd: &[u8], rev: &[u8], min3: usize) -> String {
    let strands = |o: &[u8]| find_bindings(o, &rec.seq, rec.topology, min3).map(|b| b.iter().map(|b| b.strand).collect::<Vec<_>>()).unwrap_or_default();
    let (f, r) = (strands(fwd), strands(rev));
    let k = |o: &[u8]| min3.min(o.len());
    if !f.contains(&Strand::Forward) {
        let more = if f.contains(&Strand::Reverse) { " (it binds the - strand: are forward and reverse swapped?)" } else { "" };
        return format!("no PCR product: the forward primer does not bind the + strand (exact 3' match of {} nt){more}", k(fwd));
    }
    if !r.contains(&Strand::Reverse) {
        let more = if r.contains(&Strand::Forward) { " (it binds the + strand: are forward and reverse swapped?)" } else { "" };
        return format!("no PCR product: the reverse primer does not bind the - strand (exact 3' match of {} nt){more}", k(rev));
    }
    if rec.topology == Topology::Linear {
        return "no PCR product: on this linear template the primers face apart (the reverse primer's site is not downstream of the forward one's)".into();
    }
    "no PCR product: the primer sites overlap too much to amplify anything between them".into()
}

/// The primers a PCR command names, and every product they give on the document (sorted as
/// [`pcr_products`] sorts them): (fwd oligo, fwd name, rev oligo, rev name, products)
type Prepared = (Vec<u8>, String, Vec<u8>, String, Vec<Product>);

fn prepare(cmd: &str, s: &Session, p: &J) -> Result<Prepared> {
    let min3 = s.primer_min3;
    let rec = &s.doc(p)?.record;
    let (fwd, fname) = primer_arg(cmd, rec, p, "forward")?;
    let (rev, rname) = primer_arg(cmd, rec, p, "reverse")?;
    // say which primer a letter or site-count problem is in before pairing them
    for (what, o) in [("the forward primer", &fwd), ("the reverse primer", &rev)] {
        find_bindings(o, &rec.seq, rec.topology, min3).map_err(|e| bad(cmd, format!("{what}: {}", strip(&bio_err(cmd, e, min3).to_string(), cmd))))?;
    }
    let products = pcr_products(&rec.seq, rec.topology, &fwd, &rev, min3).map_err(|e| bio_err(cmd, e, min3))?;
    Ok((fwd, fname, rev, rname, products))
}

/// The products as `[{product, length, start, end}]`: 1-based numbers, the length with tails,
/// start/end the amplified part on the template (start > end runs across the origin)
fn listing(products: &[Product]) -> J {
    J::Array(
        products
            .iter()
            .enumerate()
            .map(|(i, x)| json!({"product": shown(i), "length": x.seq.len(), "start": x.template_start.saturating_add(1), "end": x.template_end}))
            .collect(),
    )
}

fn products(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "pcr.products";
    s.doc_id(p)?;
    let (fwd, _, rev, _, products) = prepare(CMD, s, p)?;
    if products.is_empty() {
        let rec = &s.doc(p)?.record;
        return Ok(json!({"products": [], "reason": no_product(rec, &fwd, &rev, s.primer_min3)}));
    }
    Ok(json!({"products": listing(&products)}))
}

fn run(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "pcr.run";
    s.doc_id(p)?;
    let pick = ordinal(CMD, p, "product")?;
    let min3 = s.primer_min3;
    let (fwd, fname, rev, rname, products) = prepare(CMD, s, p)?;
    let rec = &s.doc(p)?.record;
    if products.is_empty() {
        return Err(bad(CMD, no_product(rec, &fwd, &rev, min3)));
    }
    let listing = || listing(&products).to_string();
    let product = match pick {
        None if products.len() == 1 => products.first(),
        None => {
            return Err(bad(CMD, format!("the primers give {} products; choose one with `product` (1-based): {}", products.len(), listing())));
        }
        Some(i) => products.get(i),
    };
    let Some(product) = product else {
        return Err(bad(
            CMD,
            format!(
                "there is no product {}: the primers give {} product{}: {}",
                pick.map_or(0, shown),
                products.len(),
                if products.len() == 1 { "" } else { "s" },
                listing()
            ),
        ));
    };
    let (mut record, warnings) = pcr_record(rec, product, &fname, &rname, &fwd, &rev).map_err(|e| bio_err(CMD, e, min3))?;
    record_history(CMD, rec, product, &fname, &rname, &mut record)?;
    let length = record.seq.len();
    let name = record.name.clone();
    let mut out: Vec<J> = warnings.iter().map(warning_json).collect();
    let long = (length > LONG_PCR).then(|| format!("long PCR: the product is {length} bp, over {} kb", LONG_PCR / 1000));
    if let Some(message) = &long {
        out.push(json!({"feature": J::Null, "kind": "long_pcr", "message": message}));
    }
    let id = s.add(record, Format::GenBank)?;
    if let Some(d) = s.get_mut(id) {
        d.dirty = true;
    }
    // logged only once the product is open
    s.log(format!("PCR product {name}: {length} bp, document {}", id.0));
    s.log_warnings(&name, &warnings);
    if let Some(message) = long {
        s.log(format!("{}{name}: {message}", crate::WARNING_PREFIX));
    }
    Ok(json!({"doc": id.0, "length": length, "warnings": out}))
}
