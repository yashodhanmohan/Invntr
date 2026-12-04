//! SnapGene `.dna` files, read only.
//!
//! The layout below is what the public descriptions say, checked against real files (hexdump and
//! Biopython as an oracle). A file is a series of packets: a 1-byte type, a 4-byte big-endian
//! length and that many bytes of payload.
//!
//! | type   | payload                                                                 | used |
//! |--------|-------------------------------------------------------------------------|------|
//! | `0x09` | cookie: `SnapGene`, then 3 big-endian u16 (file type, two versions)      | checked |
//! | `0x00` | one flag byte (bit 0 = circular), then the bases                        | yes |
//! | `0x0A` | XML `<Features>`                                                         | yes |
//! | `0x05` | XML `<Primers>`                                                          | yes |
//! | others | notes, history, enzyme sets, display settings, ...                      | skipped, noted |
//!
//! Coordinates: a feature `<Segment range="a-b">` is 1-based and inclusive, so it is the
//! half-open `[a-1, b)`; a primer `<BindingSite location="a-b">` is 0-based and inclusive, so it
//! is `[a, b+1)`. If `a > b` on a circular record the range runs over the origin.
//!
//! A primer is a `primer_bind` feature where it anneals. When its `sequence` (the oligo 5′→3′) is
//! longer than the site, the extra 5′ letters are its tail, kept as written in
//! `/bench_tail` (S2 spec §3.1).
//!
//! Every packet length is checked against the bytes that remain before the payload is looked at;
//! nothing is allocated from a length field.

use std::collections::{BTreeSet, HashSet};

use bench_core::{Feature, Header, Location, LocationOp, Qualifier, Record, Span, Strand, Topology};

use crate::xml::{self, Element};
use crate::{FormatError, Result};

const COOKIE: u8 = 0x09;
const DNA: u8 = 0x00;
const FEATURES: u8 = 0x0A;
const PRIMERS: u8 = 0x05;
const MAGIC: &[u8] = b"SnapGene";
/// Per kind of problem, how many individual notices are written before the rest are counted
const MAX_DETAIL_NOTICES: usize = 5;
/// Most notices one file can produce
const MAX_NOTICES: usize = 100;
/// Most XML packets of one kind that are read; the rest are counted
const MAX_XML_PACKETS: usize = 1000;
/// Most attribute and element names listed in one notice
const MAX_NAMES: usize = 30;
const PRIMER_NOTE: &str = "primer from SnapGene file";

fn binary(offset: usize, msg: impl Into<String>) -> FormatError {
    FormatError::Binary { offset, msg: msg.into() }
}

struct Packet<'a> {
    kind: u8,
    offset: usize,
    payload: &'a [u8],
}

pub(crate) fn read(bytes: &[u8], name_hint: &str, notices: &mut Vec<String>) -> Result<Vec<Record>> {
    let first_notice = notices.len();
    let mut report = Report::default();
    let mut seq: Option<(Vec<u8>, bool)> = None;
    let mut features: Vec<Packet> = Vec::new();
    let mut primers: Vec<Packet> = Vec::new();
    let mut skipped: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let mut first = true;
    while pos < bytes.len() {
        let rest = bytes.get(pos..).unwrap_or_default();
        let packet = match next_packet(rest, pos) {
            Ok(p) => p,
            Err(msg) => {
                // Damage after the sequence costs only what follows; damage before it costs the file.
                if seq.is_none() {
                    return Err(binary(pos, msg));
                }
                notices.push(format!("byte {pos}: the file is cut off ({msg}); everything after it was ignored"));
                break;
            }
        };
        pos = pos.saturating_add(5).saturating_add(packet.payload.len());
        if first {
            first = false;
            if packet.kind != COOKIE || !packet.payload.starts_with(MAGIC) {
                return Err(binary(0, "not a SnapGene file: it does not start with the SnapGene header packet"));
            }
            check_cookie(&packet)?;
            continue;
        }
        match packet.kind {
            COOKIE => notes_once(&mut skipped, packet.kind),
            DNA => {
                if seq.is_some() {
                    return Err(binary(packet.offset, "more than one sequence packet"));
                }
                seq = Some(read_sequence(&packet)?);
            }
            FEATURES if features.len() < MAX_XML_PACKETS => features.push(packet),
            PRIMERS if primers.len() < MAX_XML_PACKETS => primers.push(packet),
            FEATURES => report.add("feature packet", "feature packets", "beyond the first 1000 not read", None),
            PRIMERS => report.add("primer packet", "primer packets", "beyond the first 1000 not read", None),
            other => notes_once(&mut skipped, other),
        }
    }
    let (seq, circular) = seq.ok_or_else(|| binary(bytes.len(), "no sequence packet (0x00); compressed and protein files are not supported"))?;
    for kind in skipped {
        let message = skipped_message(kind);
        if !notices.contains(&message) {
            notices.push(message);
        }
    }
    let topology = if circular { Topology::Circular } else { Topology::Linear };
    let mut out = Vec::new();
    for p in &features {
        read_features(p, seq.len(), circular, &mut out, &mut report);
    }
    for p in &primers {
        read_primers(p, &seq, circular, &mut out, &mut report);
    }
    report.flush(notices);
    if notices.len() - first_notice > MAX_NOTICES {
        let extra = notices.len() - first_notice - (MAX_NOTICES - 1);
        notices.truncate(first_notice + MAX_NOTICES - 1);
        notices.push(format!("{extra} more notices are not shown"));
    }
    let name = record_name(name_hint);
    Ok(vec![Record { name: name.clone(), topology, seq, features: out, header: Header { locus_name: name, locus_rest: "DNA".into(), blocks: Vec::new() } }])
}

