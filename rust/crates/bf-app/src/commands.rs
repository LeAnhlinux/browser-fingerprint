//! Các lệnh Tauri của giao diện, dịch từ các `ipcMain.handle` của bản Electron.
use crate::AppState;
use bf_api::variant::Variant;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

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

const BAD_ARGS: &str = "Tham số không hợp lệ";

#[tauri::command]
pub async fn bf_call(state: State<'_, AppState>, method: String, args: Vec<Value>) -> Result<Value, String> {
    bf_api::ipc::dispatch(&state.core, &method, args).await
}

#[tauri::command]
pub async fn install_engine(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let h = app.clone();
    state
        .core
        .install_engine(move |received, total| {
            let _ = h.emit("bf-engine-progress", (received, total));
        })
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("bf-change", ());
    Ok(())
}

/// Đường dẫn file luôn đến từ hộp thoại của hệ điều hành, không bao giờ từ giao diện.
async fn pick_extension_source(app: &AppHandle, kind: &str, folder_title: &'static str, file_title: &'static str) -> Result<Option<PathBuf>, String> {
    if kind != "folder" && kind != "file" {
        return Err(BAD_ARGS.into());
    }
    let app = app.clone();
    let folder = kind == "folder";
    tauri::async_runtime::spawn_blocking(move || {
        let d = app.dialog().file();
        let picked = if folder { d.set_title(folder_title).blocking_pick_folder() } else { d.set_title(file_title).add_filter("Extension", &["crx", "zip"]).blocking_pick_file() };
        picked.and_then(|p| p.into_path().ok())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn add_extension(app: AppHandle, state: State<'_, AppState>, kind: String) -> Result<Value, String> {
    let Some(path) = pick_extension_source(&app, &kind, "Chọn thư mục extension đã giải nén", "Chọn file extension").await? else { return Ok(Value::Null) };
    let ext = state.core.add_extension(&path).await.map_err(|e| e.to_string())?;
    Ok(bf_api::jsnum::normalize(serde_json::to_value(ext).map_err(|e| e.to_string())?))
}

#[tauri::command]
pub async fn update_extension(app: AppHandle, state: State<'_, AppState>, id: Value, kind: String) -> Result<Value, String> {
    let Some(id) = id.as_str().map(String::from) else { return Err(BAD_ARGS.into()) };
    let Some(path) = pick_extension_source(&app, &kind, "Chọn thư mục bản mới của extension", "Chọn file bản mới của extension (.crx/.zip)").await? else { return Ok(Value::Null) };
    let r = state.core.update_extension_files(&id, &path).await.map_err(|e| e.to_string())?;
    Ok(bf_api::jsnum::normalize(serde_json::to_value(r).map_err(|e| e.to_string())?))
}

/// Tên file gợi ý như bản Electron: mỗi chuỗi ký tự không phải chữ, số, . _ - thành một "_", tối đa 50 ký tự.
fn safe_name(name: &str) -> String {
    let mut out = String::new();
    let mut last_us = false;
    for c in name.chars() {
        if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            last_us = false;
        } else if !last_us {
            out.push('_');
            last_us = true;
        }
    }
    let s: String = out.chars().take(50).collect();
    if s.is_empty() {
        "ho-so".into()
    } else {
        s
    }
}

/// Cookie đi thẳng từ lõi ra file người dùng chọn, không qua giao diện. File luôn có quyền 600.
#[tauri::command]
pub async fn export_cookies(app: AppHandle, state: State<'_, AppState>, profile_id: Value) -> Result<Value, String> {
    let id = profile_id.as_str().unwrap_or("").to_string();
    let profile = state.core.get_profile(&id).map_err(|_| "Không tìm thấy hồ sơ".to_string())?;
    let default_name = format!("cookies-{}.json", safe_name(&profile.profile.name));
    let a = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || a.dialog().file().set_title("Lưu cookie").set_file_name(&default_name).add_filter("JSON", &["json"]).blocking_save_file().and_then(|p| p.into_path().ok()))
        .await
        .map_err(|e| e.to_string())?;
    let Some(path) = picked else { return Ok(json!({ "saved": false, "count": 0 })) };
    let exported = state.core.export_cookies(&profile.profile.id).await.map_err(|e| e.to_string())?;
    let data = exported.json;
    tauri::async_runtime::spawn_blocking(move || bf_api::cli::write_private_file(&path, &data)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    Ok(json!({ "saved": true, "count": exported.count }))
}

#[tauri::command]
pub fn api_status(state: State<'_, AppState>) -> ApiStatus {
    state.api.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[tauri::command]
pub fn reveal_api_token(state: State<'_, AppState>) -> bool {
    let _ = tauri_plugin_opener::reveal_item_in_dir(bf_api::token::token_path(&state.data_dir));
    true
}

#[cfg(test)]
mod tests {
    use super::safe_name;

    #[test]
    fn safe_name_collapses_runs() {
        assert_eq!(safe_name("Hồ sơ #1 / test"), "Hồ_sơ_1_test");
    }

    #[test]
    fn safe_name_empty_falls_back() {
        assert_eq!(safe_name(""), "ho-so");
    }

    #[test]
    fn safe_name_truncates_to_50() {
        assert_eq!(safe_name(&"a".repeat(80)).chars().count(), 50);
    }
}
