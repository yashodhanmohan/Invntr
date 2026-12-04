//! Golden Gate assembly (S3 spec §3.4).
//!
//! One Type IIS enzyme cuts outside its own recognition sequence, so a part can be cut out of a
//! plasmid and leave no trace of the enzyme in the product. Each document is digested with that
//! enzyme and then:
//!
//! **A fragment is dropped when it still holds the recognition sequence, not when the enzyme could
//! still cut it.** In a normal part plasmid the two sites face outward from the insert, so each cut
//! lands inside the insert and the leftover backbone keeps its site whole with the cut position
//! past its own end. Asking whether the enzyme would cut that backbone again says no, and the
//! backbone goes into the assembly — which is the standard workflow, so the wrong test would give
//! a wrong construct every time.
//!
//! **A fragment with a blunt end is dropped too.** §3.4 makes every junction an overhang used
//! once, so an end nothing sticks out of has no business in the list: the two outer pieces of a
//! linear record end where nobody cut, blunt fits blunt, and such a piece would close into a
//! circle on its own. The enzyme itself must leave an overhang for the same reason.
//!
//! Then the fragments are ligated into a circle. Two kept fragments offering the same overhang, or
//! an overhang that reads the same on both strands, make more than one construct possible, and are
//! errors rather than a silent choice.

use std::collections::BTreeMap;

use crate::digest::digest_with;
use crate::enzymes::{Enzyme, enzymes};
use crate::iupac::revcomp;
use crate::{BioError, End, Fragment, LigateOutcome, LigateParams, find_dna, ligate};
use bench_core::{Record, Topology};

/// Every circular product these documents make when cut with one Type IIS enzyme. `enzyme` is an
/// index into [`enzymes`], as [`crate::index_of`] returns.
pub fn golden_gate(records: &[Record], enzyme: usize, max_assemblies: usize) -> Result<LigateOutcome, BioError> {
    golden_gate_with(enzymes(), records, enzyme, max_assemblies)
}

/// [`golden_gate`] over `table` ([`enzymes`] or a session's [`crate::table_with`]), which is the
/// table `enzyme` indexes.
pub fn golden_gate_with(table: &[Enzyme], records: &[Record], enzyme: usize, max_assemblies: usize) -> Result<LigateOutcome, BioError> {
    let Some(named) = table.get(enzyme) else {
        return Err(BioError::NoSuchEnzyme { number: enzyme.saturating_add(1), count: table.len() });
    };
    // A Type IIS enzyme cuts outside its own recognition sequence, which is the whole point: the
    // product keeps no site. An ordinary enzyme cuts inside it, so every fragment holding the site
    // would be dropped and most plasmids would come back as `SiteInEveryFragment` — a confusing
    // answer to the wrong question, and Task 7's UI offers the whole table.
    let len = i32::try_from(named.site.len()).unwrap_or(i32::MAX);
    let inside = |cut: i32| (0..=len).contains(&cut);
    if inside(named.cut_top) || inside(named.cut_bottom) {
        return Err(BioError::NotTypeIis { enzyme: named.name.clone(), why: "cuts inside its own recognition sequence".to_string() });
    }
    // Cutting outside the site is not enough: `MlyI` and `SchI` are both `GAGTC(5/5)`, which cuts
    // both strands in the same place. Every fragment would be blunt at both ends, blunt fits
    // blunt, and each piece would close into a circle on its own with no overhang for §3.4's
    // "used once" check to look at.
    if named.cut_top == named.cut_bottom {
        return Err(BioError::NotTypeIis { enzyme: named.name.clone(), why: "cuts both strands in the same place, so it leaves no overhang".to_string() });
    }
    let site = String::from_utf8_lossy(&named.site).to_string();
    let mut kept: Vec<Fragment> = Vec::new();
    let mut notices: Vec<String> = Vec::new();
    for rec in records {
        let (fragments, said) = digest_with(table, rec, &[enzyme])?;
        notices.extend(said);
        let before = kept.len();
        let mut blunt = 0usize;
        for f in fragments {
            if !find_dna(&f.footprint, Topology::Linear, &site)?.is_empty() {
                notices.push(format!("{}: a {} bp fragment still holds a {} site and was left out", rec.name, f.top_strand().len(), named.name));
            } else if f.left.bases.is_empty() || f.right.bases.is_empty() {
                // the two outer pieces of a linear record end where nobody cut, and a document with
                // no site at all is one such piece. Blunt fits blunt, so leaving it in let it close
                // into a circle on its own.
                blunt = blunt.saturating_add(1);
                notices.push(format!(
                    "{}: a {} bp fragment has a blunt end and was left out; every Golden Gate junction is an overhang used once",
                    rec.name,
                    f.top_strand().len()
                ));
            } else {
                kept.push(f);
            }
        }
        // "every fragment still holds the site" is only true when the site is why each one went
        if kept.len() == before && blunt == 0 {
            return Err(BioError::SiteInEveryFragment { record: rec.name.clone() });
        }
    }
    check_overhangs(&kept)?;
    let mut outcome = ligate(&kept, &LigateParams { want_circular: Some(true), max_assemblies })?;
    outcome.notices.extend(notices);
    Ok(outcome)
}

/// Every overhang must be used once and must tell its two strands apart.
///
/// An overhang that is its own reverse complement (`AATT`, `GATC`) lets a part go in backwards, so
/// it is ambiguous even when the search finds only one circle. Counting is on the reading that
/// sorts first of the overhang and its reverse complement, so one overhang is one count however
/// its fragment was supplied; a genuine overhang is on exactly two ends, the one that offers it
/// and the one that receives it.
fn check_overhangs(kept: &[Fragment]) -> Result<(), BioError> {
    let mut count: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
    for f in kept {
        for end in [&f.left, &f.right] {
            if end.bases.is_empty() {
                continue;
            }
            let upper = end.bases.to_ascii_uppercase();
            let flipped = revcomp(&upper);
            if upper == flipped {
                return Err(BioError::PalindromicOverhang { bases: shown(end) });
            }
            let key = if flipped < upper { flipped } else { upper };
            *count.entry(key).or_default() += 1;
        }
    }
    for (bases, seen) in count {
        if seen > 2 {
            return Err(BioError::OverhangNotUnique { bases: String::from_utf8_lossy(&bases).to_string() });
        }
    }
    Ok(())
}

/// An overhang as the error names it. A palindromic overhang reads the same whichever end of
/// whichever strand it is on, so which end it was found at does not matter here.
fn shown(end: &End) -> String {
    String::from_utf8_lossy(&end.bases.to_ascii_uppercase()).to_string()
}