fn next_packet(rest: &[u8], offset: usize) -> std::result::Result<Packet<'_>, String> {
    let Some((&kind, after)) = rest.split_first() else { return Err("no packet".into()) };
    let Some(len_bytes) = after.get(..4).and_then(|s| <[u8; 4]>::try_from(s).ok()) else {
        return Err(format!("{} stray bytes at the end, too few for a packet header", rest.len()));
    };
    let declared = u32::from_be_bytes(len_bytes);
    let body = after.get(4..).unwrap_or_default();
    // The declared length is only ever compared with what is left; nothing is sized by it.
    let len = usize::try_from(declared).unwrap_or(usize::MAX);
    match body.get(..len) {
        Some(payload) => Ok(Packet { kind, offset, payload }),
        None => Err(format!("packet 0x{kind:02x} says it has {declared} bytes but only {} remain", body.len())),
    }
}

fn check_cookie(p: &Packet) -> Result<()> {
    let at = |i: usize| p.payload.get(i..i.saturating_add(2)).and_then(|s| <[u8; 2]>::try_from(s).ok()).map(u16::from_be_bytes);
    match at(MAGIC.len()) {
        Some(1) => Ok(()),
        Some(other) => Err(binary(p.offset, format!("this SnapGene file has type {other}, not a DNA sequence; LifeCraft opens DNA files only"))),
        None => Err(binary(p.offset, "the SnapGene header packet is too short")),
    }
}

fn read_sequence(p: &Packet) -> Result<(Vec<u8>, bool)> {
    let Some((&flags, bases)) = p.payload.split_first() else { return Err(binary(p.offset, "the sequence packet is empty")) };
    if bases.is_empty() {
        return Err(binary(p.offset, "the sequence is empty"));
    }
    if let Some(bad) = bases.iter().position(|b| !b.is_ascii_alphabetic()) {
        let at = p.offset.saturating_add(6).saturating_add(bad);
        return Err(binary(at, format!("unexpected byte 0x{:02x} in the sequence", bases.get(bad).copied().unwrap_or(0))));
    }
    Ok((bases.to_vec(), flags & 1 == 1))
}

fn notes_once(seen: &mut Vec<u8>, kind: u8) {
    if !seen.contains(&kind) {
        seen.push(kind);
    }
}

/// What the user is told about a packet type that is not imported. Only types seen in real
/// files are named; the rest are reported by number.
fn skipped_message(kind: u8) -> String {
    match kind {
        0x06 => "Notes are not imported".into(),
        0x07 | 0x0B => "History is not imported".into(),
        0x08 => "End properties (sticky ends, phosphorylation) are not imported".into(),
        0x03 | 0x0D | 0x0E | 0x11 | 0x1C => "Enzyme sets, display and alignment settings are not imported".into(),
        COOKIE => "A second SnapGene header packet was ignored".into(),
        other => format!("Packet type 0x{other:02x} is not imported"),
    }
}

/// The file name without its folders and last extension, as one word
fn record_name(hint: &str) -> String {
    let file = hint.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = match file.rsplit_once('.') {
        Some((stem, _)) => stem,
        None => file,
    };
    let name: String = stem.chars().map(|c| if c.is_whitespace() || c.is_control() { '_' } else { c }).collect();
    if name.is_empty() { "untitled".to_string() } else { name }
}

