//! Cutting a record with restriction enzymes (S3 spec §3.2).
//!
//! **The break, not the site.** A cut is a pair of gap positions, one per strand. S1's
//! [`find_sites`](crate::find_sites) reduces them modulo the length, which loses the sign for a
//! site that straddles the origin, so `digest` derives each break itself from the site's start, its
//! strand and the **signed** offsets in the enzyme table, and reduces only at the end:
//!
//! - a `+` strand site at `s`: `top = s + cut_top`, `bottom = s + cut_bottom`;
//! - a `−` strand site: the enzyme's own top strand is our bottom strand and its offsets count
//!   leftwards from the far end of the site, so `top = s + site_len − cut_bottom` and
//!   `bottom = s + site_len − cut_top`;
//! - `bottom − top` **before** reduction is the overhang: positive a 5′ overhang of that many
//!   bases, negative a 3′ overhang, zero blunt. Biopython's signed `ovhg` is the same number with
//!   the opposite sign, which the oracle checks.

use crate::enzymes::{Enzyme, enzymes};
use crate::fragment::{Window, carry_features, window_bases};
use crate::sites::find_sites_in;
use crate::{BioError, End, EndKind, Fragment, Source};
use bench_core::{Record, Strand, Topology};
use std::collections::HashSet;

/// More fragments than this is an error ([`BioError::TooManyFragments`]): a 4.6 Mb genome cut with
/// a four-base cutter is the case that needs it.
pub const MAX_FRAGMENTS: usize = 10_000;

/// The most notices [`digest`] returns. Each one names a place, so a large record with overlapping
/// enzymes can make one per break; past this the list ends with `and N more`. Nobody reads a
/// thousand notices, and the command API has to carry every one of them.
pub const MAX_NOTICES: usize = 100;

/// One double-strand break: the gap the top strand is cut at, reduced to `0..n`, and the overhang
/// `bottom − top`, which keeps its sign from before the reduction.
#[derive(Debug, Clone, Copy)]
struct Break {
    top: usize,
    overhang: i64,
    enzyme: usize,
}

impl Break {
    /// The top cut as a signed number, for the arithmetic below
    fn top(&self) -> i64 {
        i64::try_from(self.top).unwrap_or(i64::MAX)
    }

    /// The first base of the overhang region, which may be before the origin of a circle
    fn lo(&self) -> i64 {
        self.top().saturating_add(self.overhang.min(0))
    }

    /// One past the last base of the overhang region
    fn hi(&self) -> i64 {
        self.top().saturating_add(self.overhang.max(0))
    }

    /// Bases of this break's overhang that lie left of its top cut (a 3′ overhang)
    fn left_bases(&self) -> usize {
        usize::try_from(self.overhang.min(0).unsigned_abs()).unwrap_or(0)
    }

    /// Bases of this break's overhang that lie right of its top cut (a 5′ overhang)
    fn right_bases(&self) -> usize {
        usize::try_from(self.overhang.max(0).unsigned_abs()).unwrap_or(0)
    }

    fn kind(&self) -> EndKind {
        match self.overhang {
            0 => EndKind::Blunt,
            v if v > 0 => EndKind::FivePrime,
            _ => EndKind::ThreePrime,
        }
    }

    /// The end this break leaves on both of the fragments that meet at it: the bases of its
    /// overhang region, read along the top strand
    fn end(&self, seq: &[u8], n: usize) -> End {
        let start = self.lo().rem_euclid(i64::try_from(n.max(1)).unwrap_or(1));
        let start = usize::try_from(start).unwrap_or(0);
        let len = usize::try_from(self.overhang.unsigned_abs()).unwrap_or(0);
        End { kind: self.kind(), bases: window_bases(seq, start, len), cut: true }
    }

    fn name<'a>(&self, table: &'a [Enzyme]) -> &'a str {
        table.get(self.enzyme).map_or("an enzyme", |e| e.name.as_str())
    }
}

/// Cut `rec` with the listed enzymes (indices into [`enzymes`]; unknown indices and repeats are
/// ignored) and return its fragments in position order, together with notices about breaks that
/// could not happen.
///
/// A circular record with *k* breaks gives *k* fragments, the first starting at the first break; a
/// linear one gives *k* + 1, and the two outer pieces keep the record's own ends, which are blunt
/// because they were never cut. A circular record with no break is an error
/// ([`BioError::NoSite`]): a circle must be cut before its fragments can be joined.
///
/// Two sites that give the same break are one double-strand break. Two breaks with the same top
/// cut and a different bottom cut cannot both happen on one molecule, so the one whose enzyme name
/// sorts first is kept (never the one the user happened to list first) and a notice names both.
/// A break whose overhang region overlaps the one before it would leave a fragment with no
/// double-stranded part at all, so it is dropped with a notice naming both enzymes. On a linear
/// record a break that falls outside the sequence is dropped with a notice naming the enzyme.
///
/// More than [`MAX_FRAGMENTS`] fragments is [`BioError::TooManyFragments`].
pub fn digest(rec: &Record, enzyme_list: &[usize]) -> Result<(Vec<Fragment>, Vec<String>), BioError> {
    digest_with(enzymes(), rec, enzyme_list)
}

