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

/// The 20 standard amino acids, in the order of the NCBI BLOSUM62 file and of `GRANTHAM`.
const STANDARD_20: &[u8; 20] = b"ARNDCQEGHILKMFPSTWYV";

/// BLOSUM62 (Henikoff & Henikoff, PNAS 89 (1992) 10915), as distributed by NCBI:
/// https://ftp.ncbi.nlm.nih.gov/blast/matrices/BLOSUM62 (downloaded 11 December 2026; header
/// "Matrix made by matblas from blosum62.iij", half-bit units). All 24 rows and columns: the 20
/// amino acids, B (Asx), Z (Glx), X (any) and * (stop). Transcribed by a script from the file.
const BLOSUM62_ALPHABET: &[u8; 24] = b"ARNDCQEGHILKMFPSTWYVBZX*";

#[rustfmt::skip]
const BLOSUM62: [[i8; 24]; 24] = [
    [ 4,-1,-2,-2, 0,-1,-1, 0,-2,-1,-1,-1,-1,-2,-1, 1, 0,-3,-2, 0,-2,-1, 0,-4], // A
    [-1, 5, 0,-2,-3, 1, 0,-2, 0,-3,-2, 2,-1,-3,-2,-1,-1,-3,-2,-3,-1, 0,-1,-4], // R
    [-2, 0, 6, 1,-3, 0, 0, 0, 1,-3,-3, 0,-2,-3,-2, 1, 0,-4,-2,-3, 3, 0,-1,-4], // N
    [-2,-2, 1, 6,-3, 0, 2,-1,-1,-3,-4,-1,-3,-3,-1, 0,-1,-4,-3,-3, 4, 1,-1,-4], // D
    [ 0,-3,-3,-3, 9,-3,-4,-3,-3,-1,-1,-3,-1,-2,-3,-1,-1,-2,-2,-1,-3,-3,-2,-4], // C
    [-1, 1, 0, 0,-3, 5, 2,-2, 0,-3,-2, 1, 0,-3,-1, 0,-1,-2,-1,-2, 0, 3,-1,-4], // Q
    [-1, 0, 0, 2,-4, 2, 5,-2, 0,-3,-3, 1,-2,-3,-1, 0,-1,-3,-2,-2, 1, 4,-1,-4], // E
    [ 0,-2, 0,-1,-3,-2,-2, 6,-2,-4,-4,-2,-3,-3,-2, 0,-2,-2,-3,-3,-1,-2,-1,-4], // G
    [-2, 0, 1,-1,-3, 0, 0,-2, 8,-3,-3,-1,-2,-1,-2,-1,-2,-2, 2,-3, 0, 0,-1,-4], // H
    [-1,-3,-3,-3,-1,-3,-3,-4,-3, 4, 2,-3, 1, 0,-3,-2,-1,-3,-1, 3,-3,-3,-1,-4], // I
    [-1,-2,-3,-4,-1,-2,-3,-4,-3, 2, 4,-2, 2, 0,-3,-2,-1,-2,-1, 1,-4,-3,-1,-4], // L
    [-1, 2, 0,-1,-3, 1, 1,-2,-1,-3,-2, 5,-1,-3,-1, 0,-1,-3,-2,-2, 0, 1,-1,-4], // K
    [-1,-1,-2,-3,-1, 0,-2,-3,-2, 1, 2,-1, 5, 0,-2,-1,-1,-1,-1, 1,-3,-1,-1,-4], // M
    [-2,-3,-3,-3,-2,-3,-3,-3,-1, 0, 0,-3, 0, 6,-4,-2,-2, 1, 3,-1,-3,-3,-1,-4], // F
    [-1,-2,-2,-1,-3,-1,-1,-2,-2,-3,-3,-1,-2,-4, 7,-1,-1,-4,-3,-2,-2,-1,-2,-4], // P
    [ 1,-1, 1, 0,-1, 0, 0, 0,-1,-2,-2, 0,-1,-2,-1, 4, 1,-3,-2,-2, 0, 0, 0,-4], // S
    [ 0,-1, 0,-1,-1,-1,-1,-2,-2,-1,-1,-1,-1,-2,-1, 1, 5,-2,-2, 0,-1,-1, 0,-4], // T
    [-3,-3,-4,-4,-2,-2,-3,-2,-2,-3,-2,-3,-1, 1,-4,-3,-2,11, 2,-3,-4,-3,-2,-4], // W
    [-2,-2,-2,-3,-2,-1,-2,-3, 2,-1,-1,-2,-1, 3,-3,-2,-2, 2, 7,-1,-3,-2,-1,-4], // Y
    [ 0,-3,-3,-3,-1,-2,-2,-3,-3, 3, 1,-2, 1,-1,-2,-2, 0,-3,-1, 4,-3,-2,-1,-4], // V
    [-2,-1, 3, 4,-3, 0, 1,-1, 0,-3,-4, 0,-3,-3,-2, 0,-1,-4,-3,-3, 4, 1,-1,-4], // B
    [-1, 0, 0, 1,-3, 3, 4,-2, 0,-3,-3, 1,-1,-3,-1, 0,-1,-3,-2,-2, 1, 4,-1,-4], // Z
    [ 0,-1,-1,-1,-2,-1,-1,-1,-1,-1,-1,-1,-1,-1,-2, 0, 0,-2,-1,-1,-1,-1,-1,-4], // X
    [-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4,-4, 1], // *
];

/// BLOSUM62 score of two letters (upper or lower case) from the 24-letter NCBI table, or `None`
/// for a letter outside it (J, O, U, or anything else).
pub fn blosum62(a: char, b: char) -> Option<i32> {
    let ia = BLOSUM62_ALPHABET.iter().position(|&c| c == a.to_ascii_uppercase() as u8)?;
    let ib = BLOSUM62_ALPHABET.iter().position(|&c| c == b.to_ascii_uppercase() as u8)?;
    Some(BLOSUM62[ia][ib] as i32)
}

