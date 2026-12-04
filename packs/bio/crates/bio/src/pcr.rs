//! PCR simulation (S2 spec §3.6): the products of a primer pair on a template, and a product as a
//! new linear document.
//!
//! **Pair rule.** The forward primer binds the `+` strand and the reverse primer the `−` strand
//! ([`find_bindings`]). Let `s` be the forward site's annealing start and `e` the reverse site's
//! annealing end, unwrapped. The amplified part of the template is `L` bases from `s`: `e − s` on a
//! linear template, `((e − s − 1) mod n) + 1` on a circle (going downstream, 1..=n). The pair gives
//! a product when `L` is at least both annealing lengths, so the amplified part holds both sites.
//! On a circle every `(+, −)` pair is downstream one way round, so primers that face apart amplify
//! the rest of the circle (inverse PCR); on a line they give nothing.
//!
//! **Product** = forward tail + template from `s` for `L` bases + reverse complement of the reverse
//! tail. Products are sorted by `(s, L)`.

use crate::iupac::revcomp;
use crate::orf::wrap_end;
use crate::{BioError, find_bindings};
use bench_core::edit::{self, EditWarning, Range, WarningKind};
use bench_core::{Feature, Header, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};

/// More products than this is an error ([`BioError::TooManyProducts`]): each one is a copy of up to
/// the whole template, and a choice among more is no real choice.
pub const MAX_PRODUCTS: usize = 20;

/// One PCR product. `template_start..template_end` is the amplified part of the template (0-based,
/// half-open, top strand, without the tails); `wraps` when it runs across the origin of a circle,
/// in which case `template_start >= template_end` (equal when the product is the whole circle).
/// `template_end` is the template length, not 0, when it ends on the last base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product {
    /// The product, 5′→3′ on the forward primer's strand, tails included; template case kept
    pub seq: Vec<u8>,
    pub template_start: usize,
    pub template_end: usize,
    pub wraps: bool,
    /// The forward primer's unmatched 5′ part at this site, 5′→3′ (empty for none)
    pub fwd_tail: Vec<u8>,
    /// The reverse primer's unmatched 5′ part at this site, 5′→3′ on the reverse primer (empty for none)
    pub rev_tail: Vec<u8>,
}

impl Product {
    /// Bases of the template in the product (without the tails)
    pub fn template_len(&self) -> usize {
        self.seq.len().saturating_sub(self.fwd_tail.len()).saturating_sub(self.rev_tail.len())
    }
}

/// Every product of `fwd` and `rev` (each 5′→3′, tail included) on `template`, sorted by
/// `template_start` then length. `min3` is as in [`find_bindings`]. No product is `Ok(vec![])`.
pub fn pcr_products(template: &[u8], topology: Topology, fwd: &[u8], rev: &[u8], min3: usize) -> Result<Vec<Product>, BioError> {
    let n = template.len();
    let circular = topology == Topology::Circular;
    let fwd_sites: Vec<_> = find_bindings(fwd, template, topology, min3)?.into_iter().filter(|b| b.strand == Strand::Forward).collect();
    let rev_sites: Vec<_> = find_bindings(rev, template, topology, min3)?.into_iter().filter(|b| b.strand == Strand::Reverse).collect();
    let mut pairs = Vec::new();
    for f in &fwd_sites {
        for r in &rev_sites {
            let s = f.anneal_start;
            let e = r.anneal_start.saturating_add(r.anneal_len);
            let len = if circular {
                // s < n, so n - 1 - s does not underflow
                e.saturating_add(n.saturating_sub(1).saturating_sub(s)).checked_rem(n).map_or(0, |x| x.saturating_add(1))
            } else {
                e.saturating_sub(s)
            };
            if len == 0 || len < f.anneal_len || len < r.anneal_len || len > n {
                continue;
            }
            pairs.push((s, len, f, r));
        }
    }
    if pairs.len() > MAX_PRODUCTS {
        return Err(BioError::TooManyProducts { max: MAX_PRODUCTS, found: pairs.len() });
    }
    pairs.sort_by_key(|&(s, len, _, _)| (s, len));
    let mut out = Vec::with_capacity(pairs.len());
    for (s, len, f, r) in pairs {
        let mut seq = Vec::with_capacity(f.tail.len().saturating_add(len).saturating_add(r.tail.len()));
        seq.extend_from_slice(&f.tail);
        let to = s.saturating_add(len);
        if to <= n {
            seq.extend_from_slice(template.get(s..to).unwrap_or_default());
        } else {
            seq.extend_from_slice(template.get(s..).unwrap_or_default());
            seq.extend_from_slice(template.get(..to - n).unwrap_or_default());
        }
        seq.extend(revcomp(&r.tail));
        out.push(Product { seq, template_start: s, template_end: wrap_end(n, s, len), wraps: to > n, fwd_tail: f.tail.clone(), rev_tail: r.tail.clone() });
    }
    Ok(out)
}

