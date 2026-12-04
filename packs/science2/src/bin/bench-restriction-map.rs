#![forbid(unsafe_code)]
//! Restriction digest of a DNA sequence, linear or circular.
//!
//! Sites are written in REBASE notation: IUPAC letters, `^` for the top-strand cut, `_` for the
//! bottom-strand cut (both counted in top-strand bases from the start of the site), or a trailing
//! `(a/b)` for enzymes that cut outside their site (a, b bases after the end of the site, top and
//! bottom strand). A palindromic site with only `^` cuts the bottom strand symmetrically.
//!
//! Positions are "cuts after base p" (1-based) on the top strand. The overhang is the bottom cut
//! minus the top cut: positive is a 5' overhang, negative a 3' overhang, zero blunt. Fragment
//! sizes are measured between top-strand cuts, so they always sum to the sequence length.
//! Both strands are scanned; a cut found from both strands (a palindromic site) is counted once.

use bench_protocol::{Request, done, fail, out};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Recognition sites of common commercial enzymes (REBASE notation; public textbook facts).
const BUILTIN: &[(&str, &str)] = &[
    ("AatII", "GACGT^C"),
    ("AgeI", "A^CCGGT"),
    ("AluI", "AG^CT"),
    ("ApaI", "GGGCC^C"),
    ("AscI", "GG^CGCGCC"),
    ("AvaI", "C^YCGRG"),
    ("AvrII", "C^CTAGG"),
    ("BamHI", "G^GATCC"),
    ("BbsI", "GAAGAC(2/6)"),
    ("BglII", "A^GATCT"),
    ("BsaI", "GGTCTC(1/5)"),
    ("BsiWI", "C^GTACG"),
    ("BsmBI", "CGTCTC(1/5)"),
    ("BsrGI", "T^GTACA"),
    ("BstBI", "TT^CGAA"),
    ("ClaI", "AT^CGAT"),
    ("CviQI", "G^TAC"),
    ("DpnII", "^GATC"),
    ("DraI", "TTT^AAA"),
    ("EcoRI", "G^AATTC"),
    ("EcoRV", "GAT^ATC"),
    ("FseI", "GGCCGG^CC"),
    ("HaeIII", "GG^CC"),
    ("HhaI", "GCG^C"),
    ("HincII", "GTY^RAC"),
    ("HindIII", "A^AGCTT"),
    ("HinfI", "G^ANTC"),
    ("HpaI", "GTT^AAC"),
    ("HpaII", "C^CGG"),
    ("KpnI", "GGTAC^C"),
    ("MboI", "^GATC"),
    ("MfeI", "C^AATTG"),
    ("MluI", "A^CGCGT"),
    ("MseI", "T^TAA"),
    ("MspI", "C^CGG"),
    ("NcoI", "C^CATGG"),
    ("NdeI", "CA^TATG"),
    ("NheI", "G^CTAGC"),
    ("NlaIII", "CATG^"),
    ("NotI", "GC^GGCCGC"),
    ("NruI", "TCG^CGA"),
    ("NsiI", "ATGCA^T"),
    ("PacI", "TTAAT^TAA"),
    ("PciI", "A^CATGT"),
    ("PmeI", "GTTT^AAAC"),
    ("PstI", "CTGCA^G"),
    ("PvuI", "CGAT^CG"),
    ("PvuII", "CAG^CTG"),
    ("SacI", "GAGCT^C"),
    ("SacII", "CCGC^GG"),
    ("SalI", "G^TCGAC"),
    ("SapI", "GCTCTTC(1/4)"),
    ("Sau3AI", "^GATC"),
    ("ScaI", "AGT^ACT"),
    ("SfiI", "GGCCNNNN^NGGCC"),
    ("SmaI", "CCC^GGG"),
    ("SpeI", "A^CTAGT"),
    ("SphI", "GCATG^C"),
    ("SspI", "AAT^ATT"),
    ("StuI", "AGG^CCT"),
    ("StyI", "C^CWWGG"),
    ("SwaI", "ATTT^AAAT"),
    ("TaqI", "T^CGA"),
    ("XbaI", "T^CTAGA"),
    ("XhoI", "C^TCGAG"),
    ("XmaI", "C^CCGGG"),
];

const MAX_LEN: usize = 5_000_000;
const MAX_ROWS: usize = 2000;

