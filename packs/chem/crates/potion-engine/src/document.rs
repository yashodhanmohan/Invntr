//! The `.potion` document: a versioned JSON envelope around the drawing (molecule and reaction
//! scheme) and, optionally, an NMR spectrum with its processing.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use bench_chem::stoich::RowInput;
use bench_chem::{ChemError, Molecule, Scheme};

use crate::nmr::NmrDoc;

pub const DOCUMENT_EXT: &str = "potion";
pub const DOCUMENT_VERSION: u32 = 1;

/// Largest `.potion` file read, so a hostile file cannot exhaust memory.
const MAX_FILE_BYTES: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    /// Always `"potioncraft"`: tells a `.potion` file from other JSON.
    pub format: String,
    pub version: u32,
    pub name: String,
    pub molecule: Molecule,
    /// Arrows, plus signs and text (reaction schemes).
    #[serde(default, skip_serializing_if = "Scheme::is_empty")]
    pub scheme: Scheme,
    /// A 1D NMR spectrum (raw data and processing recipe), when one is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nmr: Option<NmrDoc>,
    /// What was typed into the reaction table, by row key (role, canonical SMILES, ordinal).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stoich: BTreeMap<String, RowInput>,
    /// An open structure list (SD file). Kept for undo, never saved: a `.potion` file holds the
    /// drawn record only.
    #[serde(skip)]
    pub list: Option<crate::list_cmds::ListState>,
}

impl Default for Document {
    fn default() -> Self {
        Document::new("Untitled")
    }
}

impl Document {
    pub fn new(name: &str) -> Document {
        Document {
            format: "potioncraft".into(),
            version: DOCUMENT_VERSION,
            name: name.into(),
            molecule: Molecule::new(),
            scheme: Scheme::default(),
            nmr: None,
            stoich: BTreeMap::new(),
            list: None,
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, ChemError> {
        serde_json::to_vec_pretty(self).map_err(|e| ChemError::Invalid(e.to_string()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Document, ChemError> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(ChemError::Parse(format!("the file is larger than {} MB", MAX_FILE_BYTES >> 20)));
        }
        let doc: Document = serde_json::from_slice(bytes).map_err(|e| ChemError::Parse(format!("not a PotionCraft document: {e}")))?;
        if doc.format != "potioncraft" {
            return Err(ChemError::Parse("not a PotionCraft document".into()));
        }
        if doc.version > DOCUMENT_VERSION {
            return Err(ChemError::Parse(format!("made by a newer PotionCraft (format {}; this one reads up to {DOCUMENT_VERSION})", doc.version)));
        }
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bench_chem::{Atom, Element};

    #[test]
    fn round_trips_and_refuses_other_json() {
        let mut d = Document::new("water");
        d.molecule.add_atom(Atom::new(Element::O, [0.0, 0.0])).unwrap();
        let back = Document::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert_eq!(back, d);
        assert!(Document::from_bytes(b"{}").is_err());
        assert!(Document::from_bytes(b"not json").is_err());
        let newer = String::from_utf8(d.to_bytes().unwrap()).unwrap().replace("\"version\": 1", "\"version\": 99");
        assert!(Document::from_bytes(newer.as_bytes()).is_err());
    }
}
