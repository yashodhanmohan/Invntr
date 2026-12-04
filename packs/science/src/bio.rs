//! Biological sequence tables: standard genetic code, BLOSUM62, Grantham distances,
//! amino acid properties, and reverse complement.

pub fn clean_seq(s: &str) -> String {
    s.lines()
        .filter(|l| !l.trim_start().starts_with('>'))
        .flat_map(|l| l.chars())
        .filter(|c| c.is_ascii_alphabetic() || *c == '*')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn revcomp(dna: &str) -> String {
    dna.chars()
        .rev()
        .map(|c| match c.to_ascii_uppercase() {
            'A' => 'T',
            'T' | 'U' => 'A',
            'C' => 'G',
            'G' => 'C',
            other => other,
        })
        .collect()
}

pub fn translate_codon(codon: &str) -> char {
    match codon.to_ascii_uppercase().replace('U', "T").as_str() {
        "TTT" | "TTC" => 'F',
        "TTA" | "TTG" | "CTT" | "CTC" | "CTA" | "CTG" => 'L',
        "ATT" | "ATC" | "ATA" => 'I',
        "ATG" => 'M',
        "GTT" | "GTC" | "GTA" | "GTG" => 'V',
        "TCT" | "TCC" | "TCA" | "TCG" | "AGT" | "AGC" => 'S',
        "CCT" | "CCC" | "CCA" | "CCG" => 'P',
        "ACT" | "ACC" | "ACA" | "ACG" => 'T',
        "GCT" | "GCC" | "GCA" | "GCG" => 'A',
        "TAT" | "TAC" => 'Y',
        "TAA" | "TAG" | "TGA" => '*',
        "CAT" | "CAC" => 'H',
        "CAA" | "CAG" => 'Q',
        "AAT" | "AAC" => 'N',
        "AAA" | "AAG" => 'K',
        "GAT" | "GAC" => 'D',
        "GAA" | "GAG" => 'E',
        "TGT" | "TGC" => 'C',
        "TGG" => 'W',
        "CGT" | "CGC" | "CGA" | "CGG" | "AGA" | "AGG" => 'R',
        "GGT" | "GGC" | "GGA" | "GGG" => 'G',
        _ => 'X',
    }
}

pub fn aa1_to_3(aa: char) -> &'static str {
    match aa.to_ascii_uppercase() {
        'A' => "Ala",
        'R' => "Arg",
        'N' => "Asn",
        'D' => "Asp",
        'C' => "Cys",
        'Q' => "Gln",
        'E' => "Glu",
        'G' => "Gly",
        'H' => "His",
        'I' => "Ile",
        'L' => "Leu",
        'K' => "Lys",
        'M' => "Met",
        'F' => "Phe",
        'P' => "Pro",
        'S' => "Ser",
        'T' => "Thr",
        'W' => "Trp",
        'Y' => "Tyr",
        'V' => "Val",
        '*' => "Ter",
        _ => "Xaa",
    }
}

const BLOSUM62_ALPHABET: &[u8; 20] = b"ARNDCQEGHILKMFPSTWYV";

