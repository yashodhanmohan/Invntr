use crate::Feature;

/// Whether the molecule is a line or a circle (plasmids, many viral and organelle genomes)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Topology {
    #[default]
    Linear,
    Circular,
}

/// Everything in a GenBank record's header that LifeCraft does not model, kept so it is written back unchanged
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Header {
    /// The name on the LOCUS line
    pub locus_name: String,
    /// The LOCUS line after the length and its unit, without the topology word, words separated by
    /// single spaces: molecule type, division and date (`DNA SYN 22-MAY-2002`). The length is
    /// rebuilt from the sequence on write.
    pub locus_rest: String,
    /// Every keyword block after LOCUS (DEFINITION, ACCESSION, VERSION, KEYWORDS, SOURCE,
    /// REFERENCE, COMMENT, DBLINK, any unknown keyword), in file order. The key is the keyword;
    /// the value is the rest of the keyword's first line, then the block's continuation lines
    /// exactly as written (indentation included), separated by `\n`.
    ///
    /// Two keys mark positions rather than header blocks: `("FEATURES", "")` sits where the feature
    /// table was when blocks follow it (`BASE COUNT`, `CONTIG`); blocks after it are written after
    /// the features. `("ORIGIN", text)` is text on the ORIGIN line.
    pub blocks: Vec<(String, String)>,
}

impl Header {
    /// The value of the first block with this keyword
    pub fn block(&self, keyword: &str) -> Option<&str> {
        self.blocks.iter().find(|(k, _)| k == keyword).map(|(_, v)| v.as_str())
    }
}

/// One sequence with its annotations
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    pub name: String,
    pub topology: Topology,
    /// The bases as read, case kept
    pub seq: Vec<u8>,
    pub features: Vec<Feature>,
    pub header: Header,
}
