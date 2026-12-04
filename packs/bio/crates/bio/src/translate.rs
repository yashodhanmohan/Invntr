//! Translation with any of the NCBI genetic codes ([`crate::GeneticCode`]).

use crate::BioError;
use crate::genetic_code::{GeneticCode, genetic_code};
use crate::iupac::{A, C, G, T, mask, revcomp};
use bench_core::{Feature, Record, Strand};

/// Largest number of bases `translate_feature` will pull out of a record
const MAX_EXTRACT: usize = 1 << 28;

fn tcag(bit: u8) -> usize {
    match bit {
        T => 0,
        C => 1,
        A => 2,
        _ => 3,
    }
}

fn one_codon(code: &GeneticCode, a: u8, b: u8, c: u8) -> u8 {
    let (ma, mb, mc) = (mask(a), mask(b), mask(c));
    if ma == 0 || mb == 0 || mc == 0 {
        return b'X';
    }
    let mut found: Option<u8> = None;
    for x in [A, C, G, T].into_iter().filter(|x| ma & x != 0) {
        for y in [A, C, G, T].into_iter().filter(|y| mb & y != 0) {
            for z in [A, C, G, T].into_iter().filter(|z| mc & z != 0) {
                let aa = code.amino_acid_at(16 * tcag(x) + 4 * tcag(y) + tcag(z));
                match found {
                    None => found = Some(aa),
                    Some(f) if f == aa => {}
                    Some(_) => return b'X',
                }
            }
        }
    }
    found.unwrap_or(b'X')
}

/// Translate in frame from the first base, upper or lower case. `*` is a stop, `X` a codon that
/// is unclear: a codon with an IUPAC ambiguity gives its amino acid when every base it could
/// stand for codes for that same amino acid (`CGN` is `R`, `TAR` is `*`), otherwise `X`, and so
/// does any codon holding a letter that is not an IUPAC code. A trailing partial codon is dropped.
/// A start codon reads as its amino acid (GTG is `V`), as NCBI's plain translation does.
///
/// `code` comes from [`genetic_code`] (an NCBI table number, checked) or is
/// [`crate::STANDARD`], so no table is ever guessed.
pub fn translate(seq: &[u8], code: &GeneticCode) -> Vec<u8> {
    seq.as_chunks::<3>().0.iter().map(|[a, b, d]| one_codon(code, *a, *b, *d)).collect()
}

/// The bases of a feature in 5'-to-3' order: each span cut from the record, reverse-strand spans
/// reverse-complemented, joined in the model's span order.
fn extract(rec: &Record, f: &Feature) -> Result<Vec<u8>, BioError> {
    if f.location.verbatim.is_some() {
        return Err(BioError::BadFeature("its location is kept as written and cannot be read".into()));
    }
    let total = f.location.spans.iter().fold(0usize, |n, s| n.saturating_add(s.end.saturating_sub(s.start)));
    if total > MAX_EXTRACT {
        return Err(BioError::BadFeature(format!("{total} bases is too long")));
    }
    let mut out = Vec::with_capacity(total);
    for s in &f.location.spans {
        let part = rec
            .seq
            .get(s.start..s.end)
            .ok_or_else(|| BioError::BadFeature(format!("{}..{} is outside the {} bases of the sequence", s.start.saturating_add(1), s.end, rec.seq.len())))?;
        if s.strand == Strand::Reverse {
            out.extend(revcomp(part));
        } else {
            out.extend_from_slice(part);
        }
    }
    Ok(out)
}

/// Translate a feature (normally a CDS): its parts joined, reverse strand complemented,
/// `/codon_start - 1` bases dropped, then read with `/transl_table` (default 1). The result runs
/// to the end of the feature and keeps the stop as `*`; a first codon such as GTG is `V`, not `M`.
/// A `/transl_table` that is not a number, or not an NCBI table, is an error: a wrong code would
/// give a confident wrong protein.
pub fn translate_feature(rec: &Record, f: &Feature) -> Result<Vec<u8>, BioError> {
    let skip = match f.qualifier("codon_start").map(str::trim) {
        None | Some("") => 0,
        Some("1") => 0,
        Some("2") => 1,
        Some("3") => 2,
        Some(other) => return Err(BioError::BadFeature(format!("codon_start {other:?} is not 1, 2 or 3"))),
    };
    let code = match f.qualifier("transl_table").map(str::trim) {
        None | Some("") => crate::STANDARD,
        Some(t) => genetic_code(t.parse::<u32>().map_err(|_| BioError::BadFeature(format!("transl_table {t:?} is not a number")))?)?,
    };
    let bases = extract(rec, f)?;
    Ok(translate(bases.get(skip..).unwrap_or(&[]), code))
}
