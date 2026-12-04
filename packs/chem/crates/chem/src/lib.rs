//! PotionCraft's chemistry core: the periodic table, drawn molecules, implicit hydrogens and
//! valence, formula and masses, MOL files, SMILES, stereo and reaction schemes. Pure Rust, no I/O,
//! wasm-safe.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod aromatic;
mod canon;
pub mod descriptors;
mod drawing;
mod element;
pub mod groups;
mod layout;
mod molecule;
mod molfile;
mod properties;
mod rings;
mod scheme;
mod sdf;
pub mod smarts;
mod smiles;
mod smiles_read;
mod stereo;
pub mod stoich;

pub use aromatic::{Aromaticity, kekulize, perceive as perceive_aromaticity, rings};
pub use canon::canonical_ranks;
pub use drawing::{ImportedDrawing, MAX_DRAWING_BYTES, is_drawing, read_drawing};
pub use element::{Element, ElementData};
pub use layout::layout;
pub use molecule::{Atom, AtomId, Bond, BondId, BondOrder, BondStereo, MAX_ATOMS, Molecule, Point, dist, segment_distance};
pub use molfile::{read_molfile, write_molfile};
pub use properties::{AtomValence, Composition, atom_valence};
pub use rings::smallest_ring;
pub use scheme::{
    ArrowKind, Balance, Graphic, GraphicId, MAX_GRAPHICS, MAX_TEXT, Reaction, Scheme, balance, balance_with, interpret as interpret_reaction, reaction_smiles,
    read_reaction_smiles, write_rxn,
};
pub use sdf::{MAX_SDF_BYTES, MAX_SDF_RECORDS, Record, StructureList, read_sdf, write_sdf};
pub use smiles::{SmilesOptions, write_smiles, write_smiles_with};
pub use smiles_read::{MAX_SMILES_LEN, ParsedSmiles, WrittenChirality, WrittenDirection, parse_smiles};
pub use stereo::{Cip, Stereo, cip_order, perceive as perceive_stereo};

/// A molecule from SMILES, with 2D coordinates.
pub fn read_smiles(text: &str) -> Result<Molecule, ChemError> {
    let parsed = parse_smiles(text)?;
    let mut m = parsed.molecule.clone();
    layout(&mut m);
    stereo::apply_smiles_stereo(&mut m, &parsed)?;
    Ok(m)
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ChemError {
    #[error("no atom {0}")]
    NoAtom(u32),
    #[error("no bond {0}")]
    NoBond(u32),
    #[error("too large: at most {0} atoms")]
    TooLarge(usize),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Parse(String),
}