/// One kind of thing that was left out, counted
struct Tally {
    one: &'static str,
    many: &'static str,
    what: &'static str,
    count: usize,
    /// the first example, shortened
    detail: Option<String>,
}

/// Everything that was left out, counted by kind, so a hostile file cannot make thousands of notices
#[derive(Default)]
struct Report {
    features: Vec<String>,
    features_total: usize,
    tallies: Vec<Tally>,
    feature_attrs: BTreeSet<String>,
    primer_attrs: BTreeSet<String>,
    /// primers whose oligo differs from their site (the first few named)
    mismatches: Vec<String>,
    mismatches_total: usize,
}

/// At most 60 characters of `s`, for a notice
fn short(s: &str) -> String {
    let mut out: String = s.chars().take(60).collect();
    if out.len() < s.len() {
        out.push_str("...");
    }
    out
}

impl Report {
    /// A feature that was not imported at all (the first few are listed by name)
    fn feature(&mut self, msg: String) {
        self.features_total = self.features_total.saturating_add(1);
        if self.features.len() < MAX_DETAIL_NOTICES {
            self.features.push(msg);
        }
    }

    /// A primer whose oligo differs from the template at its site (the first few are named)
    fn mismatch(&mut self, msg: String) {
        self.mismatches_total = self.mismatches_total.saturating_add(1);
        if self.mismatches.len() < MAX_DETAIL_NOTICES {
            self.mismatches.push(msg);
        }
    }

    /// Count one more thing of kind `(one, what)`; the notice reads "<count> <one or many>: <what>"
    fn add(&mut self, one: &'static str, many: &'static str, what: &'static str, detail: Option<String>) {
        match self.tallies.iter_mut().find(|t| t.one == one && t.what == what) {
            Some(t) => t.count = t.count.saturating_add(1),
            None => self.tallies.push(Tally { one, many, what, count: 1, detail: detail.map(|d| short(&d)) }),
        }
    }

    /// Attributes of `el` that are not in `known` are listed in a notice
    fn ignore_attrs(&mut self, primer: bool, el: &Element, known: &[&str]) {
        let set = if primer { &mut self.primer_attrs } else { &mut self.feature_attrs };
        for (k, _) in el.attrs.iter().filter(|(k, _)| !known.contains(&k.as_str())) {
            if set.len() < MAX_NAMES {
                set.insert(short(k));
            }
        }
        for c in el.children.iter().filter(|c| !known.contains(&c.name.as_str())) {
            if set.len() < MAX_NAMES {
                set.insert(format!("<{}>", short(&c.name)));
            }
        }
    }

    fn flush(self, notices: &mut Vec<String>) {
        let shown = self.features.len();
        notices.extend(self.features);
        if self.features_total > shown {
            notices.push(format!("{} features were not imported in all ({} not listed above)", self.features_total, self.features_total.saturating_sub(shown)));
        }
        let shown = self.mismatches.len();
        notices.extend(self.mismatches);
        if self.mismatches_total > shown {
            notices.push(format!(
                "{} primers differ from their binding sites in all ({} not listed above); LifeCraft shows the template's bases there",
                self.mismatches_total,
                self.mismatches_total.saturating_sub(shown)
            ));
        }
        for t in self.tallies {
            let noun = if t.count == 1 { t.one } else { t.many };
            let example = t.detail.map(|d| format!(" (first: {d})")).unwrap_or_default();
            notices.push(format!("{} {noun}: {}{example}", t.count, t.what));
        }
        for (what, set) in [("Feature and segment", self.feature_attrs), ("Primer", self.primer_attrs)] {
            if !set.is_empty() {
                notices.push(format!("{what} details not imported: {}", set.into_iter().collect::<Vec<_>>().join(", ")));
            }
        }
    }
}