/// A key no file can hold (GenBank qualifier names are printable), used to follow each template
/// feature through the edits
const MARK: &str = "\u{0}pcr";

/// `product` (one of [`pcr_products`] on `template` with the oligos `fwd` and `rev`) as a new
/// linear record named `<template> PCR <fwd_name>-<rev_name>`.
///
/// It is built with S1's edits ([`bench_core::edit`]) on a copy of the template: on a circle
/// everything outside the product is deleted in one go, then the origin is moved to the product's
/// start; on a line the parts after and before it are deleted. The record is made linear and the tails are
/// inserted at its ends. So features wholly inside the product are carried over unchanged
/// (shifted), features crossing its ends are trimmed with one `Trimmed` warning each (naming the end, no
/// coordinates; none for `source`), and the
/// cut ends get the partial marks `<`/`>`. Features wholly outside are dropped silently; a
/// feature whose location is kept as text cannot be moved and is left out with a warning.
///
/// Then a `primer_bind` feature per primer, covering the whole oligo (tail included, since the
/// tail is now part of the sequence): `/label` = the name. A carried `primer_bind` with the same
/// label, on the same strand and inside the new feature (the template's own record of that
/// primer) is dropped; other primer features inside the product stay. The whole oligo anneals to the product,
/// so it has no `/bench_tail` (Ruling S2-R4); a tail it had on the template is kept as
/// `/note="5' tail: <bases>"`.
/// The header is new: just a COMMENT `PCR product of <template> with <fwd> and <rev>; LifeCraft`.
///
/// An error if the product does not come from this template and these oligos.
pub fn pcr_record(
    template: &Record,
    product: &Product,
    fwd_name: &str,
    rev_name: &str,
    fwd: &[u8],
    rev: &[u8],
) -> Result<(Record, Vec<EditWarning>), BioError> {
    let bad = |m: &str| BioError::BadProduct(m.to_string());
    let n = template.seq.len();
    let circular = template.topology == Topology::Circular;
    let s = product.template_start;
    let len = product.template_len();
    let (ft, rt) = (product.fwd_tail.len(), product.rev_tail.len());
    if len == 0 || s >= n || len > n || (!circular && s.saturating_add(len) > n) {
        return Err(bad("its place on the template is outside the template"));
    }
    if !eq_ci(product.seq.get(..fwd.len()), fwd) || !eq_ci(product.seq.get(product.seq.len().saturating_sub(rev.len())..), &revcomp(rev)) {
        return Err(bad("it does not start with the forward oligo and end with the reverse one"));
    }
    if fwd.len() < ft || rev.len() < rt {
        return Err(bad("a primer tail is longer than its oligo"));
    }
    let middle = product.seq.get(ft..ft.saturating_add(len));
    let to = s.saturating_add(len);
    let from_template: Vec<u8> = if to <= n {
        template.seq.get(s..to).unwrap_or_default().to_vec()
    } else {
        template.seq.get(s..).unwrap_or_default().iter().chain(template.seq.get(..to - n).unwrap_or_default()).copied().collect()
    };
    if !eq_ci(middle, &from_template) {
        return Err(bad("it does not come from this template"));
    }

    let mut rec = template.clone();
    let mut warnings = Vec::new();
    let core = |e: bench_core::CoreError| BioError::BadProduct(e.to_string());

    // features kept as text can't follow the edits
    rec.features.retain(|f| {
        if f.location.verbatim.is_none() {
            return true;
        }
        if f.kind != "source" {
            warnings.push(EditWarning {
                feature: f.label(),
                kind: WarningKind::LocationNotUpdated,
                message: "its location is kept as text and cannot be moved, so it was left out of the PCR product".into(),
            });
        }
        false
    });
    // each feature's length before the cut, to tell a feature that lost a part
    let lengths: Vec<usize> = rec.features.iter().map(|f| f.location.len()).collect();
    // which features run on past each end of the product, decided on the template
    let before = if circular || s > 0 { Some((s + n - 1) % n) } else { None };
    let after = if circular || to < n { Some(to % n) } else { None };
    let mut crosses = Vec::with_capacity(rec.features.len());
    for (i, f) in rec.features.iter_mut().enumerate() {
        let left = before.is_some_and(|p| holds(f, p) && holds(f, s));
        let right = after.is_some_and(|p| holds(f, p) && holds(f, (to + n - 1) % n));
        crosses.push((left, right));
        f.qualifiers.push(Qualifier { key: MARK.into(), value: Some(i.to_string()) });
    }

    // The edits' own warnings describe the steps (template coordinates, every feature outside
    // the product); the user-meaningful ones are made below, one per feature.
    let mut edits = Vec::new();
    if circular {
        // everything outside the product, in one deletion (across the origin when the product
        // doesn't cross it); what is left is the product, starting at `origin` on the circle
        edits.extend(edit::delete(&mut rec, Range { start: to % n, end: s }).map_err(core)?);
        let origin = to.saturating_sub(n);
        edits.extend(edit::set_origin(&mut rec, origin).map_err(core)?);
    } else {
        if to < n {
            edits.extend(edit::delete(&mut rec, Range { start: to, end: n }).map_err(core)?);
        }
        if s > 0 {
            edits.extend(edit::delete(&mut rec, Range { start: 0, end: s }).map_err(core)?);
        }
    }
    edits.extend(edit::set_topology(&mut rec, Topology::Linear));
    drop(edits);

    // the cut ends get < and >, before the tails go on (linear now, so they don't wrap)
    for f in &mut rec.features {
        let at = f.qualifiers.iter().position(|q| q.key == MARK);
        let idx = at.and_then(|k| f.qualifiers.get(k)).and_then(|q| q.value.as_deref()).and_then(|v| v.parse::<usize>().ok());
        if let Some(k) = at {
            f.qualifiers.remove(k);
        }
        let (left, right) = idx.and_then(|i| crosses.get(i).copied()).unwrap_or((false, false));
        let shorter = idx.and_then(|i| lengths.get(i)).is_some_and(|&was| f.location.len() < was);
        if f.kind != "source" && (left || right || shorter) {
            let (kind, message) = match (left, right) {
                (true, true) => (WarningKind::Trimmed, "trimmed at both ends of the PCR product"),
                (true, false) => (WarningKind::Trimmed, "trimmed at the start of the PCR product"),
                (false, true) => (WarningKind::Trimmed, "trimmed at the end of the PCR product"),
                (false, false) => (WarningKind::PartRemoved, "part of it lies outside the PCR product and was left out"),
            };
            warnings.push(EditWarning { feature: f.label(), kind, message: message.into() });
        }
        for sp in f.location.spans.iter_mut().filter(|sp| !sp.between) {
            if left && sp.start == 0 {
                sp.partial_start = true;
            }
            if right && sp.end == len {
                sp.partial_end = true;
            }
        }
    }
    edit::insert(&mut rec, 0, &product.fwd_tail).map_err(core)?;
    let end = rec.seq.len();
    edit::insert(&mut rec, end, &revcomp(&product.rev_tail)).map_err(core)?;
    let total = rec.seq.len();

    let fwd_feature = primer_feature(fwd_name, &product.fwd_tail, 0, fwd.len(), Strand::Forward);
    let rev_feature = primer_feature(rev_name, &product.rev_tail, total.saturating_sub(rev.len()), total, Strand::Reverse);
    // the template's own features for these primers came along with the copy; the new ones
    // replace them (an untailed one would be a duplicate, a tailed one a contradiction)
    let seq = std::mem::take(&mut rec.seq);
    rec.features.retain(|f| !superseded(f, &fwd_feature, &seq, fwd) && !superseded(f, &rev_feature, &seq, rev));
    rec.seq = seq;
    rec.features.push(fwd_feature);
    rec.features.push(rev_feature);
    let name = format!("{} PCR {fwd_name}-{rev_name}", template.name);
    let comment = format!("PCR product of {} with {fwd_name} and {rev_name}; LifeCraft", template.name);
    rec.header =
        Header { locus_name: name.split_whitespace().collect::<Vec<_>>().join("_"), locus_rest: "DNA".into(), blocks: vec![("COMMENT".into(), comment)] };
    rec.name = name;
    rec.topology = Topology::Linear;
    Ok((rec, warnings))
}

