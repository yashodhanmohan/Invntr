//! The NCBI genetic codes ("The Genetic Codes", NCBI Taxonomy; `gc.prt` version 4.6): tables
//! 1-6, 9-16 and 21-33, each with the amino acid of every codon, its stop codons and its start
//! codons. These are published facts, kept here as data; ATTRIBUTION.md names the source.
//!
//! Codons are indexed with the bases ordered T, C, A, G: index = 16*first + 4*second + third,
//! the order NCBI prints them in.

use crate::BioError;

/// One genetic code
#[derive(Debug, PartialEq, Eq)]
pub struct GeneticCode {
    /// The NCBI table number (`/transl_table`)
    pub id: u8,
    pub name: &'static str,
    /// The amino acid of each codon (`*` a stop)
    aas: &'static [u8; 64],
    /// NCBI's start line: `M` a start codon, `*` a stop codon, `-` neither
    starts: &'static [u8; 64],
}

const fn code(id: u8, name: &'static str, aas: &'static [u8; 64], starts: &'static [u8; 64]) -> GeneticCode {
    GeneticCode { id, name, aas, starts }
}

/// The standard code (table 1)
pub const STANDARD: &GeneticCode = &code(
    1,
    "Standard",
    b"FFLLSSSSYY**CC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
    b"---M------**--*----M---------------M----------------------------",
);

/// Every table NCBI publishes, by number
pub static GENETIC_CODES: &[&GeneticCode] = &[
    STANDARD,
    &code(
        2,
        "Vertebrate Mitochondrial",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIMMTTTTNNKKSS**VVVVAAAADDEEGGGG",
        b"----------**--------------------MMMM----------**---M------------",
    ),
    &code(
        3,
        "Yeast Mitochondrial",
        b"FFLLSSSSYY**CCWWTTTTPPPPHHQQRRRRIIMMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------**----------------------MM---------------M------------",
    ),
    &code(
        4,
        "Mold, Protozoan, and Coelenterate Mitochondrial; Mycoplasma; Spiroplasma",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"--MM------**-------M------------MMMM---------------M------------",
    ),
    &code(
        5,
        "Invertebrate Mitochondrial",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIMMTTTTNNKKSSSSVVVVAAAADDEEGGGG",
        b"---M------**--------------------MMMM---------------M------------",
    ),
    &code(
        6,
        "Ciliate, Dasycladacean and Hexamita Nuclear",
        b"FFLLSSSSYYQQCC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"--------------*--------------------M----------------------------",
    ),
    &code(
        9,
        "Echinoderm and Flatworm Mitochondrial",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIIMTTTTNNNKSSSSVVVVAAAADDEEGGGG",
        b"----------**-----------------------M---------------M------------",
    ),
    &code(
        10,
        "Euplotid Nuclear",
        b"FFLLSSSSYY**CCCWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------**-----------------------M----------------------------",
    ),
    &code(
        11,
        "Bacterial, Archaeal and Plant Plastid",
        b"FFLLSSSSYY**CC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"---M------**--*----M------------MMMM---------------M------------",
    ),
    &code(
        12,
        "Alternative Yeast Nuclear",
        b"FFLLSSSSYY**CC*WLLLSPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------**--*----M---------------M----------------------------",
    ),
    &code(
        13,
        "Ascidian Mitochondrial",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIMMTTTTNNKKSSGGVVVVAAAADDEEGGGG",
        b"---M------**----------------------MM---------------M------------",
    ),
    &code(
        14,
        "Alternative Flatworm Mitochondrial",
        b"FFLLSSSSYYY*CCWWLLLLPPPPHHQQRRRRIIIMTTTTNNNKSSSSVVVVAAAADDEEGGGG",
        b"-----------*-----------------------M----------------------------",
    ),
    &code(
        15,
        "Blepharisma Nuclear",
        b"FFLLSSSSYY*QCC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------*---*--------------------M----------------------------",
    ),
    &code(
        16,
        "Chlorophycean Mitochondrial",
        b"FFLLSSSSYY*LCC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------*---*--------------------M----------------------------",
    ),
    &code(
        21,
        "Trematode Mitochondrial",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIMMTTTTNNNKSSSSVVVVAAAADDEEGGGG",
        b"----------**-----------------------M---------------M------------",
    ),
    &code(
        22,
        "Scenedesmus obliquus Mitochondrial",
        b"FFLLSS*SYY*LCC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"------*---*---*--------------------M----------------------------",
    ),
    &code(
        23,
        "Thraustochytrium Mitochondrial",
        b"FF*LSSSSYY**CC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"--*-------**--*-----------------M--M---------------M------------",
    ),
    &code(
        24,
        "Rhabdopleuridae Mitochondrial",
        b"FFLLSSSSYY**CCWWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSSKVVVVAAAADDEEGGGG",
        b"---M------**-------M---------------M---------------M------------",
    ),
    &code(
        25,
        "Candidate Division SR1 and Gracilibacteria",
        b"FFLLSSSSYY**CCGWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"---M------**-----------------------M---------------M------------",
    ),
    &code(
        26,
        "Pachysolen tannophilus Nuclear",
        b"FFLLSSSSYY**CC*WLLLAPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------**--*----M---------------M----------------------------",
    ),
    &code(
        27,
        "Karyorelict Nuclear",
        b"FFLLSSSSYYQQCCWWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"--------------*--------------------M----------------------------",
    ),
    &code(
        28,
        "Condylostoma Nuclear",
        b"FFLLSSSSYYQQCCWWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------**--*--------------------M----------------------------",
    ),
    &code(
        29,
        "Mesodinium Nuclear",
        b"FFLLSSSSYYYYCC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"--------------*--------------------M----------------------------",
    ),
    &code(
        30,
        "Peritrich Nuclear",
        b"FFLLSSSSYYEECC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"--------------*--------------------M----------------------------",
    ),
    &code(
        31,
        "Blastocrithidia Nuclear",
        b"FFLLSSSSYYEECCWWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"----------**-----------------------M----------------------------",
    ),
    &code(
        32,
        "Balanophoraceae Plastid",
        b"FFLLSSSSYY*WCC*WLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSRRVVVVAAAADDEEGGGG",
        b"---M------*---*----M------------MMMM---------------M------------",
    ),
    &code(
        33,
        "Cephalodiscidae Mitochondrial",
        b"FFLLSSSSYYY*CCWWLLLLPPPPHHQQRRRRIIIMTTTTNNKKSSSKVVVVAAAADDEEGGGG",
        b"---M-------*-------M---------------M---------------M------------",
    ),
];

