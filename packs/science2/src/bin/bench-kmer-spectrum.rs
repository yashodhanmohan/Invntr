#![forbid(unsafe_code)]
//! k-mer spectrum of DNA reads or of one sequence.
//!
//! Every window of k bases is packed two bits per base into a u64 (k <= 31), optionally merged
//! with its reverse complement (canonical), sorted and run-length counted. From the counts:
//! the spectrum h(m) (how many distinct k-mers occur m times), distinct and unique k-mers,
//! Shannon entropy of the k-mer distribution, linguistic complexity (vocabulary used over the
//! vocabulary possible, word lengths 1..k), a genome-size estimate from the spectrum peak
//! (k-mer occurrences at or above the error valley, divided by the peak multiplicity) and the
//! most frequent k-mers with their enrichment over a base-composition model.
//!
//! Reads come from `sequences`, from FASTA / FASTQ / one-read-per-line text, from a staged file,
//! or from a built-in seeded shotgun simulator (random circular genome, uniform read starts,
//! substitution errors) whose true genome size is known.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::fmt::Write as _;

/// Most bases counted in one run (8 bytes of memory per k-mer).
const MAX_BASES: u64 = 20_000_000;
/// Linguistic complexity needs one counting pass per word length; above this it is skipped.
const LC_MAX_BASES: u64 = 2_000_000;
/// Rows of the spectrum kept in the readings (the csv always has all of them).
const SPECTRUM_ROWS: usize = 200;
const AMBIG: u8 = 4;

fn encode(read: &str, idx: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(read.len());
    for ch in read.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let c = match ch.to_ascii_uppercase() {
            'A' => 0,
            'C' => 1,
            'G' => 2,
            'T' | 'U' => 3,
            'N' | 'R' | 'Y' | 'S' | 'W' | 'K' | 'M' | 'B' | 'D' | 'H' | 'V' => AMBIG,
            other => fail(
                &format!("sequence {} holds '{other}', which is not a nucleotide letter", idx + 1),
                Some("use A, C, G, T (or U); N and the IUPAC ambiguity letters are accepted and break the k-mers that span them; FASTA or FASTQ text goes in sequence_text or sequence_file"),
            ),
        };
        v.push(c);
    }
    v
}

/// FASTA (first line starts with '>'), FASTQ (starts with '@', four lines per read) or one read
/// per line.
fn parse_text(text: &str) -> Result<Vec<String>, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let Some(first) = lines.first() else {
        return Err("the sequence text is empty".into());
    };
    let mut seqs = vec![];
    if first.starts_with('>') {
        let mut cur: Option<String> = None;
        for l in &lines {
            if l.starts_with('>') {
                if let Some(s) = cur.take() {
                    seqs.push(s);
                }
                cur = Some(String::new());
            } else if !l.starts_with(';') {
                if let Some(s) = cur.as_mut() {
                    s.push_str(l);
                }
            }
        }
        if let Some(s) = cur.take() {
            seqs.push(s);
        }
    } else if first.starts_with('@') {
        if lines.len() % 4 != 0 {
            return Err(format!("FASTQ text must hold four lines per read, but it has {} non-empty lines", lines.len()));
        }
        for (i, rec) in lines.chunks(4).enumerate() {
            if !rec[0].starts_with('@') || !rec[2].starts_with('+') {
                return Err(format!("FASTQ record {} does not have '@name', bases, '+', qualities", i + 1));
            }
            seqs.push(rec[1].to_string());
        }
    } else {
        seqs.extend(lines.iter().map(|l| l.to_string()));
    }
    Ok(seqs)
}

/// Calls `emit` for every k-mer of one read that holds no ambiguous base. Returns the number of
/// windows the read has (valid or not): L - k + 1, or L when read as a circle.
fn walk(read: &[u8], k: usize, circular: bool, canonical: bool, emit: &mut impl FnMut(u64)) -> u64 {
    let l = read.len();
    if l < k {
        return 0;
    }
    let mask: u64 = (1u64 << (2 * k)) - 1;
    let shift = 2 * (k - 1);
    let n = if circular { l + k - 1 } else { l };
    let (mut fwd, mut rev, mut run) = (0u64, 0u64, 0usize);
    for i in 0..n {
        let c = read[if i < l { i } else { i - l }];
        if c == AMBIG {
            run = 0;
            fwd = 0;
            rev = 0;
            continue;
        }
        fwd = ((fwd << 2) | c as u64) & mask;
        rev = (rev >> 2) | ((3 - c as u64) << shift);
        run += 1;
        if run >= k {
            emit(if canonical { fwd.min(rev) } else { fwd });
        }
    }
    (if circular { l } else { l - k + 1 }) as u64
}

