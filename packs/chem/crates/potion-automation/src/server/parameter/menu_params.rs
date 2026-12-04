use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MenuParams {
    /// Menu item id from the app's `ui.menu.list`, e.g. `file.save`, `file.exportSvg`, `ui.about`
    pub id: String,
}