/// The packet's XML root, or a count saying why there is none
fn xml_root(p: &Packet, one: &'static str, many: &'static str, report: &mut Report) -> Option<Element> {
    let text = String::from_utf8_lossy(p.payload);
    if matches!(text, std::borrow::Cow::Owned(_)) {
        report.add(one, many, "not valid UTF-8; unreadable bytes were replaced", None);
    }
    match xml::parse(&text) {
        Ok(root) => Some(root),
        Err(e) => {
            report.add(one, many, "could not be read as XML and was not imported", Some(e));
            None
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Features
// ---------------------------------------------------------------------------------------------

fn read_features(p: &Packet, n: usize, circular: bool, out: &mut Vec<Feature>, report: &mut Report) {
    let Some(root) = xml_root(p, "feature packet", "feature packets", report) else { return };
    if root.name != "Features" {
        report.add("feature packet", "feature packets", "does not start with <Features>; read anyway", Some(root.name.clone()));
    }
    report.ignore_attrs(false, &root, &["nextValidID", "recycledIDs", "Feature"]);
    for el in root.children_named("Feature") {
        let name = el.attr("name").unwrap_or_default();
        match feature(el, n, circular, report) {
            Ok(f) => out.push(f),
            Err(why) => report.feature(format!("feature {:?} is not imported: {why}", short(name))),
        }
    }
}

fn feature(el: &Element, n: usize, circular: bool, report: &mut Report) -> std::result::Result<Feature, String> {
    let name = clean_text(el.attr("name").unwrap_or_default());
    let raw_kind = el.attr("type").unwrap_or_default();
    let kind = word(raw_kind, "misc_feature");
    if !raw_kind.is_empty() && kind != raw_kind {
        report.add("feature type", "feature types", "changed to fit GenBank", Some(raw_kind.to_string()));
    }
    let strand = if el.attr("directionality") == Some("2") { Strand::Reverse } else { Strand::Forward };
    let direction = el.attr("directionality");
    if !matches!(direction, None | Some("0" | "1" | "2")) {
        report.add("feature", "features", "direction other than forward or reverse read as forward", direction.map(str::to_string));
    }
    report.ignore_attrs(false, el, &["name", "type", "directionality", "Segment", "Q"]);
    // Segments in 5' to 3' order: the file lists them left to right; a reverse feature is read the other way.
    let all: Vec<&Element> = el.children_named("Segment").collect();
    let mut segments: Vec<&Element> = all.iter().copied().filter(|s| s.attr("type") != Some("gap")).collect();
    for s in &all {
        report.ignore_attrs(false, s, &["range", "type", "name"]);
    }
    if segments.is_empty() {
        return Err("it has no segments".into());
    }
    if segments.len() < all.len() {
        report.add("feature", "features", "segment type 'gap' not imported (the other segments are joined without it)", None);
    }
    if segments.iter().any(|s| s.attr("type").is_some_and(|t| t != "standard")) {
        report.add("feature", "features", "segment type other than 'standard' or 'gap' read as standard", None);
    }
    let mut spans: Vec<Span> = Vec::new();
    for s in &segments {
        let (a, b) = parse_range(s.attr("range")).ok_or_else(|| format!("unreadable range {:?}", short(s.attr("range").unwrap_or_default())))?;
        if a < 1 || a > n || b < 1 || b > n {
            return Err(format!("range {a}-{b} is outside the {n} bases"));
        }
        if a <= b {
            spans.push(span(a - 1, b, strand));
        } else if circular {
            spans.push(span(a - 1, n, strand));
            spans.push(span(0, b, strand));
        } else {
            return Err(format!("range {a}-{b} runs over the origin, but the sequence is linear"));
        }
    }
    let mut parts = Vec::new();
    if strand == Strand::Reverse {
        spans.reverse();
        segments.reverse();
    }
    for (i, s) in segments.iter().enumerate() {
        if let Some(seg_name) = s.attr("name").map(clean_text).filter(|t| !t.is_empty()) {
            parts.push(format!("{}:{seg_name}", i + 1));
        }
    }
    let op = if spans.len() > 1 { LocationOp::Join } else { LocationOp::Single };
    let mut qualifiers = Vec::new();
    if !parts.is_empty() {
        qualifiers.push(Qualifier { key: "parts".into(), value: Some(parts.join(";")) });
    }
    for q in el.children_named("Q") {
        read_qualifier(q, &mut qualifiers, report);
    }
    let label = qualifiers.iter().find(|q| q.key == "label").map(|q| q.value.clone().unwrap_or_default());
    match label {
        Some(l) if !name.is_empty() && l != name => qualifiers.push(Qualifier { key: "name".into(), value: Some(name) }),
        Some(_) => {}
        None if !name.is_empty() => qualifiers.push(Qualifier { key: "label".into(), value: Some(name) }),
        None => {}
    }
    Ok(Feature { kind, location: Location { spans, op, verbatim: None }, qualifiers })
}

fn span(start: usize, end: usize, strand: Strand) -> Span {
    Span { start, end, strand, partial_start: false, partial_end: false, between: false }
}

/// `a-b` as two numbers
fn parse_range(text: Option<&str>) -> Option<(usize, usize)> {
    let (a, b) = text?.split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn read_qualifier(q: &Element, out: &mut Vec<Qualifier>, report: &mut Report) {
    const VALUE_ATTRS: [&str; 4] = ["text", "int", "predef", "real"];
    report.ignore_attrs(false, q, &["name", "V"]);
    let raw_key = q.attr("name").unwrap_or_default();
    if raw_key.is_empty() {
        report.add("qualifier", "qualifiers", "without a name not imported", None);
        return;
    }
    let key: String = raw_key.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '\'' | '*') { c } else { '_' }).collect();
    if key != raw_key {
        report.add("qualifier name", "qualifier names", "changed to fit GenBank", Some(raw_key.to_string()));
    }
    if q.children.is_empty() {
        out.push(Qualifier { key, value: None });
        return;
    }
    for v in q.children_named("V") {
        report.ignore_attrs(false, v, &VALUE_ATTRS);
        match VALUE_ATTRS.iter().find_map(|a| v.attr(a)) {
            Some(raw) => out.push(Qualifier { key: key.clone(), value: Some(clean_text(raw)) }),
            None => report.add("qualifier value", "qualifier values", "without text, int, predef or real not imported", None),
        }
    }
}

/// A feature key as one GenBank word
fn word(raw: &str, default: &str) -> String {
    let w: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '\'' | '*') { c } else { '_' }).collect();
    if w.is_empty() { default.to_string() } else { w }
}

