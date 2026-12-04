#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! LifeCraft sequence algorithms (L1): reverse complement, translation, open reading frames, DNA and
//! protein search, restriction enzymes with their cut sites and digests, primer melting temperatures and checks, primer binding sites, primer-pair design, site-directed mutagenesis primers and codon changes, PCR products, the fitting alignment of a Sanger read to a reference, and the verification of a read against a construct.
//!
//! Coordinates are 0-based and half-open, on the top strand. A result that runs across the origin
//! of a circular sequence has `start > end`; one that ends exactly at the last base has `end == len`.

mod align;
mod assembly;
mod digest;
mod enzymes;
mod error;
mod fragment;
mod gel;
mod genetic_code;
mod gibson;
mod golden_gate;
mod history;
mod iupac;
mod ligate;
mod mutagenesis;
mod orf;
mod overlaps;
mod pcr;
mod primer_bind;
mod primer_check;
mod primer_design;
mod search;
mod sites;
mod stats;
mod tm;
mod trace;
mod translate;
mod verify;

pub use align::{
    AlignParams, Aligned, Diff, MAX_CHAINS, MAX_OCCURRENCES, MAX_READ_LEN, MIN_ALIGNED, Placement, SECONDARY_MARGIN_PERCENT, Scores, align_one, align_scored,
    aligned_len, score_of,
};
pub use assembly::assembly_record;
pub use digest::{MAX_FRAGMENTS, MAX_NOTICES, digest, digest_with};
pub use enzymes::{CUSTOM_NAME_LEN, CUSTOM_SITE_LEN, Enzyme, enzymes, index_of, index_of_in, parse_custom, parse_enzymes, table_with};
pub use error::BioError;
pub use fragment::{End, EndKind, Fragment, Source, ends_fit, fragment_of_record};
pub use gel::{Band, Ladder, Lane, MAX_GEL_BANDS, MAX_GEL_LANES, PLAUSIBLE_GEL_BP, Sample, gel, gel_range, gel_size_warnings};
pub use genetic_code::{GENETIC_CODES, GeneticCode, STANDARD, genetic_code};
pub use gibson::{GibsonParams, MIN_OVERLAP_TM, OVERLAP_RANGE, gibson};
pub use golden_gate::{golden_gate, golden_gate_with};
pub use history::{HISTORY_HEADER, History, MAX_HISTORY_BYTES, MAX_LINE, MAX_STEPS, Step, StepKind, fingerprint};
pub use iupac::revcomp;
pub use ligate::{Assembly, Junction, LigateOutcome, LigateParams, MAX_LIGATE_INPUT, MAX_LIGATE_STEPS, Placed, canonical, carry_part_features, join, ligate};
pub use mutagenesis::{
    Change, CodonOption, CodonSite, GC_STEPS, MAX_ARM, MAX_CHANGE, MAX_PRIMER, MIN_ARM, MIN_TM, MutPrimer, MutagenesisDesign, MutagenesisParams,
    MutagenesisStyle, OVERLAP_LEN, amino_acid_of, apply_change, cds_codon, codon_change, codons_for, design_mutagenesis,
};
pub use orf::{Orf, find_orfs};
pub use overlaps::{
    BIND_RANGE, BIND_TM, DEFAULT_OVERLAP, FragmentDesign, GC_WARN, MAX_OVERLAP_RUN, MAX_SELF_PAIRING, MIN_EXISTING_OVERLAP, OVERLAP_DESIGN_RANGE, OverlapInput,
    OverlapJunction, OverlapParams, OverlapPlan, Split, TailedPrimer, conditions_said, design_overlaps,
};
pub use pcr::{MAX_PRODUCTS, Product, pcr_products, pcr_record};
pub use primer_bind::{Binding, DEFAULT_MIN3, MAX_BINDINGS, MIN3_RANGE, find_bindings};
pub use primer_check::{CheckKind, PrimerCheck, check_pair, check_primer, three_prime_pair_complement, three_prime_self_complement};
pub use primer_design::{DesignOutcome, DesignParams, MAX_CANDIDATES_PER_SIDE, MAX_FLANK, MAX_PAIRS, PrimerPair, design_pair, design_pair_report};
pub use search::{Hit, MAX_HITS, MAX_QUERY_LEN, find_dna, find_protein};
pub use sites::{CutSite, EnzymeFilter, MAX_SITES, choose, choose_in, find_sites, find_sites_in};
pub use stats::{LetterCounts, gc_percent, letter_counts, letters_warning};
pub use tm::{PLAUSIBLE_DNTPS_MM, PLAUSIBLE_MG_MM, PLAUSIBLE_MONOVALENT_MM, PLAUSIBLE_PRIMER_NM, PLAUSIBLE_TEMPLATE_NM, TmConditions, condition_warnings, tm};
pub use trace::Trace;
pub use translate::{translate, translate_feature};
pub use verify::{Verdict, Verification, verify, verify_strand};