/// [`digest`] over `table` ([`enzymes`] or a session's [`crate::table_with`]), which is the table
/// `enzyme_list` indexes.
pub fn digest_with(table: &[Enzyme], rec: &Record, enzyme_list: &[usize]) -> Result<(Vec<Fragment>, Vec<String>), BioError> {
    let n = rec.seq.len();
    let circular = rec.topology == Topology::Circular;
    let mut notices = Notices::default();
    // once per record, never once per fragment: a 4.6 Mb genome takes about 0.05 s to fingerprint
    // and a 646-fragment digest must not pay that 646 times (Ruling S3-R26)
    let fp = crate::history::fingerprint(&rec.seq, rec.topology);
    if n == 0 {
        return if circular { Err(no_site(table, enzyme_list)) } else { Ok((vec![whole(rec, &[], &fp)], notices.finish())) };
    }
    let breaks = resolve(table, breaks_of(table, rec, enzyme_list, &mut notices)?, n, circular, &mut notices);
    if breaks.is_empty() {
        return if circular { Err(no_site(table, enzyme_list)) } else { Ok((vec![whole(rec, &rec.features, &fp)], notices.finish())) };
    }
    let count = if circular { breaks.len() } else { breaks.len().saturating_add(1) };
    if count > MAX_FRAGMENTS {
        return Err(BioError::TooManyFragments { max: MAX_FRAGMENTS });
    }
    let mut out = Vec::with_capacity(count);
    if circular {
        for (i, b) in breaks.iter().enumerate() {
            let next = breaks.get(i.saturating_add(1) % breaks.len()).copied().unwrap_or(*b);
            // the top strand of this fragment runs from one top cut to the next, the whole way
            // round when there is only one break
            let top_len = next.top.saturating_add(n).saturating_sub(b.top).saturating_sub(1) % n + 1;
            let len = top_len.saturating_add(next.right_bases()).saturating_add(b.left_bases());
            let start = usize::try_from(b.lo().rem_euclid(i64::try_from(n).unwrap_or(1))).unwrap_or(0);
            out.push(piece(rec, start, len, b.end(&rec.seq, n), next.end(&rec.seq, n), &fp));
        }
        return Ok((out, notices.finish()));
    }
    // the two outer ends of a linear record were never cut
    let mut left = End::record_end();
    let mut from = 0usize;
    for b in &breaks {
        let to = usize::try_from(b.hi()).unwrap_or(0).min(n);
        let right = b.end(&rec.seq, n);
        out.push(piece(rec, from, to.saturating_sub(from), left, right.clone(), &fp));
        left = right;
        from = usize::try_from(b.lo()).unwrap_or(0).min(n);
    }
    out.push(piece(rec, from, n.saturating_sub(from), left, End::record_end(), &fp));
    Ok((out, notices.finish()))
}