fn collect(reads: &[Vec<u8>], k: usize, circular: bool, canonical: bool) -> (Vec<u64>, u64) {
    let mut km = vec![];
    let mut windows = 0u64;
    for r in reads {
        windows += walk(r, k, circular, canonical, &mut |x| km.push(x));
    }
    (km, windows)
}

/// How many different words of length i exist: 4^i, or the strand-merged count
/// (4^i + 4^(i/2)) / 2 for even i (the 4^(i/2) palindromes are their own reverse complement)
/// and 4^i / 2 for odd i.
fn possible(i: usize, canonical: bool) -> u64 {
    let all = 1u64 << (2 * i);
    if !canonical {
        all
    } else if i % 2 == 0 {
        (all + (1u64 << i)) / 2
    } else {
        all / 2
    }
}

fn kmer_text(mut v: u64, k: usize) -> String {
    let mut s = vec![b'A'; k];
    for j in (0..k).rev() {
        s[j] = b"ACGT"[(v & 3) as usize];
        v >>= 2;
    }
    String::from_utf8(s).unwrap_or_default()
}

fn revcomp_code(v: u64, k: usize) -> u64 {
    let mut x = v;
    let mut r = 0u64;
    for _ in 0..k {
        r = (r << 2) | (3 - (x & 3));
        x >>= 2;
    }
    r
}

/// SplitMix64 (Steele, Lea and Flood 2014): a fixed seed gives the same reads on every machine.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Uniform in 0..n for n < 2^32.
    fn below(&mut self, n: u64) -> u64 {
        ((self.next() >> 32) * n) >> 32
    }
}

fn int_input(req: &Request, key: &str, lo: u64, hi: u64, what: &str) -> u64 {
    let Some(x) = req.f64(key) else {
        fail(&format!("'{key}' is missing"), Some(&format!("give {key} as a whole number from {lo} to {hi} ({what})")));
    };
    if !x.is_finite() || x.fract() != 0.0 || x < lo as f64 || x > hi as f64 {
        fail(&format!("'{key}' is {x}, but it must be a whole number from {lo} to {hi}"), Some(&format!("{key}: {what}")));
    }
    x as u64
}