fn eq_ci(a: Option<&[u8]>, b: &[u8]) -> bool {
    a.is_some_and(|a| a.eq_ignore_ascii_case(b))
}

/// Does one of the feature's pieces hold base `p`?
fn holds(f: &Feature, p: usize) -> bool {
    f.location.spans.iter().any(|sp| !sp.between && sp.start <= p && p < sp.end)
}

/// A carried `primer_bind` that is the new primer feature's own primer: on its strand, lying
/// inside it, and the same oligo (its `/bench_tail` + the product's bases under it, read on its
/// strand, equal `oligo`, case ignored). Labels don't matter: a PCR by sequence names its primers
/// "forward" and "reverse" whatever the template called them.
fn superseded(f: &Feature, new: &Feature, seq: &[u8], oligo: &[u8]) -> bool {
    let Some(n) = new.location.spans.first() else { return false };
    if f.kind != "primer_bind"
        || f.location.spans.is_empty()
        || !f.location.spans.iter().all(|sp| sp.strand == n.strand && n.start <= sp.start && sp.end <= n.end)
    {
        return false;
    }
    let mut carried: Vec<u8> = f.qualifier("bench_tail").unwrap_or_default().bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    for sp in f.location.spans.iter().filter(|sp| !sp.between) {
        let Some(part) = seq.get(sp.start..sp.end) else { return false };
        match sp.strand {
            Strand::Forward => carried.extend_from_slice(part),
            Strand::Reverse => carried.extend(revcomp(part)),
        }
    }
    carried.eq_ignore_ascii_case(oligo)
}