fn no_site(table: &[Enzyme], enzyme_list: &[usize]) -> BioError {
    let mut names: Vec<&str> = Vec::new();
    for &i in enzyme_list {
        if let Some(name) = table.get(i).map(|e| e.name.as_str())
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    BioError::NoSite { enzymes: names.join(", ") }
}

/// The whole record as its only fragment: nothing was cut, so its features come across as they
/// are, a location kept as text included.
fn whole(rec: &Record, features: &[bench_core::Feature], fp: &str) -> Fragment {
    Fragment {
        footprint: rec.seq.clone(),
        left: End::record_end(),
        right: End::record_end(),
        source: Source { record: rec.name.clone(), fingerprint: fp.to_string(), start: 0, len: rec.seq.len(), reversed: false, features: features.to_vec() },
    }
}

/// One fragment: `len` bases of the record from `start`, around the origin if it runs past the end
fn piece(rec: &Record, start: usize, len: usize, left: End, right: End, fp: &str) -> Fragment {
    let n = rec.seq.len();
    let window = Window::new(start, len, n, rec.topology == Topology::Circular);
    Fragment {
        footprint: window_bases(&rec.seq, start, len),
        left,
        right,
        source: Source { record: rec.name.clone(), fingerprint: fp.to_string(), start, len, reversed: false, features: carry_features(&rec.features, &window) },
    }
}

/// Every break the enzymes make, derived from the signed cut offsets in the table. A linear record
/// is searched as a circle so that a site running past its end, or cutting past it, can be named in
/// a notice instead of quietly vanishing.
fn breaks_of(table: &[Enzyme], rec: &Record, enzyme_list: &[usize], notices: &mut Notices) -> Result<Vec<Break>, BioError> {
    let n = rec.seq.len();
    let circular = rec.topology == Topology::Circular;
    let sites = find_sites_in(table, &rec.seq, Topology::Circular, enzyme_list)?;
    let mut out = Vec::with_capacity(sites.len());
    for site in sites {
        let Some(enzyme) = table.get(site.enzyme) else { continue };
        let Ok(start) = i64::try_from(site.site_start) else { continue };
        let Ok(site_len) = i64::try_from(enzyme.site.len()) else { continue };
        let (top, bottom) = match site.strand {
            Strand::Forward => (start + i64::from(enzyme.cut_top), start + i64::from(enzyme.cut_bottom)),
            Strand::Reverse => (start + site_len - i64::from(enzyme.cut_bottom), start + site_len - i64::from(enzyme.cut_top)),
        };
        let length = i64::try_from(n).unwrap_or(i64::MAX);
        if !circular {
            if start + site_len > length {
                // the site only exists if the molecule is a circle
                continue;
            }
            if !(1..length).contains(&top) || !(1..length).contains(&bottom) {
                let note = format!("{} cuts outside the sequence at its site at base {}", enzyme.name, site.site_start.saturating_add(1));
                notices.push(note);
                continue;
            }
        }
        let Ok(reduced) = usize::try_from(top.rem_euclid(length.max(1))) else { continue };
        out.push(Break { top: reduced, overhang: bottom - top, enzyme: site.enzyme });
    }
    Ok(out)
}

/// One break per place, in order of the top cut: duplicates dropped, enzymes that disagree about
/// the bottom cut settled by name, and breaks too close together dropped.
fn resolve(table: &[Enzyme], mut breaks: Vec<Break>, n: usize, circular: bool, notices: &mut Notices) -> Vec<Break> {
    breaks.sort_by(|a, b| a.top.cmp(&b.top).then_with(|| a.name(table).cmp(b.name(table))).then(a.overhang.cmp(&b.overhang)));
    let mut one_per_place: Vec<Break> = Vec::with_capacity(breaks.len());
    for b in breaks {
        match one_per_place.last() {
            // the same place: the same break again, or two enzymes that cannot both cut here
            Some(kept) if kept.top == b.top => {
                if kept.overhang != b.overhang {
                    notices.push(both(table, kept, &b, "cut at base", b.top.saturating_add(1)));
                }
            }
            _ => one_per_place.push(b),
        }
    }
    let length = i64::try_from(n).unwrap_or(i64::MAX);
    let mut kept: Vec<Break> = Vec::with_capacity(one_per_place.len());
    for b in one_per_place {
        match kept.last() {
            // no double-stranded bases between the two breaks: the molecule cannot be cut twice here
            Some(before) if b.lo() - before.hi() <= 0 => {
                notices.push(both(table, before, &b, "cut too close together, near base", b.top.saturating_add(1)));
            }
            _ => kept.push(b),
        }
    }
    // round the origin, the last break is just as close to the first
    if circular {
        while kept.len() > 1 {
            let (Some(first), Some(last)) = (kept.first().copied(), kept.last().copied()) else { break };
            if first.lo() + length - last.hi() > 0 {
                break;
            }
            notices.push(both(table, &first, &last, "cut too close together, near base", last.top.saturating_add(1)));
            kept.pop();
        }
        // a single break whose own overhang runs the whole way round cannot happen either
        if let Some(only) = kept.first().copied()
            && kept.len() == 1
            && only.lo() + length - only.hi() <= 0
        {
            notices.push(format!("{} needs more bases than this sequence has", only.name(table)));
            kept.clear();
        }
    }
    kept
}

/// The notices of one digest: unique, in the order they were made, capped at [`MAX_NOTICES`] with
/// a line counting what is left out.
#[derive(Default)]
struct Notices {
    seen: HashSet<String>,
    out: Vec<String>,
    left_out: usize,
}

impl Notices {
    fn push(&mut self, note: String) {
        if !self.seen.insert(note.clone()) {
            return;
        }
        if self.out.len() < MAX_NOTICES {
            self.out.push(note);
        } else {
            self.left_out = self.left_out.saturating_add(1);
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.left_out > 0 {
            self.out.push(format!("and {} more", self.left_out));
        }
        self.out
    }
}

/// A notice naming two enzymes and the place, with the later break dropped
fn both(table: &[Enzyme], kept: &Break, dropped: &Break, what: &str, base: usize) -> String {
    format!("{} and {} {what} {base}; the cut by {} was left out", kept.name(table), dropped.name(table), dropped.name(table))
}
