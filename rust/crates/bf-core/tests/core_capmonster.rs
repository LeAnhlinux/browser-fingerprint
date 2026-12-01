//! Dịch từ packages/core/test/core-capmonster.test.ts (8 khối).
mod core_support;
mod ext_support;
use bf_core::error::CoreError;
use bf_core::secrets::SecretBox;
use core_support::*;
use ext_support::*;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NAME: &str = "CapMonster Cloud — automated captcha solver";

fn capmonster_zip_named(name: &str, v: &str) -> Vec<u8> {
    zip_of(&[("manifest.json", &manifest(name, v)), ("defaultSettings.json", br#"{"isEnabled":true,"clientKey":""}"#)])
}

fn capmonster_zip(v: &str) -> Vec<u8> {
    capmonster_zip_named(NAME, v)
}

fn set_zip(env: &Env, bytes: Vec<u8>) {
    *env.hooks.download.lock().unwrap() = Some(bytes);
}

fn settings_of(env: &Env, id: &str) -> serde_json::Value {
    let p = env.data().join("extensions").join(id).join("defaultSettings.json");
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

fn err<T: std::fmt::Debug>(r: bf_core::error::Result<T>) -> String {
    r.unwrap_err().to_string()
}

/// Giải mã lỗi khi chuỗi không bắt đầu bằng `enc:`.
struct Strict;
impl SecretBox for Strict {
    fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
        Ok(format!("enc:{p}"))
    }
    fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
        c.strip_prefix("enc:").map(String::from).ok_or_else(|| CoreError::Internal("keychain đổi".into()))
    }
}

#[tokio::test]
async fn key_stored_encrypted_status_only_reports_presence() {
    let env = env().await;
    let st = env.core.capmonster_status().unwrap();
    assert!(!st.has_key && !st.key_unreadable && st.extension.is_none());
    env.core.set_capmonster_key(&json!("  abcdef0123456789  ")).unwrap();
    let stored = env.core.store().lock().get_setting("capmonster.key").unwrap().unwrap();
    assert_ne!(stored, "abcdef0123456789");
    assert!(stored.starts_with("enc:"));
    let st = env.core.capmonster_status().unwrap();
    assert!(st.has_key && !st.key_unreadable && st.extension.is_none());
    assert!(!serde_json::to_string(&st).unwrap().contains("abcdef"));
    env.core.set_capmonster_key(&json!(null)).unwrap();
    assert!(!env.core.capmonster_status().unwrap().has_key);
    assert!(err(env.core.set_capmonster_key(&json!("có dấu cách"))).contains("không hợp lệ"));
}

#[tokio::test]
async fn balance_and_solve_use_saved_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/getBalance")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"balance":3}))).mount(&server).await;
    Mock::given(method("POST")).and(path("/createTask")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"taskId":5}))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/getTaskResult"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"status":"ready","solution":{"gRecaptchaResponse":"R"},"cost":0.0006})))
        .mount(&server)
        .await;
    let uri = server.uri();
    let env = env_with(|o| {
        o.capmonster_base_url = Some(uri);
        o.capmonster_poll_ms = Some(10);
    })
    .await;
    assert!(err(env.core.capmonster_balance().await).contains("Chưa nhập API key"));
    env.core.set_capmonster_key(&json!("abcdef0123456789")).unwrap();
    assert_eq!(env.core.capmonster_balance().await.unwrap(), 3.0);
    let r = env.core.solve_captcha(&json!({"type":"RecaptchaV2Task"}), None).await.unwrap();
    assert_eq!(r.task_id, 5);
    assert_eq!(r.solution, json!({"gRecaptchaResponse":"R"}));
    assert_eq!(r.cost, Some(0.0006));
    let reqs = server.received_requests().await.unwrap();
    assert!(!reqs.is_empty());
    for q in reqs {
        let b: serde_json::Value = serde_json::from_slice(&q.body).unwrap();
        assert_eq!(b["clientKey"], "abcdef0123456789");
    }
    assert!(err(env.core.solve_captcha(&json!({"type":"X"}), Some(&json!(1000))).await).contains("10 đến 280 giây"));
}

