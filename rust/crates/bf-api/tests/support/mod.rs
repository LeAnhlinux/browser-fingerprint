#![allow(dead_code)]
//! Lõi giả và hàm gọi HTTP thô. Dịch từ packages/api/test/helpers.ts.
pub mod realcore;

use async_trait::async_trait;
use bf_api::server::{start_api_server, ApiCore, ApiServer, ApiServerOptions, GroupQuery};
use bf_core::error::CoreError;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const COOKIE_SECRET: &str = "GIA-TRI-COOKIE-BI-MAT";

/// `"a".repeat(64)`.
pub fn token() -> String {
    "a".repeat(64)
}

type R = Result<Value, CoreError>;

fn user(m: &str) -> CoreError {
    CoreError::User(m.to_string())
}

fn proxy() -> Value {
    json!({"id":"x1","protocol":"http","host":"proxy.example","port":8080,"username":"u","hasPassword":true,"lastCheckedAt":null,"lastStatus":null,"lastIp":null,"lastCountry":null,"lastTimezone":null,"lastError":null})
}

#[derive(Default)]
pub struct FakeCore {
    profiles: Mutex<BTreeMap<String, Value>>,
    seq: Mutex<u32>,
    pub calls: Mutex<Vec<Value>>,
    pub last_cookie_text: Mutex<String>,
    /// None: 4.25.
    pub balance: Mutex<Option<f64>>,
}

impl FakeCore {
    pub fn new() -> Arc<FakeCore> {
        Arc::new(FakeCore::default())
    }
    pub fn calls(&self) -> Vec<Value> {
        self.calls.lock().unwrap().clone()
    }
    fn record(&self, v: Value) {
        self.calls.lock().unwrap().push(v);
    }
    fn get(&self, id: &str) -> R {
        self.profiles.lock().unwrap().get(id).cloned().ok_or_else(|| user("Không tìm thấy hồ sơ"))
    }
}

#[async_trait]
impl ApiCore for FakeCore {
    async fn info(&self) -> R {
        Ok(json!({"engineInstalled": true, "engineVersion": "1.2.3", "hostPlatform": "macos"}))
    }
    async fn list_profiles(&self, search: Option<String>, group: GroupQuery) -> R {
        let list: Vec<Value> = self
            .profiles
            .lock()
            .unwrap()
            .values()
            .filter(|p| search.as_deref().is_none_or(|s| s.is_empty() || p["name"].as_str().unwrap_or("").contains(s)))
            .filter(|p| match &group {
                GroupQuery::Any => true,
                GroupQuery::None => p["groupId"].is_null(),
                GroupQuery::Id(g) => p["groupId"].as_str() == Some(g.as_str()),
            })
            .cloned()
            .collect();
        Ok(Value::Array(list))
    }
    async fn get_profile(&self, id: &str) -> R {
        self.get(id)
    }
    async fn create_profile(&self, input: Value) -> R {
        self.record(json!(["createProfile", input]));
        let name = &input["name"];
        if name == "boom" {
            return Err(CoreError::Internal("chi tiết lỗi lập trình bí mật".into()));
        }
        if name.is_null() || name == "" {
            return Err(user("Tên hồ sơ không được để trống"));
        }
        let id = {
            let mut s = self.seq.lock().unwrap();
            *s += 1;
            format!("p{}", *s)
        };
        let mut p = json!({"id": id, "groupId": null, "proxyId": null, "notes": "", "extensionIds": [], "run": null});
        if let Some(o) = input.as_object() {
            for (k, v) in o {
                p[k] = v.clone();
            }
        }
        self.profiles.lock().unwrap().insert(id, p.clone());
        Ok(p)
    }
    async fn update_profile(&self, id: &str, patch: Value) -> R {
        self.record(json!(["updateProfile", id, patch]));
        let mut all = self.profiles.lock().unwrap();
        let p = all.get_mut(id).ok_or_else(|| user("Không tìm thấy hồ sơ"))?;
        if let Some(o) = patch.as_object() {
            for (k, v) in o {
                p[k] = v.clone();
            }
        }
        Ok(p.clone())
    }
    async fn delete_profile(&self, id: &str) -> R {
        self.record(json!(["deleteProfile", id]));
        if !self.get(id)?["run"].is_null() {
            return Err(user("Hãy dừng hồ sơ trước khi xoá"));
        }
        self.profiles.lock().unwrap().remove(id);
        Ok(Value::Null)
    }
    async fn launch(&self, id: &str, headless: bool) -> R {
        self.record(json!(["launch", id, {"headless": headless}]));
        self.get(id)?;
        let run = json!({"profileId": id, "pid": 4242, "cdpPort": 9333, "cdpUrl": "ws://127.0.0.1:9333/devtools/browser/abc", "startedAt": 1, "headless": headless});
        self.profiles.lock().unwrap().get_mut(id).unwrap()["run"] = run.clone();
        Ok(run)
    }
    async fn stop(&self, id: &str) -> R {
        self.record(json!(["stop", id]));
        if let Some(p) = self.profiles.lock().unwrap().get_mut(id) {
            p["run"] = Value::Null;
        }
        Ok(Value::Null)
    }
    async fn measure_fingerprint(&self, id: &str) -> R {
        self.record(json!(["measureFingerprint", id]));
        self.get(id)?;
        Ok(json!({}))
    }
    async fn regenerate_fingerprint(&self, id: &str) -> R {
        self.record(json!(["regenerateFingerprint", id]));
        self.get(id)
    }
    async fn import_cookies(&self, id: &str, text: String) -> R {
        self.record(json!(["importCookies", id]));
        self.get(id)?;
        *self.last_cookie_text.lock().unwrap() = text;
        Ok(json!({"format": "json", "imported": 1, "failed": 0, "sessionSkipped": 0, "errors": []}))
    }
    async fn export_cookies(&self, id: &str) -> R {
        self.record(json!(["exportCookies", id]));
        self.get(id)?;
        let cookies = json!([{"domain": ".a.com", "name": "sid", "value": COOKIE_SECRET, "path": "/"}]);
        Ok(json!({"count": 1, "json": cookies.to_string()}))
    }
    async fn list_groups(&self) -> R {
        Ok(json!([{"id": "g1", "name": "airdrop"}]))
    }
    async fn list_proxies(&self) -> R {
        Ok(json!([proxy()]))
    }
    async fn check_proxy(&self, id: &str) -> R {
        self.record(json!(["checkProxy", id]));
        if id != "x1" {
            return Err(user("Không tìm thấy proxy"));
        }
        let mut p = proxy();
        p["lastStatus"] = json!("ok");
        p["lastIp"] = json!("1.2.3.4");
        p["lastCountry"] = json!("US");
        p["lastTimezone"] = json!("America/Chicago");
        p["lastCheckedAt"] = json!(1);
        Ok(p)
    }
    async fn capmonster_balance(&self) -> R {
        self.record(json!(["capmonsterBalance"]));
        Ok(json!(self.balance.lock().unwrap().unwrap_or(4.25)))
    }
    async fn solve_captcha(&self, task: Value, timeout_ms: Option<Value>) -> R {
        self.record(json!(["solveCaptcha", task, timeout_ms]));
        if task.as_object().is_none_or(|o| !o.contains_key("type")) {
            return Err(user("task phải là một đối tượng có trường \"type\""));
        }
        Ok(json!({"taskId": 9, "solution": {"token": "TOKEN-GIAI"}, "cost": 0.001}))
    }
}

