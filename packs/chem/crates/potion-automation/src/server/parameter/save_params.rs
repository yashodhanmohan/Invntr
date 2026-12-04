use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct SaveParams {
    /// Optional path relative to the write root (`.potion` is added without an extension); omit to save to the document's own file
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}
