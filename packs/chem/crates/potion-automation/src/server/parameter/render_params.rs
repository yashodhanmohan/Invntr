use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct RenderParams {
    /// Pixels per bond length, 8..120 (default 40)
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "pxPerBond")]
    pub px_per_bond: Option<f64>,
}
