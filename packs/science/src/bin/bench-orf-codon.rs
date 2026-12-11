#![forbid(unsafe_code)]
//! Open reading frames (ATG to stop, standard code) on both strands. See
//! instruments/orf_codon/NOTES.md.

use bench_protocol::{Request, done, fail};
use bench_science::bio::{clean_seq, revcomp, translate_codon};
use serde_json::{Value, json};
use std::collections::BTreeMap;

struct Orf {
    strand: &'static str,
    frame: usize,
    start_nt: usize,
    end_nt: usize,
    aa_len: usize,
    protein: String,
    cds: String,
}

fn find_orfs_strand(seq: &str, strand: &'static str, min_aa: usize) -> Vec<Orf> {
    let b = seq.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    for frame in 0..3 {
        let mut i = frame;
        while i + 3 <= n {
            let cod = std::str::from_utf8(&b[i..i + 3]).unwrap();
            if cod == "ATG" {
                let mut prot = String::new();
                let mut j = i;
                let mut closed = false;
                while j + 3 <= n {
                    let c = std::str::from_utf8(&b[j..j + 3]).unwrap();
                    let aa = translate_codon(c);
                    if aa == '*' {
                        closed = true;
                        break;
                    }
                    prot.push(aa);
                    j += 3;
                }
                if closed && prot.len() >= min_aa {
                    out.push(Orf {
                        strand,
                        frame: frame + 1,
                        start_nt: i + 1,
                        end_nt: j + 3,
                        aa_len: prot.len(),
                        protein: prot,
                        cds: seq[i..j + 3].to_string(),
                    });
                    i = j + 3;
                    continue;
                }
            }
            i += 3;
        }
    }
    out
}

fn gc_pct(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let gc = s.chars().filter(|&c| c == 'G' || c == 'C').count();
    gc as f64 / s.len() as f64 * 100.0
}

/// IUPAC ambiguity letters and N: accepted, never part of a start or stop, translated as X.
const AMBIGUOUS: &str = "NRYSWKMBDHV";

fn main() {
    let req = Request::read();
    // RNA is read as DNA: U becomes T before anything is counted, so both strands see ATG.
    let seq = clean_seq(
        req.str("sequence").unwrap_or_else(|| fail("missing required input 'sequence'", None)),
    )
    .replace('U', "T");
    if let Some(c) = seq.chars().find(|&c| !"ACGT".contains(c) && !AMBIGUOUS.contains(c)) {
        fail(
            &format!("the sequence has the letter '{c}', which is not a nucleotide"),
            Some("give DNA or RNA: A, C, G, T or U, and the IUPAC ambiguity letters N, R, Y, S, W, K, M, B, D, H, V"),
        );
    }
    if seq.len() < 6 {
        fail("sequence too short to contain an ORF", None);
    }
    let min_aa = match req.inputs.get("min_aa_len") {
        None | Some(Value::Null) => 10,
        Some(v) => match v.as_u64() {
            Some(n) if n >= 1 => n as usize,
            _ => fail(
                &format!("min_aa_len must be a whole number of at least 1, got {v}"),
                Some("it is the shortest ORF kept, in amino acids, the start M counted and the stop not"),
            ),
        },
    };
    let n = seq.len();
    let ambiguous = seq.chars().filter(|c| AMBIGUOUS.contains(*c)).count();

    let mut orfs = find_orfs_strand(&seq, "+", min_aa);
    let rc = revcomp(&seq);
    orfs.extend(find_orfs_strand(&rc, "-", min_aa));
    orfs.sort_by(|a, b| b.aa_len.cmp(&a.aa_len));

    let mut gc3_pct: Option<f64> = None;
    let mut codon_counts: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(best) = orfs.first() {
        let bytes = best.cds.as_bytes();
        let mut gc3 = 0usize;
        let mut total_c = 0usize;
        let mut i = 0;
        while i + 3 <= bytes.len() {
            let cod = std::str::from_utf8(&bytes[i..i + 3]).unwrap();
            *codon_counts.entry(cod.to_string()).or_insert(0) += 1;
            if bytes[i + 2] == b'G' || bytes[i + 2] == b'C' {
                gc3 += 1;
            }
            total_c += 1;
            i += 3;
        }
        if total_c > 0 {
            gc3_pct = Some(gc3 as f64 / total_c as f64 * 100.0);
        }
    }

    let orf_rows: Vec<Value> = orfs
        .iter()
        .take(20)
        .map(|o| {
            // Forward-strand coordinates for both strands: on the minus strand the start codon's
            // first base is the higher number and the stop codon's last base the lower.
            let (start_nt, end_nt) = if o.strand == "-" { (n + 1 - o.start_nt, n + 1 - o.end_nt) } else { (o.start_nt, o.end_nt) };
            json!({
                "strand": o.strand,
                "frame": o.frame,
                "start_nt": start_nt,
                "end_nt": end_nt,
                "aa_len": o.aa_len,
                "protein": o.protein,
            })
        })
        .collect();

    done(json!({
        "seq_length_nt": n,
        "ambiguous_bases": ambiguous,
        "gc_pct": gc_pct(&seq),
        "orf_count": orfs.len(),
        "longest_orf_aa": orfs.first().map(|o| o.aa_len).unwrap_or(0),
        "longest_orf_gc3_pct": gc3_pct,
        "longest_protein": orfs.first().map(|o| o.protein.as_str()),
        "codon_usage": codon_counts,
        "orfs": orf_rows,
    }));
}