#[tokio::test]
async fn install_then_update_in_place_keeps_id_and_assignment() {
    let env = env().await;
    set_zip(&env, capmonster_zip("1.15.5"));
    let ext = env.core.install_capmonster_extension().await.unwrap();
    assert_eq!(ext.name, NAME);
    assert_eq!(ext.version, "1.15.5");
    let p = env.core.create_profile(&json!({"name":"a","extensionIds":[ext.id]})).unwrap();
    set_zip(&env, capmonster_zip("1.16.0"));
    let updated = env.core.install_capmonster_extension().await.unwrap();
    assert_eq!(updated.id, ext.id);
    assert_eq!(updated.version, "1.16.0");
    assert_eq!(env.core.list_extensions().unwrap().len(), 1);
    assert_eq!(env.core.get_profile(&p.id).unwrap().extension_ids, vec![ext.id.clone()]);
    assert_eq!(env.core.capmonster_status().unwrap().extension.unwrap().id, ext.id);
}

#[tokio::test]
async fn rejects_non_capmonster_package() {
    let env = env().await;
    set_zip(&env, capmonster_zip_named("Extension khác", "1.0"));
    assert!(err(env.core.install_capmonster_extension().await).contains("không phải extension CapMonster"));
    assert!(env.core.list_extensions().unwrap().is_empty());
}

#[tokio::test]
async fn launch_writes_current_key_and_clears_with_empty_string() {
    let env = env().await;
    set_zip(&env, capmonster_zip("1.15.5"));
    let ext = env.core.install_capmonster_extension().await.unwrap();
    let p = env.core.create_profile(&json!({"name":"a","extensionIds":[ext.id]})).unwrap();
    env.core.set_capmonster_key(&json!("abcdef0123456789")).unwrap();
    // Đặt lại file về rỗng để chứng tỏ chính lần mở hồ sơ ghi key.
    std::fs::write(env.data().join("extensions").join(&ext.id).join("defaultSettings.json"), r#"{"clientKey":""}"#).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    assert_eq!(settings_of(&env, &ext.id)["clientKey"], "abcdef0123456789");
    env.core.stop(&p.id).await;
    env.core.set_capmonster_key(&json!(null)).unwrap();
    std::fs::write(env.data().join("extensions").join(&ext.id).join("defaultSettings.json"), r#"{"clientKey":"cu"}"#).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    assert_eq!(settings_of(&env, &ext.id)["clientKey"], "");
}

#[tokio::test]
async fn key_written_immediately_and_cleared() {
    let env = env().await;
    set_zip(&env, capmonster_zip("1.15.5"));
    let ext = env.core.install_capmonster_extension().await.unwrap();
    let file = env.data().join("extensions").join(&ext.id).join("defaultSettings.json");
    env.core.set_capmonster_key(&json!("ABCDEFGH1234")).unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("\"clientKey\": \"ABCDEFGH1234\""));
    env.core.set_capmonster_key(&json!(null)).unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("\"clientKey\": \"\""));
    let st = env.core.capmonster_status().unwrap();
    assert!(!st.has_key && !st.key_unreadable);
}

#[tokio::test]
async fn unreadable_key_still_launches_and_status_says_reenter() {
    let env = env_with(|o| o.secrets = Arc::new(Strict)).await;
    set_zip(&env, capmonster_zip("1.15.5"));
    let ext = env.core.install_capmonster_extension().await.unwrap();
    let p = env.core.create_profile(&json!({"name":"a","extensionIds":[ext.id]})).unwrap();
    env.core.store().lock().set_setting("capmonster.key", Some("rác")).unwrap();
    let st = env.core.capmonster_status().unwrap();
    assert!(!st.has_key && st.key_unreadable);
    env.core.launch(&p.id, None).await.unwrap();
    assert_eq!(settings_of(&env, &ext.id)["clientKey"], "");
    assert!(err(env.core.capmonster_balance().await).contains("nhập lại key"));
}

#[tokio::test]
async fn profile_cannot_launch_while_extension_installing() {
    let env = env().await;
    set_zip(&env, capmonster_zip("1.15.5"));
    let ext = env.core.install_capmonster_extension().await.unwrap();
    let p = env.core.create_profile(&json!({"name":"a","extensionIds":[ext.id]})).unwrap();
    *env.hooks.download_delay.lock().unwrap() = Duration::from_millis(300);
    let core = env.core.clone();
    let pending = tokio::spawn(async move { core.install_capmonster_extension().await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(err(env.core.launch(&p.id, None).await), "Đang cài hoặc cập nhật extension CapMonster. Hãy mở lại hồ sơ sau giây lát.");
    pending.await.unwrap().unwrap();
    env.core.launch(&p.id, None).await.unwrap();
}