/// Text from SnapGene: HTML (`<html><body>...`) loses its tags and comments, entities are decoded,
/// control characters and white space collapse to single spaces and the ends are trimmed.
fn clean_text(raw: &str) -> String {
    let lead = raw.trim_start();
    let is_html = lead.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("<html"));
    let text = if is_html { xml::decode_entities(&strip_tags(lead)) } else { raw.to_string() };
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Linear time: once no `>` (or no `-->`) is left anywhere after a point, none can close a later
/// `<` either, so the rest is text.
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut no_close = false;
    let mut no_comment_end = false;
    while let Some(at) = rest.find('<') {
        out.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        let end = if no_close {
            None
        } else if tail.starts_with("<!--") {
            if no_comment_end {
                None
            } else {
                let e = tail.find("-->").map(|e| e + 3);
                no_comment_end = e.is_none();
                e
            }
        } else {
            let e = tail.find('>').map(|e| e + 1);
            no_close = e.is_none();
            e
        };
        match end {
            Some(e) => rest = tail.get(e..).unwrap_or_default(),
            None => {
                // a '<' that never closes is text
                out.push('<');
                rest = tail.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------------------------
// Primers
// ---------------------------------------------------------------------------------------------

fn read_primers(p: &Packet, seq: &[u8], circular: bool, out: &mut Vec<Feature>, report: &mut Report) {
    let n = seq.len();
    let Some(root) = xml_root(p, "primer packet", "primer packets", report) else { return };
    if root.name != "Primers" {
        report.add("primer packet", "primer packets", "does not start with <Primers>; read anyway", Some(root.name.clone()));
    }
    report.ignore_attrs(true, &root, &["nextValidID", "recycledIDs", "Primer", "HybridizationParams"]);
    let min_tm = root.children_named("HybridizationParams").find_map(|h| h.attr("minMeltingTemperature")).and_then(finite_number);
    for h in root.children_named("HybridizationParams") {
        report.ignore_attrs(true, h, &["minMeltingTemperature"]);
    }
    for primer in root.children_named("Primer") {
        report.ignore_attrs(true, primer, &["name", "sequence", "BindingSite"]);
        let name = clean_text(primer.attr("name").unwrap_or_default());
        // the oligo 5'->3', letters only; its 5' bases beyond the annealed site are the tail
        let oligo: Vec<char> = primer.attr("sequence").map(|s| s.chars().filter(char::is_ascii_alphabetic).collect()).unwrap_or_default();
        let mut seen: HashSet<(usize, usize, bool)> = HashSet::new();
        let mut sites = 0usize;
        for site in primer.children_named("BindingSite") {
            sites += 1;
            report.ignore_attrs(true, site, &["location", "boundStrand", "meltingTemperature", "simplified", "annealedBases"]);
            let reverse = site.attr("boundStrand") == Some("1");
            let Some((a, b)) = parse_range(site.attr("location")).filter(|&(a, b)| a < n && b < n && (a <= b || circular)) else {
                report.add("primer binding site", "primer binding sites", "with an unreadable or out-of-range location not imported", None);
                continue;
            };
            if !seen.insert((a, b, reverse)) {
                continue; // SnapGene lists each site twice, once as "simplified"
            }
            let tm = site.attr("meltingTemperature").and_then(finite_number);
            if matches!((tm, min_tm), (Some(t), Some(m)) if t < m) {
                report.add("primer binding site", "primer binding sites", "below the file's minimum melting temperature not imported", None);
                continue;
            }
            let annealed = if a <= b { b - a + 1 } else { n - a + b + 1 };
            // LifeCraft rebuilds the annealing part from the template: say so when the oligo's
            // 3' end, or the file's annealedBases, holds other bases there (Ruling S2-R11)
            let given: Vec<char> = site.attr("annealedBases").map(|s| s.chars().filter(char::is_ascii_alphabetic).collect()).unwrap_or_default();
            let wrong = site_mismatches(seq, (a, b), reverse, &oligo).max(site_mismatches(seq, (a, b), reverse, &given));
            if wrong > 0 {
                let label = if name.is_empty() { "(unnamed)" } else { name.as_str() };
                let s = if wrong == 1 { "" } else { "es" };
                report.mismatch(format!(
                    "primer {}: its binding site {}..{} has {wrong} mismatch{s} with the oligo; LifeCraft shows the template's bases there",
                    short(label),
                    a.saturating_add(1),
                    b.saturating_add(1)
                ));
            }
            let tail: String = oligo.iter().take(oligo.len().saturating_sub(annealed)).collect();
            let strand = if reverse { Strand::Reverse } else { Strand::Forward };
            let mut spans = if a <= b { vec![span(a, b + 1, strand)] } else { vec![span(a, n, strand), span(0, b + 1, strand)] };
            if reverse {
                spans.reverse();
            }
            let op = if spans.len() > 1 { LocationOp::Join } else { LocationOp::Single };
            let mut qualifiers = Vec::new();
            if !name.is_empty() {
                qualifiers.push(Qualifier { key: "label".into(), value: Some(name.clone()) });
            }
            qualifiers.push(Qualifier { key: "note".into(), value: Some(PRIMER_NOTE.into()) });
            if !tail.is_empty() {
                qualifiers.push(Qualifier { key: "bench_tail".into(), value: Some(tail) });
            }
            out.push(Feature { kind: "primer_bind".into(), location: Location { spans, op, verbatim: None }, qualifiers });
        }
        if sites == 0 {
            report.add("primer", "primers", "has no binding site on this sequence and is not shown", None);
        }
    }
}

/// How many of a primer's 3′-end letters (`bases`, 5′→3′, aligned at the 3′ end) differ from the
/// template site `a..=b` (0-based inclusive, `a > b` across the origin) read on the primer's
/// strand, case ignored. A site longer than `bases` counts the bases it lacks too. Empty `bases`
/// (no sequence in the file) is never a mismatch.
fn site_mismatches(seq: &[u8], (a, b): (usize, usize), reverse: bool, bases: &[char]) -> usize {
    if bases.is_empty() {
        return 0;
    }
    let n = seq.len();
    let mut site: Vec<u8> =
        if a <= b { seq.get(a..=b).unwrap_or_default().to_vec() } else { [seq.get(a..).unwrap_or_default(), seq.get(..=b).unwrap_or_default()].concat() };
    if site.is_empty() || n == 0 {
        return 0;
    }
    if reverse {
        site = site.iter().rev().map(|&c| complement(c)).collect();
    }
    let differ = site.iter().rev().zip(bases.iter().rev()).filter(|(t, o)| !t.eq_ignore_ascii_case(&u8::try_from(**o).unwrap_or(b'?'))).count();
    differ.saturating_add(site.len().saturating_sub(bases.len()))
}

/// The IUPAC complement, uppercase (anything else stays as it is)
fn complement(b: u8) -> u8 {
    match b.to_ascii_uppercase() {
        b'A' => b'T',
        b'T' | b'U' => b'A',
        b'C' => b'G',
        b'G' => b'C',
        b'R' => b'Y',
        b'Y' => b'R',
        b'K' => b'M',
        b'M' => b'K',
        b'B' => b'V',
        b'V' => b'B',
        b'D' => b'H',
        b'H' => b'D',
        c => c,
    }
}

fn finite_number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}
