//! Các lệnh Tauri của giao diện. Ở task này chỉ là khung; Task 5 viết phần thân.
use bf_api::variant::Variant;
use serde::Serialize;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ApiStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub error: Option<String>,
}

impl ApiStatus {
    pub fn default_for(variant: Variant) -> Self {
        let enabled = std::env::var("BF_API").ok().as_deref() != Some("0");
        ApiStatus { enabled, running: false, port: variant.default_port(), error: None }
    }
}

const NOT_YET: &str = "chưa có";

#[tauri::command]
pub async fn bf_call(_method: String, _args: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    Err(NOT_YET.into())
}

#[tauri::command]
pub async fn install_engine() -> Result<serde_json::Value, String> {
    Err(NOT_YET.into())
}

#[tauri::command]
pub async fn add_extension() -> Result<serde_json::Value, String> {
    Err(NOT_YET.into())
}

#[tauri::command]
pub async fn update_extension(_id: String) -> Result<serde_json::Value, String> {
    Err(NOT_YET.into())
}

#[tauri::command]
pub async fn export_cookies(_profile_id: String) -> Result<serde_json::Value, String> {
    Err(NOT_YET.into())
}

#[tauri::command]
pub async fn api_status() -> Result<ApiStatus, String> {
    Err(NOT_YET.into())
}

#[tauri::command]
pub async fn reveal_api_token() -> Result<serde_json::Value, String> {
    Err(NOT_YET.into())
}