/// The code with NCBI number `id`; any other number is an error, never a fallback
pub fn genetic_code(id: u32) -> Result<&'static GeneticCode, BioError> {
    GENETIC_CODES.iter().copied().find(|c| u32::from(c.id) == id).ok_or(BioError::UnknownTable(id))
}

const TCAG: [u8; 4] = *b"TCAG";

/// The codon at index `i` (T, C, A, G order)
fn codon_at(i: usize) -> [u8; 3] {
    let b = |k: usize| TCAG.get(k % 4).copied().unwrap_or(b'N');
    [b(i / 16), b(i / 4), b(i)]
}

impl GeneticCode {
    /// The amino acid of codon number `i` (T, C, A, G order); `X` past 63
    pub(crate) fn amino_acid_at(&self, i: usize) -> u8 {
        self.aas.get(i).copied().unwrap_or(b'X')
    }

    /// The amino acid of every codon, in T, C, A, G order (`*` a stop)
    pub fn amino_acids(&self) -> &'static [u8; 64] {
        self.aas
    }

    /// The codons that end a gene. In tables 27, 28 and 31 a stop codon can also be read as an
    /// amino acid (which one depends on context); plain translation shows that amino acid.
    pub fn stop_codons(&self) -> Vec<[u8; 3]> {
        (0..64).filter(|&i| self.aas.get(i) == Some(&b'*') || self.starts.get(i) == Some(&b'*')).map(codon_at).collect()
    }

    /// The codons that can start a gene
    pub fn start_codons(&self) -> Vec<[u8; 3]> {
        (0..64).filter(|&i| self.starts.get(i) == Some(&b'M')).map(codon_at).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_the_published_set() {
        let ids: Vec<u8> = GENETIC_CODES.iter().map(|c| c.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14, 15, 16, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33]);
        assert!(matches!(genetic_code(7), Err(BioError::UnknownTable(7))));
        assert_eq!(genetic_code(1).map(|c| c.id).ok(), Some(1));
        assert_eq!(STANDARD.stop_codons(), [*b"TAA", *b"TAG", *b"TGA"]);
        assert_eq!(STANDARD.start_codons(), [*b"TTG", *b"CTG", *b"ATG"]);
    }
}
