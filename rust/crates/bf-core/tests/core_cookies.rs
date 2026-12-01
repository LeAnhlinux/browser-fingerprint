//! Dịch từ packages/core/test/core-cookies.test.ts.
mod core_support;
use async_trait::async_trait;
use bf_core::cdp::CdpError;
use bf_core::facade::CdpCalls;
use core_support::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Default)]
struct FakeCdp {
    jar: Mutex<HashMap<String, Value>>,
    calls: Mutex<Vec<String>>,
    closed: AtomicUsize,
    transport_fails: AtomicBool,
    hold_on: AtomicBool,
    hold: Notify,
}

impl FakeCdp {
    fn new() -> Arc<FakeCdp> {
        Arc::new(FakeCdp::default())
    }
    fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.jar.lock().unwrap().values().map(|c| c["name"].as_str().unwrap().to_string()).collect();
        v.sort();
        v
    }
    fn release(&self) {
        self.hold_on.store(false, Ordering::SeqCst);
        self.hold.notify_one();
    }
}

#[async_trait]
impl CdpCalls for FakeCdp {
    async fn call(&self, method: &str, params: Value) -> Result<Value, CdpError> {
        self.calls.lock().unwrap().push(method.to_string());
        if self.hold_on.load(Ordering::SeqCst) {
            self.hold.notified().await;
        }
        match method {
            "Storage.setCookies" => {
                if self.transport_fails.load(Ordering::SeqCst) {
                    return Err(CdpError { message: "Mất kết nối CDP".into(), protocol: false });
                }
                let list = params["cookies"].as_array().unwrap();
                if list.iter().any(|c| c["name"] == "bad") {
                    return Err(CdpError { message: "Invalid cookie fields".into(), protocol: true });
                }
                let mut jar = self.jar.lock().unwrap();
                for c in list {
                    if c["name"] == "ghost" {
                        continue;
                    }
                    let mut c = c.clone();
                    let session = c.get("expires").is_none();
                    if session {
                        c["expires"] = json!(-1);
                    }
                    c["session"] = json!(session);
                    jar.insert(format!("{}|{}|{}", c["name"].as_str().unwrap(), c["domain"].as_str().unwrap(), c["path"].as_str().unwrap()), c);
                }
                Ok(json!({}))
            }
            "Storage.getCookies" => Ok(json!({ "cookies": self.jar.lock().unwrap().values().cloned().collect::<Vec<_>>() })),
            m => panic!("lệnh không mong đợi: {m}"),
        }
    }
    fn close(&self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}

fn future() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 86_400
}
fn persistent(name: &str) -> Value {
    json!({ "domain": ".a.com", "name": name, "value": "v", "expirationDate": future() })
}
fn session_only(name: &str) -> Value {
    json!({ "domain": ".a.com", "name": name, "value": "v" })
}
fn text(items: Vec<Value>) -> Value {
    Value::String(Value::Array(items).to_string())
}
fn has_headless(a: &[String]) -> bool {
    a.iter().any(|x| x == "--headless=new")
}
async fn setup() -> (Env, Arc<FakeCdp>) {
    let env = env().await;
    let cdp = FakeCdp::new();
    *env.hooks.cdp.lock().unwrap() = Some(cdp.clone());
    (env, cdp)
}

// 'hồ sơ đang chạy: ghi cả cookie phiên và không dừng hồ sơ'
#[tokio::test]
async fn running_profile_gets_session_cookies_and_keeps_running() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    let r = env.core.import_cookies(&p.id, &text(vec![persistent("a"), session_only("s")])).await.unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), json!({ "format": "json", "imported": 2, "failed": 0, "sessionSkipped": 0, "errors": [] }));
    assert!(env.core.get_profile(&p.id).unwrap().run.is_some());
    let spawned = env.launch.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 1);
    assert!(!has_headless(&spawned[0]));
    assert_eq!(cdp.closed(), 1);
}

// 'hồ sơ chưa chạy: mở ẩn, bỏ qua cookie phiên, rồi dừng'
#[tokio::test]
async fn stopped_profile_opens_headless_skips_session_then_stops() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let r = env.core.import_cookies(&p.id, &text(vec![persistent("p1"), session_only("s1")])).await.unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), json!({ "format": "json", "imported": 1, "failed": 0, "sessionSkipped": 1, "errors": [] }));
    let spawned = env.launch.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 1);
    assert!(has_headless(&spawned[0]));
    assert!(env.core.get_profile(&p.id).unwrap().run.is_none());
    assert_eq!(cdp.names(), vec!["p1"]);
    assert_eq!(cdp.closed(), 1);
}

// 'chưa chạy và chỉ có cookie phiên: không mở nhân'
#[tokio::test]
async fn only_session_cookies_do_not_open_engine() {
    let (env, _cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let r = env.core.import_cookies(&p.id, &text(vec![session_only("s1"), session_only("s2")])).await.unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), json!({ "format": "json", "imported": 0, "failed": 0, "sessionSkipped": 2, "errors": [] }));
    assert!(env.launch.spawned.lock().unwrap().is_empty());
}

// 'một cookie sai làm cả lô bị từ chối: ghi lại từng cookie và đếm số thất bại'
#[tokio::test]
async fn bad_cookie_rejects_batch_then_retries_individually() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let r = env.core.import_cookies(&p.id, &text(vec![persistent("a"), persistent("bad"), persistent("ghost"), persistent("b")])).await.unwrap();
    assert_eq!(r.imported, 2);
    assert_eq!(r.failed, 2);
    assert_eq!(cdp.names(), vec!["a", "b"]);
}

