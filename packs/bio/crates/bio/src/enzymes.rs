//! The restriction enzyme table: Type II enzymes, one cut on each strand per site, and the
//! enzymes a session defines itself ([`parse_custom`]).
//!
//! **An enzyme is always addressed as an index into a table, never by name.** The built-in table
//! ([`enzymes`]) is one such table; a session that defined enzymes of its own uses
//! [`table_with`], which is the built-in table followed by the custom ones. Every function that
//! takes enzyme indices takes the table they index (`find_sites_in`, `choose_in`, `digest_with`,
//! `golden_gate_with`), so an index and the table it belongs to never come apart.

use crate::BioError;
use crate::iupac::mask;
use std::borrow::Cow;
use std::sync::OnceLock;

/// The longest recognition sequence a table row may have
const MAX_SITE_LEN: usize = 64;
/// The farthest a cut may lie from its site, in bases
const MAX_CUT_OFFSET: i32 = 1000;
/// How long the name of a custom enzyme may be
pub const CUSTOM_NAME_LEN: std::ops::RangeInclusive<usize> = 1..=40;
/// How many bases the site of a custom enzyme may have. The lower bound is the built-in table's
/// own rule (`make_enzymes.py` drops a site with fewer than four fixed bases: it would match
/// thousands of places); the upper one is a site somebody can still read.
pub const CUSTOM_SITE_LEN: std::ops::RangeInclusive<usize> = 4..=40;

/// A restriction enzyme. `site` is the recognition sequence in upper-case IUPAC letters, read 5' to
/// 3' on the strand the enzyme is named for. The cuts are gap positions counted from the first base
/// of the site on that strand: `cut_top` is where the strand the site is read on is cut, `cut_bottom`
/// where the other strand is cut. They may be negative or past the end of the site (Type IIS).
/// EcoRI (`G^AATTC`) has `cut_top` 1 and `cut_bottom` 5; BsaI (`GGTCTC(1/5)`) has 7 and 11.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enzyme {
    pub name: String,
    pub site: Vec<u8>,
    pub cut_top: i32,
    pub cut_bottom: i32,
    pub commercial: bool,
    /// A session defined this enzyme ([`parse_custom`]); it is in no table we ship
    pub custom: bool,
}

/// The built-in table, parsed once from `data/enzymes.tsv`. A table that does not parse (a build
/// error caught by the tests, not a runtime case) reads as empty.
pub fn enzymes() -> &'static [Enzyme] {
    static TABLE: OnceLock<Vec<Enzyme>> = OnceLock::new();
    TABLE.get_or_init(|| parse_enzymes(include_str!("../data/enzymes.tsv")).unwrap_or_default())
}

/// The index into [`enzymes`] of the enzyme with this name, whatever its case
pub fn index_of(name: &str) -> Option<usize> {
    enzymes().iter().position(|e| e.name.eq_ignore_ascii_case(name))
}

fn bad(line: usize, reason: impl Into<String>) -> BioError {
    BioError::BadEnzymeTable { line, reason: reason.into() }
}

/// Parse a table: `name<TAB>site<TAB>commercial` per line, `#` comments and blank lines skipped.
/// The site is IUPAC letters with the cuts written in it:
/// - `G^AATTC`: the top strand is cut at `^`; the bottom strand at the mirror position
///   (`size - top`), which is right for palindromic sites. `G^AATT_C` marks both cuts.
/// - `GGTCTC(1/5)`: top and bottom cut counted from the 3' end of the site (the first base after the
///   site is 1); zero and negative numbers reach back into or before the site.
///
/// The flag is `1` or `0`. Any problem is an error naming the line; names must be unique.
pub fn parse_enzymes(text: &str) -> Result<Vec<Enzyme>, BioError> {
    let mut out: Vec<Enzyme> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line_no = i + 1;
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        let [name, notation, flag] = cols.as_slice() else {
            return Err(bad(line_no, format!("expected 3 tab-separated columns, found {}", cols.len())));
        };
        if name.is_empty() || name.len() > 32 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(bad(line_no, format!("{name:?} is not an enzyme name")));
        }
        let commercial = match *flag {
            "1" => true,
            "0" => false,
            other => return Err(bad(line_no, format!("commercial flag {other:?} is not 0 or 1"))),
        };
        let (site, cut_top, cut_bottom) = parse_site(notation).map_err(|r| bad(line_no, r))?;
        if out.iter().any(|e| e.name == *name) {
            return Err(bad(line_no, format!("{name} appears twice")));
        }
        out.push(Enzyme { name: (*name).to_string(), site, cut_top, cut_bottom, commercial, custom: false });
    }
    Ok(out)
}