/// IUPAC nucleotide code as a 4-bit mask: A=1, C=2, G=4, T=8.
fn mask(c: char) -> Option<u8> {
    Some(match c {
        'A' => 1,
        'C' => 2,
        'G' => 4,
        'T' | 'U' => 8,
        'R' => 1 | 4,
        'Y' => 2 | 8,
        'S' => 2 | 4,
        'W' => 1 | 8,
        'K' => 4 | 8,
        'M' => 1 | 2,
        'B' => 2 | 4 | 8,
        'D' => 1 | 4 | 8,
        'H' => 1 | 2 | 8,
        'V' => 1 | 2 | 4,
        'N' => 15,
        _ => return None,
    })
}

fn comp(m: u8) -> u8 {
    ((m & 1) << 3) | ((m & 8) >> 3) | ((m & 2) << 1) | ((m & 4) >> 1)
}

fn revcomp(s: &[u8]) -> Vec<u8> {
    s.iter().rev().map(|&m| comp(m)).collect()
}

struct Enzyme {
    name: String,
    site_text: String,
    site: Vec<u8>,
    /// Top- and bottom-strand cut, in top-strand bases from the first base of the site.
    ct: i64,
    cb: i64,
    palindromic: bool,
}

impl Enzyme {
    fn overhang_nt(&self) -> i64 {
        self.cb - self.ct
    }
    fn overhang_type(&self) -> &'static str {
        match self.overhang_nt() {
            d if d > 0 => "5'",
            d if d < 0 => "3'",
            _ => "blunt",
        }
    }
}

fn parse_site(name: &str, text: &str) -> Result<Enzyme, (String, String)> {
    let hint_fmt = "write the site in IUPAC letters with ^ at the top-strand cut, e.g. G^AATTC; add _ at the bottom-strand cut for a non-palindromic site (GAGTCNNNN^N_), or write GGTCTC(1/5) for a cut outside the site";
    let s = text.trim().to_ascii_uppercase();
    let (body, ab) = match s.find('(') {
        Some(k) => {
            let tail = &s[k..];
            let inner = tail.strip_prefix('(').and_then(|t| t.strip_suffix(')')).ok_or_else(|| (format!("enzyme {name}: site '{text}' has a malformed (a/b) cut"), hint_fmt.to_string()))?;
            let parts: Vec<&str> = inner.split('/').collect();
            let parsed: Vec<Option<i64>> = parts.iter().map(|p| p.trim().parse::<i64>().ok()).collect();
            match parsed.as_slice() {
                [Some(a), Some(b)] if a.abs() <= 100 && b.abs() <= 100 => (s[..k].to_string(), Some((*a, *b))),
                _ => return Err((format!("enzyme {name}: site '{text}' needs two whole numbers within ±100 in (a/b)"), hint_fmt.to_string())),
            }
        }
        None => (s.clone(), None),
    };
    let mut site = vec![];
    let (mut top, mut bot) = (None, None);
    for c in body.chars() {
        match c {
            '^' if top.is_none() => top = Some(site.len() as i64),
            '_' if bot.is_none() => bot = Some(site.len() as i64),
            '^' | '_' => return Err((format!("enzyme {name}: site '{text}' marks a cut twice"), hint_fmt.to_string())),
            c if c.is_whitespace() => {}
            c => match mask(c) {
                Some(m) => site.push(m),
                None => return Err((format!("enzyme {name}: site '{text}' has '{c}', which is not an IUPAC nucleotide code"), "use A C G T and the degenerate codes R Y S W K M B D H V N".into())),
            },
        }
    }
    let n = site.len() as i64;
    if n == 0 || n > 40 {
        return Err((format!("enzyme {name}: site '{text}' has {n} bases; a recognition site has 1 to 40"), hint_fmt.to_string()));
    }
    let palindromic = revcomp(&site) == site;
    let (ct, cb) = match (ab, top, bot) {
        (Some((a, b)), None, None) => (n + a, n + b),
        (Some(_), _, _) => return Err((format!("enzyme {name}: site '{text}' gives the cut twice, with ^/_ and with (a/b)"), "use one of the two notations".into())),
        (None, Some(t), Some(b)) => (t, b),
        (None, Some(t), None) if palindromic => (t, n - t),
        (None, Some(_), None) => return Err((format!("enzyme {name}: site '{text}' is not palindromic, so ^ alone does not say where the bottom strand is cut"), "mark the bottom-strand cut with _ (e.g. GAGTCNNNN^N_) or write the cut as SITE(a/b)".into())),
        (None, None, _) => return Err((format!("enzyme {name}: site '{text}' does not mark the top-strand cut"), hint_fmt.to_string())),
    };
    Ok(Enzyme { name: name.to_string(), site_text: text.trim().to_string(), site, ct, cb, palindromic })
}

