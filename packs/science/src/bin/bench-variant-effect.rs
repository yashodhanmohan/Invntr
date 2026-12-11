#![forbid(unsafe_code)]
//! Protein consequence of a DNA change in a coding sequence, with the HGVS protein description
//! where this program can write it correctly. See instruments/variant_effect/NOTES.md.

use bench_protocol::{Request, done, fail};
use bench_science::bio::{aa1_to_3, blosum62, clean_seq, grantham_distance, translate_codon};
use serde_json::{Value, json};

/// Translates codon by codon from the first base, up to and including the first stop codon.
/// A trailing one or two bases are ignored; with no stop, the protein runs to the end.
fn translate(cds: &str) -> Vec<char> {
    let b = cds.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        let aa = translate_codon(std::str::from_utf8(&b[i..i + 3]).unwrap());
        out.push(aa);
        if aa == '*' {
            break;
        }
        i += 3;
    }
    out
}

fn three(seq: &[char]) -> String {
    seq.iter().map(|&c| aa1_to_3(c)).collect()
}

/// `Lys2` for one residue, `Lys2_Glu4` for a run; `first` is the 0-based index of the first.
fn range(seq: &[char], first: usize) -> String {
    if seq.len() == 1 {
        format!("{}{}", aa1_to_3(seq[0]), first + 1)
    } else {
        format!("{}{}_{}{}", aa1_to_3(seq[0]), first + 1, aa1_to_3(seq[seq.len() - 1]), first + seq.len())
    }
}

/// A DNA allele: letters only, U read as T, and only A, C, G, T.
fn dna(req: &Request, key: &str) -> String {
    let raw = req.str(key).unwrap_or_else(|| fail(&format!("missing required input '{key}'"), None));
    let s = clean_seq(raw).replace('U', "T");
    if let Some(c) = s.chars().find(|c| !"ACGT".contains(*c)) {
        fail(&format!("'{key}' has the letter '{c}'; only A, C, G, T (or U) are read"), Some("ambiguous bases (N, R, Y, ...) have no single translation"));
    }
    s
}

