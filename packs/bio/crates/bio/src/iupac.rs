//! IUPAC nucleotide codes: complements and base sets.

pub(crate) const A: u8 = 1;
pub(crate) const C: u8 = 2;
pub(crate) const G: u8 = 4;
pub(crate) const T: u8 = 8;
pub(crate) const ANY: u8 = A | C | G | T;

/// The set of bases an IUPAC code stands for (bits `A`, `C`, `G`, `T`); `0` for any other byte.
/// Case does not matter and `U` reads as `T`.
pub(crate) fn mask(b: u8) -> u8 {
    match b.to_ascii_uppercase() {
        b'A' => A,
        b'C' => C,
        b'G' => G,
        b'T' | b'U' => T,
        b'R' => A | G,
        b'Y' => C | T,
        b'S' => C | G,
        b'W' => A | T,
        b'K' => G | T,
        b'M' => A | C,
        b'B' => C | G | T,
        b'D' => A | G | T,
        b'H' => A | C | T,
        b'V' => A | C | G,
        b'N' => ANY,
        _ => 0,
    }
}

/// The complement of one base, case kept. Bytes that are not IUPAC codes come back unchanged.
fn complement(b: u8) -> u8 {
    let c = match b.to_ascii_uppercase() {
        b'A' => b'T',
        b'T' | b'U' => b'A',
        b'C' => b'G',
        b'G' => b'C',
        b'R' => b'Y',
        b'Y' => b'R',
        b'K' => b'M',
        b'M' => b'K',
        b'B' => b'V',
        b'V' => b'B',
        b'D' => b'H',
        b'H' => b'D',
        _ => return b,
    };
    if b.is_ascii_lowercase() { c.to_ascii_lowercase() } else { c }
}

/// The reverse complement, IUPAC-aware, case kept (`R` pairs with `Y`, `K` with `M`, `B` with `V`,
/// `D` with `H`; `N`, `S`, `W` and anything unknown stay as they are).
pub fn revcomp(seq: &[u8]) -> Vec<u8> {
    seq.iter().rev().map(|&b| complement(b)).collect()
}