/// Grantham's amino acid difference: R. Grantham, "Amino acid difference formula to help explain
/// protein evolution", Science 185 (1974) 862-864, doi:10.1126/science.185.4154.862. The 190
/// values are the printed table as transcribed in Wikipedia, "Amino acid replacement", table
/// "Difference D for amino acids" (revision of 6 June 2026, read 11 December 2026); the paper
/// itself was not opened. The table is used, not the formula: recomputing from Grantham's three
/// properties and constants and rounding differs from the printed value for 45 of the 190 pairs,
/// by 1 for most (Ser/Arg 109 against 110) and by 10 for Asp/Trp (191 against 181).
#[rustfmt::skip]
const GRANTHAM: [[u8; 20]; 20] = [
    [  0,112,111,126,195, 91,107, 60, 86, 94, 96,106, 84,113, 27, 99, 58,148,112, 64], // A
    [112,  0, 86, 96,180, 43, 54,125, 29, 97,102, 26, 91, 97,103,110, 71,101, 77, 96], // R
    [111, 86,  0, 23,139, 46, 42, 80, 68,149,153, 94,142,158, 91, 46, 65,174,143,133], // N
    [126, 96, 23,  0,154, 61, 45, 94, 81,168,172,101,160,177,108, 65, 85,181,160,152], // D
    [195,180,139,154,  0,154,170,159,174,198,198,202,196,205,169,112,149,215,194,192], // C
    [ 91, 43, 46, 61,154,  0, 29, 87, 24,109,113, 53,101,116, 76, 68, 42,130, 99, 96], // Q
    [107, 54, 42, 45,170, 29,  0, 98, 40,134,138, 56,126,140, 93, 80, 65,152,122,121], // E
    [ 60,125, 80, 94,159, 87, 98,  0, 98,135,138,127,127,153, 42, 56, 59,184,147,109], // G
    [ 86, 29, 68, 81,174, 24, 40, 98,  0, 94, 99, 32, 87,100, 77, 89, 47,115, 83, 84], // H
    [ 94, 97,149,168,198,109,134,135, 94,  0,  5,102, 10, 21, 95,142, 89, 61, 33, 29], // I
    [ 96,102,153,172,198,113,138,138, 99,  5,  0,107, 15, 22, 98,145, 92, 61, 36, 32], // L
    [106, 26, 94,101,202, 53, 56,127, 32,102,107,  0, 95,102,103,121, 78,110, 85, 97], // K
    [ 84, 91,142,160,196,101,126,127, 87, 10, 15, 95,  0, 28, 87,135, 81, 67, 36, 21], // M
    [113, 97,158,177,205,116,140,153,100, 21, 22,102, 28,  0,114,155,103, 40, 22, 50], // F
    [ 27,103, 91,108,169, 76, 93, 42, 77, 95, 98,103, 87,114,  0, 74, 38,147,110, 68], // P
    [ 99,110, 46, 65,112, 68, 80, 56, 89,142,145,121,135,155, 74,  0, 58,177,144,124], // S
    [ 58, 71, 65, 85,149, 42, 65, 59, 47, 89, 92, 78, 81,103, 38, 58,  0,128, 92, 69], // T
    [148,101,174,181,215,130,152,184,115, 61, 61,110, 67, 40,147,177,128,  0, 37, 88], // W
    [112, 77,143,160,194, 99,122,147, 83, 33, 36, 85, 36, 22,110,144, 92, 37,  0, 55], // Y
    [ 64, 96,133,152,192, 96,121,109, 84, 29, 32, 97, 21, 50, 68,124, 69, 88, 55,  0], // V
];

/// Grantham (1974) difference between two of the 20 standard amino acids (upper or lower case),
/// from the printed table; 0 for the same residue, `None` for any other letter.
pub fn grantham_distance(a: char, b: char) -> Option<f64> {
    let ia = STANDARD_20.iter().position(|&c| c == a.to_ascii_uppercase() as u8)?;
    let ib = STANDARD_20.iter().position(|&c| c == b.to_ascii_uppercase() as u8)?;
    Some(GRANTHAM[ia][ib] as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_symmetric_with_the_expected_diagonal() {
        for (i, &a) in BLOSUM62_ALPHABET.iter().enumerate() {
            for (j, &b) in BLOSUM62_ALPHABET.iter().enumerate() {
                assert_eq!(BLOSUM62[i][j], BLOSUM62[j][i], "BLOSUM62 {}{}", a as char, b as char);
            }
        }
        for i in 0..20 {
            assert_eq!(GRANTHAM[i][i], 0);
            for j in 0..20 {
                assert_eq!(GRANTHAM[i][j], GRANTHAM[j][i]);
                if i != j {
                    assert!(GRANTHAM[i][j] > 0);
                }
            }
        }
        // Spot values named in the sources' own text.
        assert_eq!(grantham_distance('L', 'I'), Some(5.0)); // most similar pair
        assert_eq!(grantham_distance('C', 'W'), Some(215.0)); // most distant pair
        assert_eq!(grantham_distance('M', 'T'), Some(81.0)); // Wikipedia's methionine example
        assert_eq!(blosum62('W', 'W'), Some(11));
        assert_eq!(blosum62('X', 'X'), Some(-1));
        assert_eq!(blosum62('*', '*'), Some(1));
        assert_eq!(blosum62('U', 'A'), None);
        assert_eq!(&BLOSUM62_ALPHABET[..20], STANDARD_20);
    }
}
