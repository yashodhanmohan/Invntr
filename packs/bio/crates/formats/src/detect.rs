use crate::Format;

/// GenBank file extensions
pub const GENBANK_EXTENSIONS: &[&str] = &["gb", "gbk", "gbff", "genbank", "ape"];
/// FASTA file extensions (nucleotide FASTA; `.faa` holds protein, which LifeCraft refuses)
pub const FASTA_EXTENSIONS: &[&str] = &["fa", "fasta", "fas", "fna", "ffn", "fsa"];
/// SnapGene file extensions
pub const SNAPGENE_EXTENSIONS: &[&str] = &["dna"];
/// Extensions of plain sequence text (only bases, digits and whitespace; any extension works)
pub const TEXT_EXTENSIONS: &[&str] = &["txt", "seq"];
/// Every extension an Open dialog should offer: what [`detect`] knows plus plain sequence text
pub const OPEN_EXTENSIONS: &[&str] = &["gb", "gbk", "gbff", "genbank", "ape", "fa", "fasta", "fas", "fna", "ffn", "fsa", "dna", "txt", "seq"];

/// IUPAC nucleotide codes (DNA, and RNA's U), upper case
pub(crate) const NUCLEOTIDES: &[u8] = b"ACGTURYKMSWBDHVN";

/// Is this plain sequence text: at least one base, and nothing but IUPAC nucleotide letters (either
/// case), digits and whitespace? (A byte-order mark is skipped.)
pub(crate) fn is_plain_sequence(bytes: &[u8]) -> bool {
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF".as_slice()).unwrap_or(bytes);
    let mut any = false;
    for &b in text {
        if NUCLEOTIDES.contains(&b.to_ascii_uppercase()) {
            any = true;
        } else if !(b.is_ascii_digit() || b.is_ascii_whitespace()) {
            return false;
        }
    }
    any
}

/// Guess the format from the first bytes, then from the file name's extension. Plain sequence
/// text (see [`is_plain_sequence`]) is FASTA whatever the extension says.
pub fn detect(bytes: &[u8], name_hint: &str) -> Option<Format> {
    // ABIF (.ab1 Sanger trace): the magic "ABIF" at offset 0. Detected only so `read` can refuse
    // it with a clear "this is a Sanger read" error; it is never opened as a document, and `.ab1`
    // is deliberately not in OPEN_EXTENSIONS.
    if bytes.get(0..4) == Some(b"ABIF".as_slice()) {
        return Some(Format::Abif);
    }
    // SnapGene: a 0x09 cookie packet whose payload starts with "SnapGene"
    if bytes.first() == Some(&0x09) && bytes.get(5..13) == Some(b"SnapGene".as_slice()) {
        return Some(Format::SnapGene);
    }
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF".as_slice()).unwrap_or(bytes);
    let start = text.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(text.len());
    let text = text.get(start..).unwrap_or_default();
    if text.starts_with(b"LOCUS") {
        return Some(Format::GenBank);
    }
    if text.starts_with(b">") || text.starts_with(b";") || is_plain_sequence(text) {
        return Some(Format::Fasta);
    }
    let ext = name_hint.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let ext = ext.as_str();
    if GENBANK_EXTENSIONS.contains(&ext) {
        Some(Format::GenBank)
    } else if FASTA_EXTENSIONS.contains(&ext) {
        Some(Format::Fasta)
    } else if SNAPGENE_EXTENSIONS.contains(&ext) {
        Some(Format::SnapGene)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_wins_over_extension() {
        assert_eq!(detect(b"\xEF\xBB\xBF\r\nLOCUS  x", "a.fasta"), Some(Format::GenBank));
        assert_eq!(detect(b">x\nACGT", "a.gb"), Some(Format::Fasta));
        assert_eq!(detect(b"\x09\x00\x00\x00\x0eSnapGene\x00", "a.txt"), Some(Format::SnapGene));
        // plain sequence text is FASTA whatever the name
        assert_eq!(detect(b"ACGT", "A.GBK"), Some(Format::Fasta));
        assert_eq!(detect(b"ACGT", "a"), Some(Format::Fasta));
        assert_eq!(detect(b"1 acgt\n", "a.dna"), Some(Format::Fasta));
        assert_eq!(detect(b"hello", "A.GBK"), Some(Format::GenBank));
        assert_eq!(detect(b"hello", "a"), None);
        assert_eq!(detect(b"MVHLTPEEK", "a.faa"), None);
        assert_eq!(detect(b"", ""), None);
        assert_eq!(detect(b" \n", "a.txt"), None);
    }

    #[test]
    fn the_open_list_is_every_known_extension_plus_text() {
        let known: Vec<&str> = [GENBANK_EXTENSIONS, FASTA_EXTENSIONS, SNAPGENE_EXTENSIONS, TEXT_EXTENSIONS].concat();
        assert_eq!(OPEN_EXTENSIONS, known.as_slice());
    }
}
