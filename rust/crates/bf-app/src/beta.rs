//! Bản beta: lần chạy đầu hỏi có chép dữ liệu của bản chính sang không.
//! Không bao giờ ghi vào thư mục bản chính; chỉ `copy_from_main` đọc nó.
use bf_api::variant::{copy_from_main, main_app_running, Variant};
use std::path::Path;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

const TITLE: &str = "Browser Fingerprint Beta";

/// Hai thư mục trùng nhau thì không bao giờ chép (bước dọn của `copy_from_main` xoá tệp đích).
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Quyết định thuần: chỉ hỏi khi bản chính có dữ liệu, beta chưa có, và hai thư mục khác nhau.
fn should_offer_copy(main: &Path, beta: &Path) -> bool {
    !same_dir(main, beta) && main.join("db.sqlite").exists() && !beta.join("db.sqlite").exists()
}

async fn ask_yes_no(app: &tauri::AppHandle, msg: &str) -> bool {
    let (app, msg) = (app.clone(), msg.to_string());
    tauri::async_runtime::spawn_blocking(move || app.dialog().message(msg).title(TITLE).buttons(MessageDialogButtons::YesNo).blocking_show())
        .await
        .unwrap_or(false)
}

async fn notify(app: &tauri::AppHandle, msg: String, kind: MessageDialogKind) {
    let app = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || app.dialog().message(msg).title(TITLE).kind(kind).blocking_show()).await;
}

pub async fn first_run(app: &tauri::AppHandle, beta_dir: &Path) {
    let main_dir = Variant::Main.data_dir();
    if !should_offer_copy(&main_dir, beta_dir) {
        return;
    }
    if !ask_yes_no(app, "Chép dữ liệu (hồ sơ, proxy, extension, cookie) từ bản chính sang bản beta? Bản chính không bị thay đổi.").await {
        return;
    }
    let port = Variant::Main.default_port();
    if main_app_running(port).await {
        notify(app, "Hãy thoát Browser Fingerprint (bản chính) rồi bấm OK để chép.".into(), MessageDialogKind::Info).await;
        if main_app_running(port).await {
            notify(app, "Bản chính vẫn đang mở; bỏ qua việc chép. Bạn có thể xoá thư mục của bản beta rồi mở lại để thử lần nữa.".into(), MessageDialogKind::Warning).await;
            return;
        }
    }
    let (m, b) = (main_dir, beta_dir.to_path_buf());
    let result = tauri::async_runtime::spawn_blocking(move || copy_from_main(&m, &b)).await.unwrap_or_else(|e| Err(e.to_string()));
    match result {
        Ok(_) => notify(app, "Đã chép dữ liệu từ bản chính.".into(), MessageDialogKind::Info).await,
        Err(e) => notify(app, format!("Không chép được dữ liệu: {e}"), MessageDialogKind::Error).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("bf-beta-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn offers_only_when_main_has_db_and_beta_does_not() {
        let main = tmp("m1");
        let beta = tmp("b1");
        assert!(!should_offer_copy(&main, &beta), "main without db");
        fs::write(main.join("db.sqlite"), b"x").unwrap();
        assert!(should_offer_copy(&main, &beta));
        fs::write(beta.join("db.sqlite"), b"y").unwrap();
        assert!(!should_offer_copy(&main, &beta), "beta already has db");
        let missing = main.join("khong-co");
        assert!(!should_offer_copy(&missing, &tmp("b1b")), "main missing");
    }

    #[test]
    fn never_offers_when_main_and_beta_are_the_same_dir() {
        let dir = tmp("same");
        fs::write(dir.join("db.sqlite"), b"x").unwrap();
        assert!(!should_offer_copy(&dir, &dir));
        // Cùng thư mục qua đường dẫn khác (có `..`).
        let alias = dir.join("sub").join("..");
        fs::create_dir_all(dir.join("sub")).unwrap();
        assert!(!should_offer_copy(&dir, &alias));
        // Cả hai chưa tồn tại: so sánh đường dẫn thô.
        let ghost = dir.join("ghost");
        assert!(same_dir(&ghost, &ghost));
    }
}