fn primer_feature(name: &str, tail: &[u8], start: usize, end: usize, strand: Strand) -> Feature {
    let mut qualifiers = vec![Qualifier { key: "label".into(), value: Some(name.to_string()) }];
    if !tail.is_empty() {
        // the whole oligo anneals to the product, so no /bench_tail (§3.1 would count it
        // twice); the tail it had on the template is kept for provenance
        qualifiers.push(Qualifier { key: "note".into(), value: Some(format!("5' tail: {}", String::from_utf8_lossy(tail))) });
    }
    let span = Span { start, end, strand, partial_start: false, partial_end: false, between: false };
    Feature { kind: "primer_bind".into(), location: Location { spans: vec![span], op: LocationOp::Single, verbatim: None }, qualifiers }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(kind: &str, spans: &[(usize, usize, Strand)], op: LocationOp) -> Feature {
        Feature {
            kind: kind.into(),
            location: Location {
                spans: spans
                    .iter()
                    .map(|&(start, end, strand)| Span { start, end, strand, partial_start: false, partial_end: false, between: false })
                    .collect(),
                op,
                verbatim: None,
            },
            qualifiers: vec![Qualifier { key: "label".into(), value: Some(kind.into()) }],
        }
    }

    /// 60 bp with no repeat of 10 or more
    const T: &[u8] = b"ACGTTGCAAGCTAGCTTACGGATCCAGTCAAGGCTTCGAACTGATCGTACCGGTAGCAAT";

    fn tpl(topology: Topology, features: Vec<Feature>) -> Record {
        Record { name: "t".into(), topology, seq: T.to_vec(), features, header: Header::default() }
    }

    /// A pair amplifying `a..a+len` (mod 60) with 10-nt primers and the given tails
    fn primers(a: usize, len: usize, ftail: &[u8], rtail: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let two: Vec<u8> = T.iter().chain(T).copied().collect();
        let mut f = ftail.to_vec();
        f.extend_from_slice(&two[a..a + 10]);
        let mut r = rtail.to_vec();
        r.extend(revcomp(&two[a + len - 10..a + len]));
        (f, r)
    }

    #[test]
    fn facing_apart_on_a_circle_is_inverse_pcr() {
        // forward at 40..50, reverse ending at 20: on a circle that is 40 bases round the origin
        let (f, r) = primers(40, 40, b"", b"");
        let lin = pcr_products(T, Topology::Linear, &f, &r, 10).unwrap();
        assert!(lin.is_empty());
        let circ = pcr_products(T, Topology::Circular, &f, &r, 10).unwrap();
        assert_eq!(circ.len(), 1);
        assert_eq!((circ[0].template_start, circ[0].template_end, circ[0].wraps), (40, 20, true));
        assert_eq!(circ[0].seq, [&T[40..], &T[..20]].concat());
    }

    #[test]
    fn primers_overlapping_on_the_template_still_amplify_when_the_part_holds_both() {
        // 12 bases amplified with two 10-nt primers that overlap by 8
        let (f, r) = primers(5, 12, b"", b"");
        let p = pcr_products(T, Topology::Linear, &f, &r, 10).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].seq, &T[5..17]);
        // reverse ending before the forward's annealing end: nothing
        let (f2, _) = primers(5, 12, b"", b"");
        let (_, r2) = primers(0, 12, b"", b"");
        assert!(pcr_products(T, Topology::Linear, &f2, &r2, 10).unwrap().is_empty());
    }

    #[test]
    fn a_feature_across_the_origin_inside_a_wrapping_product_comes_out_whole() {
        let across = feature("across", &[(55, 60, Strand::Forward), (0, 5, Strand::Forward)], LocationOp::Join);
        let left = feature("left", &[(30, 45, Strand::Reverse)], LocationOp::Single);
        let right = feature("right", &[(15, 25, Strand::Forward)], LocationOp::Single);
        let outside = feature("outside", &[(25, 30, Strand::Forward)], LocationOp::Single);
        let rec = tpl(Topology::Circular, vec![across, left, right, outside]);
        let (f, r) = primers(40, 40, b"GG", b"TT");
        let p = pcr_products(&rec.seq, rec.topology, &f, &r, 10).unwrap().remove(0);
        let (out, warnings) = pcr_record(&rec, &p, "F", "R", &f, &r).unwrap();
        assert_eq!(out.seq, p.seq);
        assert_eq!(out.seq.len(), 2 + 40 + 2);
        let get = |l: &str| out.features.iter().find(|f| f.label() == l).map(|f| f.location.clone());
        // 55..60 + 0..5 is 15..25 of the product, +2 for the tail, one piece now
        let a = get("across").unwrap();
        assert_eq!(a.op, LocationOp::Single);
        assert_eq!((a.spans[0].start, a.spans[0].end), (17, 27));
        // 30..45 crosses the start (40): 40..45 kept, < on its low end (the product's start)
        let l = get("left").unwrap();
        assert_eq!((l.spans[0].start, l.spans[0].end, l.spans[0].partial_start, l.spans[0].partial_end), (2, 7, true, false));
        // 15..25 crosses the end (20): 15..20 kept, > on its high end
        let rt = get("right").unwrap();
        assert_eq!((rt.spans[0].start, rt.spans[0].end, rt.spans[0].partial_start, rt.spans[0].partial_end), (37, 42, false, true));
        assert!(get("outside").is_none());
        let kinds: Vec<(&str, WarningKind)> = warnings.iter().map(|w| (w.feature.as_str(), w.kind)).collect();
        assert!(kinds.contains(&("left", WarningKind::Trimmed)), "{warnings:#?}");
        assert!(kinds.contains(&("right", WarningKind::Trimmed)), "{warnings:#?}");
        // one warning per trimmed feature, naming the end, with no coordinates
        assert_eq!(kinds.len(), 2, "{warnings:#?}");
        assert!(warnings.iter().all(|w| !w.message.bytes().any(|b| b.is_ascii_digit())), "{warnings:#?}");
        assert!(warnings.iter().any(|w| w.feature == "left" && w.message.contains("start")), "{warnings:#?}");
        assert!(!kinds.iter().any(|(_, k)| *k == WarningKind::Removed), "{warnings:#?}");
        assert!(out.features.iter().all(|f| f.qualifier(MARK).is_none()));
        // primers cover the whole oligo
        let pf = get("F").unwrap();
        assert_eq!((pf.spans[0].start, pf.spans[0].end, pf.spans[0].strand), (0, 12, Strand::Forward));
        let pr = get("R").unwrap();
        assert_eq!((pr.spans[0].start, pr.spans[0].end, pr.spans[0].strand), (32, 44, Strand::Reverse));
    }

    #[test]
    fn a_feature_ending_exactly_at_the_product_end_is_not_partial() {
        let exact = feature("exact", &[(10, 30, Strand::Forward)], LocationOp::Single);
        let rec = tpl(Topology::Linear, vec![exact]);
        let (f, r) = primers(10, 20, b"", b"");
        let p = pcr_products(&rec.seq, rec.topology, &f, &r, 10).unwrap().remove(0);
        let (out, warnings) = pcr_record(&rec, &p, "F", "R", &f, &r).unwrap();
        let sp = out.features[0].location.spans[0];
        assert_eq!((sp.start, sp.end, sp.partial_start, sp.partial_end), (0, 20, false, false));
        assert!(warnings.is_empty(), "{warnings:#?}");
    }

    #[test]
    fn the_templates_own_primer_features_are_replaced_and_others_stay() {
        let label = |f: Feature, l: &str| Feature { qualifiers: vec![Qualifier { key: "label".into(), value: Some(l.into()) }], ..f };
        let own_f = label(feature("primer_bind", &[(10, 20, Strand::Forward)], LocationOp::Single), "F");
        let own_r = label(feature("primer_bind", &[(20, 30, Strand::Reverse)], LocationOp::Single), "R");
        let other = label(feature("primer_bind", &[(14, 24, Strand::Forward)], LocationOp::Single), "other");
        // same label, other strand: not the primer used
        let flipped = label(feature("primer_bind", &[(10, 20, Strand::Reverse)], LocationOp::Single), "F");
        let rec = tpl(Topology::Linear, vec![own_f, own_r, other, flipped]);
        let (f, r) = primers(10, 20, b"", b"");
        let p = pcr_products(&rec.seq, rec.topology, &f, &r, 10).unwrap().remove(0);
        let (out, _) = pcr_record(&rec, &p, "F", "R", &f, &r).unwrap();
        let got: Vec<(String, usize, usize, Strand)> =
            out.features.iter().map(|f| (f.label(), f.location.spans[0].start, f.location.spans[0].end, f.location.spans[0].strand)).collect();
        assert_eq!(
            got,
            [
                ("other".into(), 4, 14, Strand::Forward),
                ("F".into(), 0, 10, Strand::Reverse),
                ("F".into(), 0, 10, Strand::Forward),
                ("R".into(), 10, 20, Strand::Reverse)
            ]
        );
    }

    /// M3: PCR by sequence under other names still replaces the template's own primer features,
    /// tailed or not: they are matched by strand, place and oligo, not by label
    #[test]
    fn the_templates_primers_are_replaced_whatever_the_names() {
        let with = |f: Feature, label: &str, tail: Option<&str>| {
            let mut q = vec![Qualifier { key: "label".into(), value: Some(label.into()) }];
            if let Some(t) = tail {
                q.push(Qualifier { key: "bench_tail".into(), value: Some(t.into()) });
            }
            Feature { qualifiers: q, ..f }
        };
        // tailed oligos; the template's features cover only the annealing parts, tail as qualifier
        let (f, r) = primers(10, 20, b"CCATGG", b"AAGCTA");
        let tet_f = with(feature("primer_bind", &[(10, 20, Strand::Forward)], LocationOp::Single), "tetF", Some("CCATGG"));
        let tet_r = with(feature("primer_bind", &[(20, 30, Strand::Reverse)], LocationOp::Single), "tetR", Some("AAGCTA"));
        // same place and strand, another oligo (no tail): not the primer used, so it stays
        let other = with(feature("primer_bind", &[(10, 20, Strand::Forward)], LocationOp::Single), "untailed", None);
        let rec = tpl(Topology::Linear, vec![tet_f, tet_r, other]);
        let p = pcr_products(&rec.seq, rec.topology, &f, &r, 10).unwrap().remove(0);
        let (out, _) = pcr_record(&rec, &p, "forward", "reverse", &f, &r).unwrap();
        let mut names: Vec<String> = out.features.iter().filter(|f| f.kind == "primer_bind").map(Feature::label).collect();
        names.sort();
        assert_eq!(names, ["forward", "reverse", "untailed"], "{:#?}", out.features);
    }

    #[test]
    fn a_text_location_is_left_out_with_a_warning() {
        let mut odd = feature("odd", &[], LocationOp::Single);
        odd.location.verbatim = Some("J00194.1:100..202".into());
        let rec = tpl(Topology::Linear, vec![odd]);
        let (f, r) = primers(10, 20, b"", b"");
        let p = pcr_products(&rec.seq, rec.topology, &f, &r, 10).unwrap().remove(0);
        let (out, warnings) = pcr_record(&rec, &p, "F", "R", &f, &r).unwrap();
        assert_eq!(out.features.len(), 2);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::LocationNotUpdated);
    }

    #[test]
    fn too_many_products_is_an_error() {
        // a 10-nt repeat 25 times on each side
        let unit = b"ACGGATCCAT";
        let mut t = Vec::new();
        for _ in 0..25 {
            t.extend_from_slice(unit);
            t.extend_from_slice(b"TTTTT");
        }
        let r = revcomp(unit);
        let got = pcr_products(&t, Topology::Linear, unit, &r, 10);
        assert!(matches!(got, Err(BioError::TooManyProducts { .. })), "{got:?}");
    }

    #[test]
    fn the_whole_circle_can_be_a_product() {
        // reverse ends right where the forward starts: the product is all 60 bases
        let (f, r) = primers(30, 60, b"", b"");
        let p = pcr_products(T, Topology::Circular, &f, &r, 10).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].template_start, p[0].template_end, p[0].wraps, p[0].seq.len()), (30, 30, true, 60));
        let rec = tpl(Topology::Circular, vec![feature("all", &[(0, 60, Strand::Forward)], LocationOp::Single)]);
        let (out, _) = pcr_record(&rec, &p[0], "F", "R", &f, &r).unwrap();
        assert_eq!(out.seq, [&T[30..], &T[..30]].concat());
    }
}