/// One enzyme a session defines itself: a name and a site in the same notation the table file uses
/// (`G^AATTC`, `G^AATT_C`, `GGTCTC(1/5)`; a 3′ overhang needs both cuts marked, so I-SceI is
/// `TAGGG_ATAA^CAGGGTAAT`). The site is upper-cased; the name keeps the case it was given.
///
/// The name is [`CUSTOM_NAME_LEN`] characters of ASCII letters, digits, `-`, `_` and `.`, which is
/// what the names of homing endonucleases need (`I-SceI`, `PI-PspI`). The site is
/// [`CUSTOM_SITE_LEN`] IUPAC letters. A clash with an enzyme already in the table is **not**
/// checked here: the caller holds the table and says so in its own words.
pub fn parse_custom(name: &str, notation: &str) -> Result<Enzyme, BioError> {
    let bad = |reason: String| BioError::BadCustomEnzyme { reason };
    let chars = name.chars().count();
    if !CUSTOM_NAME_LEN.contains(&chars) || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') {
        return Err(bad(format!(
            "an enzyme name is {} to {} characters of letters, digits, \"-\", \"_\" and \".\"",
            CUSTOM_NAME_LEN.start(),
            CUSTOM_NAME_LEN.end()
        )));
    }
    let (site, cut_top, cut_bottom) = parse_site(notation).map_err(bad)?;
    if !CUSTOM_SITE_LEN.contains(&site.len()) {
        return Err(bad(format!("a recognition site is {} to {} bases, this one has {}", CUSTOM_SITE_LEN.start(), CUSTOM_SITE_LEN.end(), site.len())));
    }
    // a custom enzyme is nobody's product: `commercial` says you can buy it, and this says the
    // session made it up
    Ok(Enzyme { name: name.to_string(), site, cut_top, cut_bottom, commercial: false, custom: true })
}

/// The built-in table followed by `custom`, which is the table a session's enzyme indices mean.
/// Borrowed, with no copy of the 600-row table, when there are no custom enzymes.
pub fn table_with(custom: &[Enzyme]) -> Cow<'static, [Enzyme]> {
    if custom.is_empty() {
        return Cow::Borrowed(enzymes());
    }
    let mut table = enzymes().to_vec();
    table.extend_from_slice(custom);
    Cow::Owned(table)
}

/// The index in `table` of the enzyme with this name, whatever its case. [`index_of`] is this over
/// the built-in table.
pub fn index_of_in(table: &[Enzyme], name: &str) -> Option<usize> {
    table.iter().position(|e| e.name.eq_ignore_ascii_case(name))
}

fn parse_site(notation: &str) -> Result<(Vec<u8>, i32, i32), String> {
    if let Some(open) = notation.find('(') {
        let (letters, rest) = notation.split_at(open);
        let site = letters_of(letters)?;
        let inner = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).ok_or("unclosed (")?;
        let (a, b) = inner.split_once('/').ok_or("expected (top/bottom)")?;
        let size = i32::try_from(site.len()).map_err(|_| "site too long")?;
        let top = offset(a)?.checked_add(size).ok_or("cut too far")?;
        let bottom = offset(b)?.checked_add(size).ok_or("cut too far")?;
        return Ok((site, top, bottom));
    }
    let (mut top, mut bottom): (Option<usize>, Option<usize>) = (None, None);
    let mut letters = Vec::new();
    for ch in notation.chars() {
        match ch {
            '^' if top.is_none() => top = Some(letters.len()),
            '_' if bottom.is_none() => bottom = Some(letters.len()),
            '^' | '_' => return Err("a cut is marked twice".into()),
            c => letters.push(c),
        }
    }
    let site = letters_of(&letters.into_iter().collect::<String>())?;
    let top = top.ok_or("no ^ in the site and no (top/bottom)")?;
    let bottom = bottom.unwrap_or_else(|| site.len().saturating_sub(top));
    let conv = |v: usize| i32::try_from(v).map_err(|_| "site too long");
    Ok((site, conv(top)?, conv(bottom)?))
}

fn letters_of(s: &str) -> Result<Vec<u8>, String> {
    if s.is_empty() || s.len() > MAX_SITE_LEN {
        return Err(format!("a site must be 1 to {MAX_SITE_LEN} letters, this one has {}", s.len()));
    }
    s.chars()
        .map(|c| {
            let u = c.to_ascii_uppercase();
            if u.is_ascii() && u != 'U' && mask(u as u8) != 0 { Ok(u as u8) } else { Err(format!("{c:?} is not an IUPAC letter")) }
        })
        .collect()
}

fn offset(s: &str) -> Result<i32, String> {
    let v: i32 = s.trim().parse().map_err(|_| format!("{s:?} is not a number"))?;
    if v.abs() > MAX_CUT_OFFSET { Err(format!("a cut {v} bases from the site is too far")) } else { Ok(v) }
}
