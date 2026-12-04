use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct OpenParams {
    /// File to open (GenBank, FASTA or SnapGene .dna), a forward-slash path relative to the server's read root, e.g. `L09137.gb`
    pub path: String,
}