// 'lỗi phân tích theo mục được trả về cùng kết quả'
#[tokio::test]
async fn row_parse_errors_are_returned() {
    let (env, _cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let r = env.core.import_cookies(&p.id, &text(vec![persistent("a"), json!({ "domain": "bad domain", "name": "x", "value": "1" })])).await.unwrap();
    assert_eq!(r.imported, 1);
    assert_eq!(serde_json::to_value(&r.errors).unwrap(), json!([{ "index": 2, "reason": "Tên miền không hợp lệ" }]));
}

// 'không kết nối được CDP: báo lỗi và hồ sơ mở tạm vẫn được dừng'
#[tokio::test]
async fn connect_failure_still_stops_temporary_profile() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let t = text(vec![persistent("a")]);
    let e = env.core.import_cookies(&p.id, &t).await.unwrap_err();
    assert_eq!(e.to_string(), "Không kết nối được CDP");
    assert!(env.core.get_profile(&p.id).unwrap().run.is_none());
    *env.hooks.cdp.lock().unwrap() = Some(FakeCdp::new());
    assert_eq!(env.core.import_cookies(&p.id, &t).await.unwrap().imported, 1);
}

// 'mất kết nối giữa chừng không bị coi là cookie sai'
#[tokio::test]
async fn transport_failure_is_not_a_bad_cookie() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    cdp.transport_fails.store(true, Ordering::SeqCst);
    let e = env.core.import_cookies(&p.id, &text(vec![persistent("a"), persistent("b")])).await.unwrap_err();
    assert_eq!(e.to_string(), "Mất kết nối CDP");
    assert_eq!(cdp.calls(), vec!["Storage.setCookies"]);
    assert!(env.core.get_profile(&p.id).unwrap().run.is_none());
}

// 'một hồ sơ chỉ một thao tác cookie một lúc; hồ sơ đang mở tạm không xoá được'
#[tokio::test]
async fn one_cookie_operation_per_profile() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    cdp.hold_on.store(true, Ordering::SeqCst);
    let (core, id, t) = (env.core.clone(), p.id.clone(), text(vec![persistent("a")]));
    let first = tokio::spawn(async move { core.import_cookies(&id, &t).await });
    while cdp.calls().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let e = env.core.export_cookies(&p.id).await.unwrap_err();
    assert_eq!(e.to_string(), "Hồ sơ đang có thao tác cookie khác, hãy chờ xong");
    assert_eq!(env.core.delete_profile(&p.id).unwrap_err().to_string(), "Hãy dừng hồ sơ trước khi xoá");
    cdp.release();
    assert_eq!(first.await.unwrap().unwrap().imported, 1);
    assert_eq!(env.core.export_cookies(&p.id).await.unwrap().count, 1);
}

// 'hồ sơ mở tạm bị người dùng mở lại có giao diện giữa chừng: không dừng lần chạy mới'
#[tokio::test]
async fn reopened_with_ui_midway_is_not_stopped() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    cdp.hold_on.store(true, Ordering::SeqCst);
    let (core, id, t) = (env.core.clone(), p.id.clone(), text(vec![persistent("a")]));
    let first = tokio::spawn(async move { core.import_cookies(&id, &t).await });
    while !cdp.calls().contains(&"Storage.setCookies".to_string()) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    env.core.stop(&p.id).await;
    env.core.launch(&p.id, None).await.unwrap();
    cdp.release();
    let _ = first.await.unwrap();
    let spawned = env.launch.spawned.lock().unwrap().clone();
    assert_eq!(spawned.len(), 2);
    assert!(!has_headless(&spawned[1]));
    assert!(env.core.get_profile(&p.id).unwrap().run.is_some());
    assert!(!env.core.get_profile(&p.id).unwrap().run.unwrap().headless);
}

// 'từ chối nội dung quá dài, tham số sai kiểu và hồ sơ không tồn tại'
#[tokio::test]
async fn rejects_oversize_bad_type_and_missing_profile() {
    let (env, _cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let e = env.core.import_cookies(&p.id, &json!("x".repeat(5_000_001))).await.unwrap_err();
    assert_eq!(e.to_string(), "Nội dung cookie quá dài (tối đa 5 MB)");
    assert_eq!(env.core.import_cookies(&p.id, &json!(123)).await.unwrap_err().to_string(), "Tham số không hợp lệ");
    assert_eq!(env.core.import_cookies("không-có", &text(vec![persistent("a")])).await.unwrap_err().to_string(), "Không tìm thấy hồ sơ");
    assert_eq!(env.core.export_cookies("không-có").await.unwrap_err().to_string(), "Không tìm thấy hồ sơ");
    assert!(env.launch.spawned.lock().unwrap().is_empty());
}

// 'xuất cookie thành JSON nhập lại được; hồ sơ chưa chạy được mở ẩn rồi dừng'
#[tokio::test]
async fn export_headless_then_stop() {
    let (env, cdp) = setup().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let fut = future();
    cdp.jar.lock().unwrap().insert(
        "k".into(),
        json!({ "name": "a", "value": "v", "domain": ".a.com", "path": "/", "expires": fut, "httpOnly": false, "secure": false, "session": false }),
    );
    let r = env.core.export_cookies(&p.id).await.unwrap();
    assert_eq!(r.count, 1);
    assert_eq!(
        serde_json::from_str::<Value>(&r.json).unwrap(),
        json!([{ "domain": ".a.com", "name": "a", "value": "v", "path": "/", "secure": false, "httpOnly": false, "sameSite": "unspecified", "hostOnly": false, "session": false, "expirationDate": fut }])
    );
    assert!(has_headless(&env.launch.spawned.lock().unwrap()[0]));
    assert!(env.core.get_profile(&p.id).unwrap().run.is_none());
}