struct Cut {
    enzyme: usize,
    site_start: usize,
    strand: &'static str,
    /// Cut positions as "after base p", 1..L-1 (linear) or 1..=L (circular).
    top: i64,
    bot: i64,
    overhang_seq: String,
}

fn scan(e: &Enzyme, ei: usize, seq: &[u8], letters: &[u8], circular: bool, off_end: &mut usize) -> Vec<Cut> {
    let l = seq.len();
    let n = e.site.len();
    let mut cuts = vec![];
    let mut seen = BTreeSet::new();
    if n > l {
        return cuts;
    }
    let rc = revcomp(&e.site);
    let mut pats: Vec<(&[u8], bool)> = vec![(&e.site, false)];
    if !e.palindromic {
        pats.push((&rc, true));
    }
    let last = if circular { l } else { l - n + 1 };
    let li = l as i64;
    for i in 0..last {
        for &(pat, rev) in &pats {
            // A degenerate base in the sequence matches only where the site allows all of it.
            if !(0..n).all(|j| seq[(i + j) % l] & !pat[j] & 15 == 0) {
                continue;
            }
            let ii = i as i64;
            let (t_raw, b_raw) = if rev { (ii + n as i64 - e.cb, ii + n as i64 - e.ct) } else { (ii + e.ct, ii + e.cb) };
            let (top, bot) = if circular {
                let t = t_raw.rem_euclid(li);
                let b = b_raw.rem_euclid(li);
                (if t == 0 { li } else { t }, if b == 0 { li } else { b })
            } else {
                if t_raw <= 0 || t_raw >= li || b_raw <= 0 || b_raw >= li {
                    *off_end += 1;
                    continue;
                }
                (t_raw, b_raw)
            };
            if !seen.insert((top, bot)) {
                continue;
            }
            let (lo, hi) = (t_raw.min(b_raw), t_raw.max(b_raw));
            let overhang_seq: String = (lo..hi).map(|k| letters[k.rem_euclid(li) as usize] as char).collect();
            let strand = if e.palindromic { "both" } else if rev { "-" } else { "+" };
            cuts.push(Cut { enzyme: ei, site_start: i + 1, strand, top, bot, overhang_seq });
        }
    }
    cuts.sort_by_key(|c| (c.top, c.bot));
    cuts
}

/// Fragments between sorted, distinct top-strand cuts: (start, end, size), 1-based inclusive.
fn fragments(tops: &[i64], l: i64, circular: bool) -> Vec<(i64, i64, i64)> {
    let mut f = vec![];
    if circular {
        if tops.is_empty() {
            return vec![(1, l, l)];
        }
        for w in tops.windows(2) {
            f.push((w[0] + 1, w[1], w[1] - w[0]));
        }
        let (first, last) = (tops[0], tops[tops.len() - 1]);
        f.push((last % l + 1, first, l - last + first));
    } else {
        let mut prev = 0;
        for &p in tops {
            f.push((prev + 1, p, p - prev));
            prev = p;
        }
        f.push((prev + 1, l, l - prev));
    }
    f
}

fn ints(v: &[i64]) -> Value {
    json!(v)
}