/// Dựng máy chủ với token mặc định và cổng 0.
pub async fn start(core: Arc<FakeCore>) -> ApiServer {
    start_api_server(ApiServerOptions { public_host: None, core, token: token(), port: Some(0), on_error: None }).await.expect("start")
}

/// Như `start` nhưng có host công khai (qua Caddy) được chấp nhận.
pub async fn start_with_public_host(core: Arc<FakeCore>, public_host: Option<&str>) -> ApiServer {
    start_api_server(ApiServerOptions { public_host: public_host.map(str::to_string), core, token: token(), port: Some(0), on_error: None }).await.expect("start")
}

#[derive(Default)]
pub struct Req {
    /// None: dùng token mặc định; Some(None): không gửi token.
    pub token: Option<Option<String>>,
    pub body: Option<Value>,
    pub raw: Option<String>,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct Res {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub text: String,
    pub json: Value,
}

impl Res {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// HTTP/1.1 thô qua TcpStream để đặt được cả Host và Origin.
pub async fn http(port: u16, method: &str, path: &str, opts: Req) -> Res {
    let payload = opts.raw.clone().or_else(|| opts.body.as_ref().map(|b| b.to_string()));
    let tok = match &opts.token {
        None => Some(token()),
        Some(t) => t.clone(),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(t) = tok.filter(|t| !t.is_empty()) {
        headers.push(("authorization".into(), format!("Bearer {t}")));
    }
    if payload.is_some() {
        headers.push(("content-type".into(), "application/json".into()));
    }
    for (k, v) in &opts.headers {
        headers.retain(|(a, _)| !a.eq_ignore_ascii_case(k));
        headers.push((k.to_lowercase(), v.clone()));
    }
    if !headers.iter().any(|(k, _)| k == "host") {
        headers.push(("host".into(), format!("127.0.0.1:{port}")));
    }
    let mut head = format!("{method} {path} HTTP/1.1\r\nconnection: close\r\n");
    for (k, v) in &headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    let body = payload.unwrap_or_default();
    if !body.is_empty() {
        head.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    let mut data = head.into_bytes();
    data.extend_from_slice(body.as_bytes());
    // Máy chủ có thể đóng sớm (413): bỏ qua lỗi ghi và đọc.
    let _ = s.write_all(&data).await;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf).await;
    let split = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("phản hồi có đầu");
    let head = String::from_utf8_lossy(&buf[..split]).to_string();
    let text = String::from_utf8_lossy(&buf[split + 4..]).to_string();
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let headers = lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))).collect();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    Res { status, headers, text, json }
}