fn main() {
    let req = Request::read();
    let k = int_input(&req, "k", 1, 31, "the word length in bases; 21 is usual for reads") as usize;
    let canonical = req.bool("canonical").unwrap_or(true);
    let circular = req.bool("circular").unwrap_or(false);
    let top_n = int_input(&req, "top_n", 0, 100, "how many of the most frequent k-mers to list") as usize;
    let min_mult = int_input(&req, "min_multiplicity", 0, 1_000_000_000, "k-mers seen fewer times are treated as sequencing errors; 0 finds the valley of the spectrum");
    let sim_genome = int_input(&req, "sim_genome_bp", 0, 5_000_000, "length of the simulated genome; 0 turns the simulator off");

    // ---- where the reads come from: exactly one source ----
    let inline: Vec<String> = match req.inputs.get("sequences") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, x)| match x.as_str() {
                Some(s) => s.to_string(),
                None => fail(&format!("sequences[{i}] is not a string"), Some("write every read as a string of bases: sequences=[\"ACGT\",\"GGCA\"]")),
            })
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(_) => fail("'sequences' is not a list of strings", Some("write sequences=[\"ACGT\",\"GGCA\"]")),
    };
    let text = req.str("sequence_text").unwrap_or("").to_string();
    let file = req.str("sequence_file").unwrap_or("").to_string();
    let given = [!inline.is_empty(), !text.trim().is_empty(), !file.trim().is_empty(), sim_genome > 0];
    let n_given = given.iter().filter(|g| **g).count();
    if n_given == 0 {
        fail(
            "no sequence was given",
            Some("give one of: sequences=[\"ACGT...\"], sequence_text (FASTA, FASTQ or one read per line), sequence_file, or sim_genome_bp > 0 for simulated reads"),
        );
    }
    if n_given > 1 {
        fail(
            "more than one sequence source was given",
            Some("keep exactly one of sequences, sequence_text, sequence_file and sim_genome_bp (set sim_genome_bp=0 to count your own sequences)"),
        );
    }

    let mut sim = Value::Null;
    let reads: Vec<Vec<u8>> = if sim_genome > 0 {
        let g = sim_genome as usize;
        let l = int_input(&req, "sim_read_bp", 1, 100_000, "read length in bases") as usize;
        let cov = req.f64("sim_coverage").unwrap_or(30.0);
        let err = req.f64("sim_error_rate").unwrap_or(0.0);
        let seed = int_input(&req, "sim_seed", 0, 4_000_000_000, "seed of the random draws");
        let both = req.bool("sim_both_strands").unwrap_or(true);
        if l > g {
            fail(&format!("sim_read_bp ({l}) is longer than sim_genome_bp ({g})"), Some("use reads no longer than the genome"));
        }
        if !cov.is_finite() || cov <= 0.0 || cov > 10_000.0 {
            fail(&format!("sim_coverage is {cov}, but it must be above 0 and at most 10000"), Some("coverage is read bases over genome bases, for example 30"));
        }
        if !err.is_finite() || !(0.0..=0.25).contains(&err) {
            fail(&format!("sim_error_rate is {err}, but it must be from 0 to 0.25"), Some("the chance that a base is read wrong, for example 0.005"));
        }
        let n_reads = ((cov * g as f64 / l as f64).round() as u64).max(1);
        if n_reads * l as u64 > MAX_BASES {
            fail(
                &format!("the simulation would make {} bases, above the limit of {MAX_BASES}", n_reads * l as u64),
                Some("lower sim_coverage or sim_genome_bp"),
            );
        }
        let mut rng = Rng(seed);
        let genome: Vec<u8> = (0..g).map(|_| rng.below(4) as u8).collect();
        let mut reads = Vec::with_capacity(n_reads as usize);
        for _ in 0..n_reads {
            let start = rng.below(g as u64) as usize;
            let mut r: Vec<u8> = (0..l).map(|j| genome[(start + j) % g]).collect();
            if both && rng.next() & 1 == 1 {
                r.reverse();
                for c in r.iter_mut() {
                    *c = 3 - *c;
                }
            }
            if err > 0.0 {
                for c in r.iter_mut() {
                    if rng.unit() < err {
                        *c = (*c + 1 + rng.below(3) as u8) % 4;
                    }
                }
            }
            reads.push(r);
        }
        // Lander and Waterman 1988: a k-mer of the genome starts in a read N (L - k + 1) / G times
        // on average, and survives with no wrong base with chance (1 - e)^k.
        let depth = if l >= k { n_reads as f64 * (l - k + 1) as f64 / g as f64 * (1.0 - err).powi(k as i32) } else { 0.0 };
        sim = json!({
            "genome_bp": g, "reads": n_reads, "read_bp": l, "coverage": n_reads as f64 * l as f64 / g as f64,
            "error_rate": err, "both_strands": both, "seed": seed,
            "expected_kmer_depth": finite_json(depth),
        });
        reads
    } else {
        let raw: Vec<String> = if !inline.is_empty() {
            inline
        } else {
            let t = if !text.trim().is_empty() {
                text
            } else {
                std::fs::read_to_string(&file).unwrap_or_else(|e| fail(&format!("cannot read sequence_file '{file}': {e}"), Some("pass a text file (FASTA, FASTQ or one read per line), for example \"@r0003/reads.fa\"")))
            };
            parse_text(&t).unwrap_or_else(|e| fail(&e, Some("the text must be FASTA ('>' headers), FASTQ ('@' headers, four lines per read) or one read per line")))
        };
        let reads: Vec<Vec<u8>> = raw.iter().enumerate().map(|(i, s)| encode(s, i)).filter(|r| !r.is_empty()).collect();
        if reads.is_empty() {
            fail("the sequences hold no bases", Some("give at least one sequence of A, C, G, T"));
        }
        reads
    };

    let total_bases: u64 = reads.iter().map(|r| r.len() as u64).sum();
    if total_bases > MAX_BASES {
        fail(&format!("{total_bases} bases is above the limit of {MAX_BASES}"), Some("count a sample of the reads, or split the input"));
    }
    let mut base_n = [0u64; 5];
    for r in &reads {
        for &c in r {
            base_n[c as usize] += 1;
        }
    }
    let acgt: u64 = base_n[..4].iter().sum();
    let longest = reads.iter().map(Vec::len).max().unwrap_or(0);
    let short = reads.iter().filter(|r| r.len() < k).count() as u64;

    // ---- count ----
    let (mut km, windows) = collect(&reads, k, circular, canonical);
    let total = km.len() as u64;
    if total == 0 {
        let hint = if longest < k {
            format!("lower k to at most {}, or give longer sequences", longest.clamp(1, 31))
        } else {
            format!("every window of {k} holds N or another ambiguous base: lower k, or give sequences with runs of at least {k} A/C/G/T")
        };
        fail(&format!("no {k}-mer could be counted: the longest sequence has {longest} bases and every window of {k} holds an ambiguous base or is too short"), Some(&hint));
    }
    km.sort_unstable();
    let mut hist: BTreeMap<u64, u64> = BTreeMap::new();
    let mut heap: BinaryHeap<Reverse<(u64, Reverse<u64>)>> = BinaryHeap::new();
    let mut i = 0;
    while i < km.len() {
        let mut j = i + 1;
        while j < km.len() && km[j] == km[i] {
            j += 1;
        }
        let c = (j - i) as u64;
        *hist.entry(c).or_insert(0) += 1;
        if top_n > 0 {
            heap.push(Reverse((c, Reverse(km[i]))));
            if heap.len() > top_n {
                heap.pop();
            }
        }
        i = j;
    }
    drop(km);
    let distinct: u64 = hist.values().sum();
    let unique = hist.get(&1).copied().unwrap_or(0);
    let max_mult = hist.keys().next_back().copied().unwrap_or(0);
    let n = total as f64;

    // Shannon entropy of the k-mer distribution: H = -sum p log2 p = log2 N - (1/N) sum c log2 c.
    let clog: f64 = hist.iter().map(|(&m, &h)| h as f64 * m as f64 * (m as f64).log2()).sum();
    let entropy = (n.log2() - clog / n).max(0.0);
    let poss_k = possible(k, canonical);
    let h_max = (poss_k as f64).min(n).log2();
    let entropy_rel = if h_max > 0.0 { finite_json(entropy / h_max) } else { Value::Null };

    let mut warnings: Vec<String> = vec![];
    if total < windows {
        warnings.push(format!("{} of {windows} windows hold an ambiguous base (N or another IUPAC code) and were not counted", windows - total));
    }
    if short > 0 {
        warnings.push(format!("{short} of {} sequences are shorter than k = {k} and give no k-mer", reads.len()));
    }

    // ---- linguistic complexity over word lengths 1..k ----
    let vmax_k = poss_k.min(total);
    let usage_k = distinct as f64 / vmax_k as f64;
    let mut lc = Value::Null;
    let mut lc_rows: Vec<(usize, u64, u64, u64)> = vec![];
    if total_bases <= LC_MAX_BASES {
        let (mut sum_d, mut sum_max) = (0u64, 0u64);
        for w in 1..=k {
            let (d, valid) = if w == k {
                (distinct, total)
            } else {
                let (mut v, _) = collect(&reads, w, circular, canonical);
                let valid = v.len() as u64;
                v.sort_unstable();
                v.dedup();
                (v.len() as u64, valid)
            };
            let vmax = possible(w, canonical).min(valid);
            sum_d += d;
            sum_max += vmax;
            lc_rows.push((w, d, vmax, valid));
        }
        if sum_max > 0 {
            lc = finite_json(sum_d as f64 / sum_max as f64);
        }
    } else {
        warnings.push(format!("linguistic complexity is skipped above {LC_MAX_BASES} bases (it needs one counting pass per word length); vocabulary_usage is still given"));
    }

    // ---- genome size from the spectrum peak ----
    let h = |m: u64| hist.get(&m).copied().unwrap_or(0);
    let occ_from = |m: u64| -> u64 { hist.range(m..).map(|(a, b)| a * b).sum() };
    let mut cutoff = 1u64;
    if min_mult > 0 {
        cutoff = min_mult;
    } else {
        // The error valley: the first multiplicity after which the spectrum rises again. It is
        // kept only if the k-mers at or above it hold at least half of all occurrences;
        // otherwise the rise is a repeat tail of a single-copy sequence, not a coverage peak.
        if let Some(q) = hist.keys().copied().find(|&q| q >= 2 && h(q) > h(q - 1)) {
            if 2 * occ_from(q - 1) >= total {
                cutoff = q - 1;
            }
        }
    }
    let solid_occ = occ_from(cutoff);
    let solid_distinct: u64 = hist.range(cutoff..).map(|(_, b)| *b).sum();
    let mut peak = 0u64;
    let mut peak_h = 0u64;
    for (&m, &c) in hist.range(cutoff..) {
        if c > peak_h {
            peak = m;
            peak_h = c;
        }
    }
    let genome = if peak > 0 { finite_json(solid_occ as f64 / peak as f64) } else { Value::Null };
    if peak == 0 {
        warnings.push(format!("no k-mer occurs {cutoff} times or more, so there is no peak and no genome-size estimate; lower min_multiplicity"));
    } else if peak == 1 && reads.len() > 1 {
        warnings.push("the spectrum peaks at multiplicity 1: there is no coverage peak, so the genome-size estimate is only the number of k-mers counted (coverage too low, or the input is not a read set)".to_string());
    }

    // ---- the most frequent k-mers, against a base-composition (order-0) model ----
    let f: Vec<f64> = (0..4).map(|b| if acgt > 0 { base_n[b] as f64 / acgt as f64 } else { 0.0 }).collect();
    let mut top: Vec<(u64, u64)> = heap.into_iter().map(|Reverse((c, Reverse(v)))| (c, v)).collect();
    top.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut top_rows = vec![];
    let mut top_csv = String::from("rank,kmer,count,fraction,expected_count,obs_over_exp\n");
    for (rank, &(c, v)) in top.iter().enumerate() {
        let (mut p_f, mut p_r) = (1.0f64, 1.0f64);
        for j in 0..k {
            let b = ((v >> (2 * j)) & 3) as usize;
            p_f *= f[b];
            p_r *= f[3 - b];
        }
        let p = if canonical && revcomp_code(v, k) != v { p_f + p_r } else { p_f };
        let expected = n * p;
        let ratio = if expected > 0.0 { c as f64 / expected } else { f64::NAN };
        let name = kmer_text(v, k);
        let _ = writeln!(top_csv, "{},{name},{c},{},{},{}", rank + 1, c as f64 / n, expected, if ratio.is_finite() { ratio.to_string() } else { String::new() });
        top_rows.push(json!({
            "name": name, "kmer": name, "count": c, "fraction": finite_json(c as f64 / n),
            "expected_count": finite_json(expected), "obs_over_exp": finite_json(ratio),
        }));
    }

    // ---- files ----
    let mut csv = String::from("multiplicity,distinct_kmers,occurrences\n");
    for (&m, &c) in &hist {
        let _ = writeln!(csv, "{m},{c},{}", m * c);
    }
    if let Err(e) = std::fs::write(out("spectrum.csv"), csv) {
        fail(&format!("cannot write out/spectrum.csv: {e}"), None);
    }
    if top_n > 0 {
        if let Err(e) = std::fs::write(out("top_kmers.csv"), top_csv) {
            fail(&format!("cannot write out/top_kmers.csv: {e}"), None);
        }
    }
    if !lc_rows.is_empty() {
        let mut s = String::from("word_length,distinct_words,possible_words,windows\n");
        for (w, d, vmax, valid) in &lc_rows {
            let _ = writeln!(s, "{w},{d},{vmax},{valid}");
        }
        if let Err(e) = std::fs::write(out("complexity.csv"), s) {
            fail(&format!("cannot write out/complexity.csv: {e}"), None);
        }
    }

    let spectrum: Vec<Value> = hist.iter().take(SPECTRUM_ROWS).map(|(&m, &c)| json!({"multiplicity": m, "distinct_kmers": c, "occurrences": m * c})).collect();
    if hist.len() > SPECTRUM_ROWS {
        warnings.push(format!("the spectrum reading holds the first {SPECTRUM_ROWS} of {} multiplicities; out/spectrum.csv has all of them", hist.len()));
    }

    done(json!({
        "k": k,
        "canonical": canonical,
        "circular": circular,
        "sequences": reads.len(),
        "total_bases": total_bases,
        "gc_fraction": if acgt > 0 { finite_json((base_n[1] + base_n[2]) as f64 / acgt as f64) } else { Value::Null },
        "windows": windows,
        "total_kmers": total,
        "skipped_kmers": windows - total,
        "short_sequences": short,
        "possible_kmers": poss_k,
        "distinct_kmers": distinct,
        "unique_kmers": unique,
        "unique_fraction": finite_json(unique as f64 / distinct as f64),
        "max_multiplicity": max_mult,
        "mean_multiplicity": finite_json(n / distinct as f64),
        "entropy_bits": finite_json(entropy),
        "entropy_relative": entropy_rel,
        "vocabulary_usage": finite_json(usage_k),
        "linguistic_complexity": lc,
        "error_cutoff_multiplicity": cutoff,
        "error_kmers": distinct - solid_distinct,
        "distinct_solid_kmers": solid_distinct,
        "solid_kmer_occurrences": solid_occ,
        "peak_multiplicity": if peak > 0 { json!(peak) } else { Value::Null },
        "peak_distinct_kmers": peak_h,
        "coverage_peak_found": peak >= 2,
        "genome_size_estimate_bp": genome,
        "top_kmers": top_rows,
        "spectrum": spectrum,
        "simulation": sim,
        "warnings": warnings,
    }));
}