fn main() {
    let req = Request::read();

    // Sequence: inline or a staged file; FASTA headers, whitespace and numbers are ignored.
    let raw = match bench_science::read_text_or_file(&req, "sequence", "sequence_file") {
        Ok(t) => t,
        Err(e) => fail(&e, Some("write the DNA as sequence='\"GAATTC...\"' or pass a FASTA file as sequence_file")),
    };
    // A GenBank record: only the lines between ORIGIN and // are sequence.
    let genbank = raw.lines().any(|x| x.starts_with("LOCUS")) && raw.lines().any(|x| x.starts_with("ORIGIN"));
    let mut in_origin = !genbank;
    let mut letters = vec![];
    let mut records = 0;
    for (ln, line) in raw.lines().enumerate() {
        if genbank {
            if line.starts_with("ORIGIN") {
                if !letters.is_empty() {
                    fail(&format!("sequence line {} starts a second GenBank record; joining records would invent sites at the joins", ln + 1), Some("digest one record at a time: pass a single sequence"));
                }
                in_origin = true;
                continue;
            }
            if line.starts_with("//") {
                in_origin = false;
            }
            if !in_origin {
                continue;
            }
        }
        if line.trim_start().starts_with('>') {
            records += 1;
            if records > 1 {
                fail(&format!("sequence line {} starts a second FASTA record; joining records would invent sites at the joins", ln + 1), Some("digest one record at a time: pass a single sequence"));
            }
            continue;
        }
        if line.trim_start().starts_with(';') {
            continue;
        }
        for c in line.chars() {
            if c.is_whitespace() || c.is_ascii_digit() || c == '-' || c == '.' {
                continue;
            }
            let u = c.to_ascii_uppercase();
            if mask(u).is_none() {
                fail(&format!("sequence line {} has '{c}', which is not a DNA letter", ln + 1), Some("use A C G T (U is read as T) and the IUPAC codes R Y S W K M B D H V N; protein sequences cannot be digested"));
            }
            letters.push(if u == 'U' { b'T' } else { u as u8 });
        }
    }
    let l = letters.len();
    if l == 0 {
        fail("the sequence is empty", Some("write the DNA as sequence='\"GAATTC...\"' or pass a FASTA file as sequence_file"));
    }
    if l > MAX_LEN {
        fail(&format!("the sequence has {l} bases; this instrument digests at most {MAX_LEN}"), Some("digest one region or one chromosome segment at a time"));
    }
    let seq: Vec<u8> = letters.iter().map(|&c| mask(c as char).unwrap_or(15)).collect();
    let ambiguous = seq.iter().filter(|&&m| m.count_ones() != 1).count();

    let topo_hint = "write topology='\"linear\"' or topology='\"circular\"'";
    let circular = match req.inputs.get("topology") {
        None | Some(Value::Null) => false,
        Some(Value::String(t)) => match t.trim().to_ascii_lowercase().as_str() {
            "linear" => false,
            "circular" => true,
            other => fail(&format!("topology '{other}' is not known"), Some(topo_hint)),
        },
        Some(other) => fail(&format!("topology must be a word, not {other}"), Some(topo_hint)),
    };
    let resolution = match req.inputs.get("resolution_pct") {
        None | Some(Value::Null) => 5.0,
        Some(v) => match v.as_f64() {
            Some(x) => x,
            None => fail(&format!("resolution_pct must be a number, not {v}"), Some("write resolution_pct=5 (a 1 % agarose gel separates bands about 5 % apart)")),
        },
    };
    if !resolution.is_finite() || !(0.0..=50.0).contains(&resolution) {
        fail(&format!("resolution_pct {resolution} is outside 0 to 50 %"), Some("write resolution_pct=5 (a 1 % agarose gel separates bands about 5 % apart)"));
    }

    // Enzymes: built-in names, "all", and custom "Name=SITE" entries.
    let mut enz: Vec<Enzyme> = vec![];
    let push = |e: Enzyme, enz: &mut Vec<Enzyme>| {
        if !enz.iter().any(|x| x.name.eq_ignore_ascii_case(&e.name)) {
            enz.push(e);
        }
    };
    let names: Vec<Value> = match req.inputs.get("enzymes") {
        None | Some(Value::Null) => vec![json!("EcoRI"), json!("BamHI"), json!("HindIII")],
        Some(Value::Array(a)) => a.clone(),
        Some(Value::String(s)) => s.split(',').map(|x| json!(x.trim())).collect(),
        Some(_) => fail("enzymes must be a list of names", Some("write enzymes='[\"EcoRI\",\"BamHI\"]' or enzymes='[\"all\"]'")),
    };
    for v in &names {
        let Some(name) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            fail("every entry of enzymes must be an enzyme name", Some("write enzymes='[\"EcoRI\",\"BamHI\"]'"));
        };
        if name.eq_ignore_ascii_case("all") {
            for (n, s) in BUILTIN {
                push(parse_site(n, s).unwrap_or_else(|(e, h)| fail(&e, Some(&h))), &mut enz);
            }
            continue;
        }
        match BUILTIN.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some((n, s)) => push(parse_site(n, s).unwrap_or_else(|(e, h)| fail(&e, Some(&h))), &mut enz),
            None => {
                let known: Vec<&str> = BUILTIN.iter().map(|(n, _)| *n).collect();
                fail(&format!("enzyme '{name}' is not built in"), Some(&format!("give its site in custom_sites as \"{name}=G^AATTC\", or use one of: {}", known.join(", "))));
            }
        }
    }
    let customs: Vec<Value> = match req.inputs.get("custom_sites") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.clone(),
        Some(_) => fail("custom_sites must be a list of \"Name=SITE\" strings", Some("write custom_sites='[\"MyEnz=GG^CC\",\"BsaI=GGTCTC(1/5)\"]'")),
    };
    for v in &customs {
        let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            fail("every entry of custom_sites must be a \"Name=SITE\" string", Some("write custom_sites='[\"MyEnz=GG^CC\"]'"));
        };
        let (name, site) = match s.split_once('=') {
            Some((n, st)) if !n.trim().is_empty() => (n.trim().to_string(), st.to_string()),
            _ => (s.to_string(), s.to_string()),
        };
        if enz.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
            fail(&format!("custom site '{name}' has the name of an enzyme already listed"), Some("give the custom site another name, or drop the enzyme from enzymes"));
        }
        push(parse_site(&name, &site).unwrap_or_else(|(e, h)| fail(&e, Some(&h))), &mut enz);
    }
    if enz.is_empty() {
        fail("no enzymes were given", Some("write enzymes='[\"EcoRI\",\"BamHI\"]' or custom_sites='[\"MyEnz=G^AATTC\"]'"));
    }

    // Scan.
    let li = l as i64;
    let mut notes: Vec<String> = vec![];
    let mut all_cuts: Vec<Cut> = vec![];
    let mut per_enzyme: Vec<Vec<usize>> = vec![];
    for (ei, e) in enz.iter().enumerate() {
        let mut off = 0;
        if e.site.len() > l {
            notes.push(format!("{}: the site is longer than the sequence", e.name));
        }
        let cuts = scan(e, ei, &seq, &letters, circular, &mut off);
        if off > 0 {
            notes.push(format!("{}: {off} site(s) cut beyond the end of the linear sequence; not counted", e.name));
        }
        let start = all_cuts.len();
        all_cuts.extend(cuts);
        per_enzyme.push((start..all_cuts.len()).collect());
    }
    if ambiguous > 0 {
        notes.push(format!("{ambiguous} ambiguous base(s) in the sequence; a site is matched there only if every expansion fits"));
    }
    if circular && all_cuts.is_empty() {
        notes.push("an uncut circle runs as supercoiled and nicked forms, not at its length".into());
    }

    // Per enzyme.
    let mut enz_out = Map::new();
    let mut single = vec![];
    let mut non = vec![];
    for (ei, e) in enz.iter().enumerate() {
        let idx = &per_enzyme[ei];
        let tops: Vec<i64> = idx.iter().map(|&k| all_cuts[k].top).collect();
        let bots: Vec<i64> = idx.iter().map(|&k| all_cuts[k].bot).collect();
        let distinct: Vec<i64> = tops.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
        let mut sizes: Vec<i64> = fragments(&distinct, li, circular).iter().map(|f| f.2).collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        match idx.len() {
            0 => non.push(e.name.clone()),
            1 => single.push(e.name.clone()),
            _ => {}
        }
        enz_out.insert(
            e.name.clone(),
            json!({
                "site": e.site_text,
                "palindromic": e.palindromic,
                "overhang_type": e.overhang_type(),
                "overhang_nt": e.overhang_nt().abs(),
                "n_cuts": idx.len(),
                "cuts_top_after_bp": ints(&tops[..tops.len().min(MAX_ROWS)]),
                "cuts_bottom_after_bp": ints(&bots[..bots.len().min(MAX_ROWS)]),
                "fragments_bp": ints(&sizes[..sizes.len().min(MAX_ROWS)]),
            }),
        );
    }

    // Combined digest.
    let mut at: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for c in &all_cuts {
        let v = at.entry(c.top).or_default();
        if !v.contains(&enz[c.enzyme].name) {
            v.push(enz[c.enzyme].name.clone());
        }
    }
    let tops: Vec<i64> = at.keys().copied().collect();
    let frags = fragments(&tops, li, circular);
    let end_name = |p: i64| -> String {
        let key = if circular && p == 0 { li } else { p };
        at.get(&key).map(|v| v.join("/")).unwrap_or_else(|| if circular { "uncut".into() } else { "sequence end".into() })
    };
    let mut frag_rows = vec![];
    let mut csv = String::from("fragment,start_bp,end_bp,size_bp,left_end,right_end\n");
    for (k, &(s, e, size)) in frags.iter().enumerate() {
        let left = if !circular && s == 1 { "sequence end".to_string() } else { end_name(s - 1) };
        let right = if !circular && e == li { "sequence end".to_string() } else { end_name(e) };
        let _ = writeln!(csv, "F{},{s},{e},{size},{left},{right}", k + 1);
        if k < MAX_ROWS {
            frag_rows.push(json!({"name": format!("F{}", k + 1), "start_bp": s, "end_bp": e, "size_bp": size, "left_end": left, "right_end": right}));
        }
    }
    let _ = std::fs::write(out("fragments.csv"), csv);

    let in_order: Vec<i64> = frags.iter().map(|f| f.2).collect();
    let mut sizes = in_order.clone();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let sum: i64 = sizes.iter().sum();

    // Gel-like bands: fragments within resolution_pct of a band's largest run together.
    let mut bands: Vec<Vec<i64>> = vec![];
    for &s in &sizes {
        match bands.last_mut() {
            Some(b) if (b[0] - s) as f64 <= resolution / 100.0 * b[0] as f64 => b.push(s),
            _ => bands.push(vec![s]),
        }
    }
    let mut warnings = vec![];
    let mut gel_rows = vec![];
    let mut gcsv = String::from("band,size_bp,smallest_bp,fragments,mass_fraction,log10_size\n");
    for (k, b) in bands.iter().enumerate() {
        let mass: i64 = b.iter().sum();
        let frac = mass as f64 / li as f64;
        let _ = writeln!(gcsv, "{},{},{},{},{:.6},{:.6}", k + 1, b[0], b[b.len() - 1], b.len(), frac, (b[0] as f64).log10());
        if b.len() > 1 {
            warnings.push(format!("{} fragments run as one band near {} bp ({})", b.len(), b[0], b.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")));
        }
        if k < MAX_ROWS {
            gel_rows.push(json!({"name": format!("band {}", k + 1), "size_bp": b[0], "smallest_bp": b[b.len() - 1], "fragments": b.len(), "mass_fraction": bench_science::round_n(frac, 6)}));
        }
    }
    let _ = std::fs::write(out("gel.csv"), gcsv);

    let mut cut_rows = vec![];
    let mut ccsv = String::from("enzyme,site_start_bp,strand,cut_top_after_bp,cut_bottom_after_bp,overhang_type,overhang\n");
    let mut order: Vec<usize> = (0..all_cuts.len()).collect();
    order.sort_by_key(|&k| (all_cuts[k].top, all_cuts[k].enzyme));
    for (r, &k) in order.iter().enumerate() {
        let c = &all_cuts[k];
        let e = &enz[c.enzyme];
        let _ = writeln!(ccsv, "{},{},{},{},{},{},{}", e.name, c.site_start, c.strand, c.top, c.bot, e.overhang_type(), c.overhang_seq);
        if r < MAX_ROWS {
            cut_rows.push(json!({"name": e.name, "site_start_bp": c.site_start, "strand": c.strand, "cut_top_after_bp": c.top, "cut_bottom_after_bp": c.bot, "overhang_type": e.overhang_type(), "overhang": c.overhang_seq}));
        }
    }
    let _ = std::fs::write(out("cuts.csv"), ccsv);
    if all_cuts.len() > MAX_ROWS || frags.len() > MAX_ROWS {
        notes.push(format!("tables in the readings stop at {MAX_ROWS} rows; out/cuts.csv and out/fragments.csv hold all of them"));
    }

    let gc = letters.iter().filter(|&&c| c == b'G' || c == b'C').count() as f64 / l as f64 * 100.0;
    done(json!({
        "length_bp": l,
        "topology": if circular { "circular" } else { "linear" },
        "gc_percent": bench_science::round_n(gc, 4),
        "n_enzymes": enz.len(),
        "n_cuts": tops.len(),
        "n_fragments": if circular && tops.is_empty() { 0 } else { frags.len() },
        "fragments_bp": ints(&sizes[..sizes.len().min(MAX_ROWS)]),
        "fragments_in_order_bp": ints(&in_order[..in_order.len().min(MAX_ROWS)]),
        "sum_fragments_bp": sum,
        "largest_fragment_bp": sizes.first().copied(),
        "smallest_fragment_bp": sizes.last().copied(),
        "n_bands": bands.len(),
        "all_bands_resolved": bands.iter().all(|b| b.len() == 1),
        "single_cutters": single,
        "non_cutters": non,
        "enzymes": enz_out,
        "cuts": cut_rows,
        "fragments": frag_rows,
        "gel": gel_rows,
        "warnings": warnings,
        "notes": notes,
    }));
}
