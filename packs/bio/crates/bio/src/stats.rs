/// Share of G and C among the A, C, G and T bases, in percent. Other letters are ignored;
/// `0.0` when there are no A, C, G or T at all.
pub fn gc_percent(seq: &[u8]) -> f64 {
    let (mut gc, mut at) = (0u64, 0u64);
    for b in seq {
        match b.to_ascii_uppercase() {
            b'G' | b'C' => gc += 1,
            b'A' | b'T' => at += 1,
            _ => {}
        }
    }
    let total = gc + at;
    if total == 0 { 0.0 } else { gc as f64 * 100.0 / total as f64 }
}

/// How many letters of a sequence are not plain bases: `ambiguous` are the IUPAC ambiguity codes
/// (N, R, Y, S, W, K, M, B, D, H, V), `other` is everything else that is not A, C, G, T or U (a
/// gap mark, X, `*`, any other letter). Case never matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LetterCounts {
    pub ambiguous: usize,
    pub other: usize,
}

/// Count the letters of `seq` that are not plain bases ([`LetterCounts`])
pub fn letter_counts(seq: &[u8]) -> LetterCounts {
    let mut c = LetterCounts::default();
    for b in seq {
        match b.to_ascii_uppercase() {
            b'A' | b'C' | b'G' | b'T' | b'U' => {}
            b'N' | b'R' | b'Y' | b'S' | b'W' | b'K' | b'M' | b'B' | b'D' | b'H' | b'V' => c.ambiguous = c.ambiguous.saturating_add(1),
            _ => c.other = c.other.saturating_add(1),
        }
    }
    c
}

/// One sentence about the letters of `seq` that are not plain bases, or `None` when all are.
/// `what` names the sequence ("odd.fa", "the inserted bases").
pub fn letters_warning(what: &str, seq: &[u8]) -> Option<String> {
    let c = letter_counts(seq);
    let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match (c.ambiguous, c.other) {
        (0, 0) => None,
        (a, 0) => Some(format!(
            "{what}: {} (IUPAC codes such as N); a primer, a site or a translation over them is uncertain",
            plural(a, "ambiguous base", "ambiguous bases")
        )),
        (0, o) => Some(format!("{what}: {} (gap marks, X, * or other letters)", plural(o, "character is not a base", "characters are not bases"))),
        (a, o) => Some(format!(
            "{what}: {} (IUPAC codes such as N) and {} (gap marks, X, * or other letters)",
            plural(a, "ambiguous base", "ambiguous bases"),
            plural(o, "other character that is not a base", "other characters that are not bases")
        )),
    }
}
