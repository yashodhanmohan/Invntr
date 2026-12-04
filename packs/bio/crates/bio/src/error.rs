/// Why an algorithm could not run
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BioError {
    #[error("the search text is empty")]
    EmptyQuery,
    #[error("{ch:?} at position {pos} of the search text is not a valid letter here")]
    BadQueryLetter { ch: char, pos: usize },
    #[error("the search text is {len} letters; the longest allowed is {max}")]
    QueryTooLong { len: usize, max: usize },
    #[error("more than {max} hits; make the query more specific")]
    TooManyHits { max: usize },
    #[error("more than {max} sites; choose fewer enzymes")]
    TooManySites { max: usize },
    #[error("translation table {0} is not supported")]
    UnknownTable(u32),
    #[error("the feature cannot be read: {0}")]
    BadFeature(String),
    #[error("enzyme table, line {line}: {reason}")]
    BadEnzymeTable { line: usize, reason: String },
    #[error("the enzyme cannot be defined: {reason}")]
    BadCustomEnzyme { reason: String },
    #[error("{ch:?} at position {pos} of the oligo is not A, C, G or T")]
    BadOligoLetter { ch: char, pos: usize },
    #[error("the oligo is {len} nt; a melting temperature needs at least 2")]
    OligoTooShort { len: usize },
    #[error("the Tm conditions cannot be used: {0}")]
    BadConditions(String),
    #[error("the primer is empty")]
    EmptyPrimer,
    #[error("primer binds in more than {max} places")]
    TooManyBindings { max: usize },
    #[error("the primer design cannot run: {0}")]
    BadDesign(String),
    #[error("the primers give {found} PCR products; more than {max} is too many to choose from")]
    TooManyProducts { max: usize, found: usize },
    #[error("the PCR product cannot be made: {0}")]
    BadProduct(String),
    #[error("more than {max} fragments; choose fewer enzymes")]
    TooManyFragments { max: usize },
    #[error("a circular sequence has no ends; cut it before you join it")]
    CircularHasNoEnds,
    #[error("there is nothing to join; an arrangement needs at least one fragment")]
    NothingToJoin,
    #[error("the ends at junction {} of this arrangement do not fit each other", at.saturating_add(1))]
    EndsDoNotFit { at: usize },
    #[error("more than {max} fragments to join; ligate fewer at a time")]
    TooManyFragmentsToLigate { max: usize },
    #[error("there is no fragment {number}; there are {count}")]
    NoSuchFragment { number: usize, count: usize },
    #[error("a history step line is {len} characters; the longest a GenBank header line may hold is {max}")]
    HistoryLineTooLong { len: usize, max: usize },
    #[error("there is no enzyme {number}; the table holds {count}")]
    NoSuchEnzyme { number: usize, count: usize },
    #[error("{enzyme} {why}; this method needs an enzyme that cuts outside its own recognition sequence and leaves a sticky end, such as BsaI, BsmBI or BbsI")]
    NotTypeIis {
        enzyme: String,
        /// What this enzyme does instead, in words: it cuts inside its own site, or it cuts both
        /// strands in the same place and so leaves no overhang
        why: String,
    },
    #[error("the overlap {bases} appears more than twice across these fragments, so more than one arrangement uses it; design overlaps that occur once")]
    OverlapNotUnique { bases: String },
    #[error("no circular product: {fragment}")]
    NoCircle { fragment: String },
    #[error("every fragment of {record} still holds the enzyme's site, so none of it can go into the assembly")]
    SiteInEveryFragment { record: String },
    #[error("the overhang {bases} is on more than two ends, so a part could go in more than one place; design overhangs that are used once")]
    OverhangNotUnique { bases: String },
    #[error("the overhang {bases} reads the same on both strands, so a part could go in backwards; design overhangs that are not their own reverse complement")]
    PalindromicOverhang { bases: String },
    #[error("no cut site for {enzymes} in this circular sequence; a circle must be cut before its fragments can be joined")]
    NoSite { enzymes: String },
    #[error("the gel cannot be drawn: {0}")]
    BadGel(String),
    #[error("the read is too short to align; it needs at least one seed's worth of bases after trimming")]
    ReadTooShort,
    #[error("the read is {len} bases; the longest read this check aligns is {max}")]
    ReadTooLong { len: usize, max: usize },
    #[error("the reference has no bases to align to: it is empty or every base is N")]
    NoReferenceBases,
    #[error(
        "the circular reference is {len} bases, shorter than the {read}-base trimmed read, so the read would wrap round it and no place can be named; check that this is the right reference"
    )]
    CircleShorterThanRead { len: usize, read: usize },
    #[error("the alignment scores cannot be used: {0}")]
    BadAlignScores(String),
    #[error("the trim cutoff {0} must be a finite number, 0 or more; use a small positive value such as 0.05")]
    BadTrimCutoff(String),
    /// Why a mutation or its primers cannot be made, in words
    #[error("{0}")]
    BadMutation(String),
    #[error(
        "the alignment could not be traced back to its own score; this is a fault in the aligner, not in the read; please report it with the read and the reference"
    )]
    AlignTraceback,
}