#[rustfmt::skip]
const BLOSUM62: [[i32; 20]; 20] = [
    [ 4,-1,-2,-2, 0,-1,-1, 0,-2,-1,-1,-1,-1,-2,-1, 1, 0,-3,-2, 0], // A
    [-1, 5, 0,-2,-3, 1, 0,-2, 0,-3,-2, 2,-1,-3,-2,-1,-1,-3,-2,-3], // R
    [-2, 0, 6, 1,-3, 0, 0, 0, 1,-3,-3, 0,-2,-3,-2, 1, 0,-4,-2,-3], // N
    [-2,-2, 1, 6,-3, 0, 2,-1,-1,-3,-4,-1,-3,-3,-1, 0,-1,-4,-3,-3], // D
    [ 0,-3,-3,-3, 9,-3,-4,-3,-3,-1,-1,-3,-1,-2,-3,-1,-1,-2,-2,-1], // C
    [-1, 1, 0, 0,-3, 5, 2,-2, 0,-3,-2, 1, 0,-3,-1, 0,-1,-2,-1,-2], // Q
    [-1, 0, 0, 2,-4, 2, 5,-2, 0,-3,-3, 1,-2,-3,-1, 0,-1,-3,-2,-2], // E
    [ 0,-2, 0,-1,-3,-2,-2, 6,-2,-4,-4,-2,-3,-3,-2, 0,-2,-2,-3,-3], // G
    [-2, 0, 1,-1,-3, 0, 0,-2, 8,-3,-3,-1,-2,-1,-2,-1,-2,-2, 2,-3], // H
    [-1,-3,-3,-3,-1,-3,-3,-4,-3, 4, 2,-3, 1, 0,-3,-2,-1,-3,-1, 3], // I
    [-1,-2,-3,-4,-1,-2,-3,-4,-3, 2, 4,-2, 2, 0,-3,-2,-1,-2,-1, 1], // L
    [-1, 2, 0,-1,-3, 1, 1,-2,-1,-3,-2, 5,-1,-3,-1, 0,-1,-3,-2,-2], // K
    [-1,-1,-2,-3,-1, 0,-2,-3,-2, 1, 2,-1, 5, 0,-2,-1,-1,-1,-1, 1], // M
    [-2,-3,-3,-3,-2,-3,-3,-3,-1, 0, 0,-3, 0, 6,-4,-2,-2, 1, 3,-1], // F
    [-1,-2,-2,-1,-3,-1,-1,-2,-2,-3,-3,-1,-2,-4, 7,-1,-1,-4,-3,-2], // P
    [ 1,-1, 1, 0,-1, 0, 0, 0,-1,-2,-2, 0,-1,-2,-1, 4, 1,-3,-2,-2], // S
    [ 0,-1, 0,-1,-1,-1,-1,-2,-2,-1,-1,-1,-1,-2,-1, 1, 5,-2,-2, 0], // T
    [-3,-3,-4,-4,-2,-2,-3,-2,-2,-3,-2,-3,-1, 1,-4,-3,-2,11, 2,-3], // W
    [-2,-2,-2,-3,-2,-1,-2,-3, 2,-1,-1,-2,-1, 3,-3,-2,-2, 2, 7,-1], // Y
    [ 0,-3,-3,-3,-1,-2,-2,-3,-3, 3, 1,-2, 1,-1,-2,-2, 0,-3,-1, 4], // V
];

pub fn blosum62(a: char, b: char) -> i32 {
    let ia = BLOSUM62_ALPHABET.iter().position(|&c| c == a.to_ascii_uppercase() as u8);
    let ib = BLOSUM62_ALPHABET.iter().position(|&c| c == b.to_ascii_uppercase() as u8);
    match (ia, ib) {
        (Some(i), Some(j)) => BLOSUM62[i][j],
        _ => if a == b { 1 } else { -4 },
    }
}

/// Grantham (1974) physico-chemical distance computed from composition (c), polarity (p), and volume (v).
pub fn grantham_distance(a: char, b: char) -> Option<f64> {
    let props = |c: char| -> Option<(f64, f64, f64)> {
        Some(match c.to_ascii_uppercase() {
            'A' => (0.00, 8.1, 31.0),
            'R' => (0.65, 10.5, 124.0),
            'N' => (1.33, 11.6, 56.0),
            'D' => (1.38, 13.0, 54.0),
            'C' => (2.75, 5.5, 55.0),
            'Q' => (0.89, 10.5, 85.0),
            'E' => (0.92, 12.3, 83.0),
            'G' => (0.74, 9.0, 3.0),
            'H' => (0.58, 10.4, 96.0),
            'I' => (0.00, 5.2, 111.0),
            'L' => (0.00, 4.9, 111.0),
            'K' => (0.33, 11.3, 119.0),
            'M' => (0.00, 5.7, 105.0),
            'F' => (0.00, 5.2, 132.0),
            'P' => (0.39, 8.0, 32.5),
            'S' => (1.42, 9.2, 32.0),
            'T' => (0.71, 8.6, 61.0),
            'W' => (0.13, 5.4, 170.0),
            'Y' => (0.20, 6.2, 136.0),
            'V' => (0.00, 5.9, 84.0),
            _ => return None,
        })
    };
    let (c1, p1, v1) = props(a)?;
    let (c2, p2, v2) = props(b)?;
    let d = (1.833 * (c1 - c2).powi(2) + 0.1018 * (p1 - p2).powi(2) + 0.000399 * (v1 - v2).powi(2)).sqrt() * 50.723;
    Some(d.round())
}