fn main() {
    let req = Request::read();
    let cds = dna(&req, "cds");
    let ref_allele = dna(&req, "ref_allele");
    let alt_allele = dna(&req, "alt_allele");
    let pos = req
        .inputs
        .get("pos")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| fail("'pos' must be a whole number of at least 1 (the 1-based position of the first reference base in cds)", None)) as usize;

    let wt = translate(&cds);
    if !cds.starts_with("ATG") {
        fail("cds must start with the start codon ATG", Some("give the coding sequence only, from ATG to the stop codon"));
    }
    if !cds.len().is_multiple_of(3) || wt.last() != Some(&'*') || wt.len() * 3 != cds.len() {
        fail(
            "cds must be whole codons and end with its only in-frame stop codon (TAA, TAG or TGA)",
            Some("give the coding sequence only, from ATG to the stop codon"),
        );
    }
    if ref_allele == alt_allele {
        fail("ref_allele and alt_allele are the same: there is no variant", None);
    }
    let start = pos.checked_sub(1).unwrap_or_else(|| fail("'pos' must be at least 1", None));
    let end = start.checked_add(ref_allele.len()).filter(|&e| e <= cds.len() && start < cds.len()).unwrap_or_else(|| {
        fail("variant position/ref_allele out of CDS bounds", Some("pos is 1-based within cds; an insertion (empty ref_allele) goes before the base at pos"))
    });
    if cds[start..end] != ref_allele {
        fail(&format!("CDS at pos {pos} is '{}', not '{ref_allele}'", &cds[start..end]), Some("verify 1-based CDS coordinate and reference allele"));
    }
    let mut_cds = format!("{}{}{}", &cds[..start], alt_allele, &cds[end..]);
    let mt = translate(&mut_cds);

    let len_diff = alt_allele.len() as isize - ref_allele.len() as isize;
    let frameshift = len_diff % 3 != 0;
    let codons = len_diff / 3;
    // The variant protein still ends at a stop exactly where the codon count says it should.
    let stop_kept = !frameshift && mt.last() == Some(&'*') && mt.len() as isize == wt.len() as isize + codons;
    let mut f = 0;
    while f < wt.len() && f < mt.len() && wt[f] == mt[f] {
        f += 1;
    }

    // (consequence, hgvs, single residue pair for the scores, first changed residue)
    let (consequence, hgvs, pair, protein_pos): (&str, Option<String>, Option<(char, char)>, Option<usize>) = if wt == mt {
        // Protein unchanged. One codon touched: name its residue; otherwise the whole protein.
        if !ref_allele.is_empty() && len_diff == 0 && start / 3 == (end - 1) / 3 {
            let c = start / 3;
            ("synonymous", Some(format!("p.{}{}=", aa1_to_3(wt[c]), c + 1)), Some((wt[c], wt[c])), Some(c + 1))
        } else {
            ("synonymous", Some("p.=".into()), None, None)
        }
    } else if f == 0 {
        // The start codon is changed or lost: the consequence for the protein is unknown.
        ("start_loss", Some("p.Met1?".into()), None, Some(1))
    } else if f >= wt.len() {
        unreachable!("the wild type ends with its stop, so a difference shows before its end")
    } else if wt[f] == '*' && !stop_kept {
        // The stop codon is changed: a C-terminal extension. Written only when the new frame runs
        // off the end of the sequence given (extTer?); HGVS's count for a new stop is ambiguous.
        let text = match mt.get(f) {
            Some(&m) if mt.last() != Some(&'*') => Some(format!("p.Ter{}{}extTer?", f + 1, aa1_to_3(m))),
            _ => None,
        };
        ("stop_loss", text, None, Some(f + 1))
    } else if mt.get(f) == Some(&'*') {
        // An immediate stop is a nonsense substitution, whatever the DNA change.
        (if frameshift { "frameshift" } else { "nonsense" }, Some(format!("p.{}{}Ter", aa1_to_3(wt[f]), f + 1)), None, Some(f + 1))
    } else if frameshift {
        // The new stop is counted from the first changed residue, which is number 1.
        let text = mt.get(f).map(|&m| {
            let ter = match mt.iter().position(|&c| c == '*') {
                Some(s) => (s - f + 1).to_string(),
                None => "?".into(),
            };
            format!("p.{}{}{}fsTer{ter}", aa1_to_3(wt[f]), f + 1, aa1_to_3(m))
        });
        ("frameshift", text, None, Some(f + 1))
    } else {
        // In frame. The longest common start was taken first, so the change sits as far towards
        // the C-terminus as it can (HGVS 3' rule); what is left after the common end is the change.
        let cons = if len_diff > 0 {
            "inframe_insertion"
        } else if len_diff < 0 {
            "inframe_deletion"
        } else {
            "missense"
        };
        let early_stop = mt.last() == Some(&'*') && (mt.len() as isize) < wt.len() as isize + codons;
        if len_diff == 0 && early_stop {
            // Same length, and a stop comes in after a changed residue: HGVS writes the changed
            // stretch up to and including the new stop as one deletion-insertion
            // (p.Pro578_Lys579delinsLeuTer). A stop is gained, so the consequence is nonsense.
            let s_idx = mt.len() - 1;
            let text = format!("p.{}delins{}", range(&wt[f..=s_idx], f), three(&mt[f..=s_idx]));
            ("nonsense", Some(text), None, Some(f + 1))
        } else if !stop_kept {
            // A stop brought in by an insertion or deletion, or a lost stop: left unwritten.
            (cons, None, None, Some(f + 1))
        } else {
            let mut tail = 0;
            while tail < wt.len() - f && tail < mt.len() - f && wt[wt.len() - 1 - tail] == mt[mt.len() - 1 - tail] {
                tail += 1;
            }
            let gone = &wt[f..wt.len() - tail];
            let come = &mt[f..mt.len() - tail];
            let (text, pair) = match (gone.len(), come.len()) {
                (1, 1) => (Some(format!("p.{}{}", range(gone, f), aa1_to_3(come[0]))), Some((gone[0], come[0]))),
                (0, k) if f >= k && wt[f - k..f] == *come => (Some(format!("p.{}dup", range(&wt[f - k..f], f - k))), None),
                // An insertion just before the stop would be flanked by Ter, a form the HGVS
                // insertion page does not show: left unwritten.
                (0, _) if wt[f] == '*' => (None, None),
                (0, _) => (Some(format!("p.{}_{}ins{}", range(&wt[f - 1..f], f - 1), range(&wt[f..=f], f), three(come))), None),
                (_, 0) => (Some(format!("p.{}del", range(gone, f))), None),
                // Same count with an unchanged residue in between: HGVS lists each change on its
                // own (p.[Ser44Arg;Trp46Arg]), which this program does not write.
                (j, k) if j == k && gone.iter().zip(come.iter()).any(|(a, b)| a == b) => (None, None),
                _ => (Some(format!("p.{}delins{}", range(gone, f), three(come))), None),
            };
            (cons, text, pair, Some(f + 1))
        }
    };

    // Scores only for one residue replaced by one other residue (or itself, when synonymous).
    let (b62, grantham) = match pair {
        Some((a, b)) if a != '*' && b != '*' => (blosum62(a, b), grantham_distance(a, b)),
        _ => (None, None),
    };
    let residues = |p: &[char]| p.iter().filter(|&&c| c != '*').count();

    done(json!({
        "consequence": consequence,
        "hgvs_p": hgvs,
        "protein_pos": protein_pos,
        "blosum62": b62,
        "grantham_distance": grantham,
        "wt_protein_len": residues(&wt),
        "mut_protein_len": residues(&mt),
        "mut_protein_has_stop": mt.last() == Some(&'*'),
    }));
}
