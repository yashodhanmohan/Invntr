use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct SaveParams {
    /// Where to write the active document, a forward-slash path relative to the server's write root. Omitted = the document's own
    /// path (set by an earlier save with a path)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// `genbank` (default) or `fasta` (drops the features). Needs `path`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}
