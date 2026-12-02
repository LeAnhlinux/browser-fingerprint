mod support;
use async_trait::async_trait;
use bf_api::cli::{run_cli, write_private_file, CliIo, USAGE};
use bf_api::client::{ApiClient, TokenSource};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::*;

#[derive(Default)]
struct Io {
    out: Mutex<Vec<String>>,
    err: Mutex<Vec<String>>,
    files: Mutex<HashMap<String, String>>,
}

#[async_trait]
impl CliIo for Io {
    fn out(&self, line: &str) {
        self.out.lock().unwrap().push(line.to_string());
    }
    fn err(&self, line: &str) {
        self.err.lock().unwrap().push(line.to_string());
    }
    async fn read_file(&self, path: &str) -> std::io::Result<String> {
        self.files.lock().unwrap().get(path).cloned().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
    }
    async fn write_file(&self, path: &str, data: &str) -> std::io::Result<()> {
        self.files.lock().unwrap().insert(path.to_string(), data.to_string());
        Ok(())
    }
}

struct Env {
    core: Arc<FakeCore>,
    server: Option<bf_api::server::ApiServer>,
    client: ApiClient,
    io: Io,
}

async fn env() -> Env {
    let core = FakeCore::new();
    let server = start(core.clone()).await;
    let client = ApiClient::new(TokenSource::Fixed(token()), server.port, Duration::from_secs(30));
    Env { core, server: Some(server), client, io: Io::default() }
}

impl Env {
    async fn run(&self, argv: &[&str]) -> i32 {
        self.io.out.lock().unwrap().clear();
        self.io.err.lock().unwrap().clear();
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        run_cli(&argv, &self.client, &self.io).await
    }
    fn out(&self) -> Vec<String> {
        self.io.out.lock().unwrap().clone()
    }
    fn err(&self) -> Vec<String> {
        self.io.err.lock().unwrap().clone()
    }
    fn out_json(&self) -> Value {
        serde_json::from_str(&self.out().join("\n")).unwrap()
    }
    fn file(&self, p: &str, data: &str) {
        self.io.files.lock().unwrap().insert(p.into(), data.into());
    }
    fn last_call(&self) -> Value {
        self.core.calls().last().unwrap().clone()
    }
}

#[tokio::test]
async fn captcha_balance_and_solve() {
    let e = env().await;
    assert_eq!(e.run(&["captcha", "balance"]).await, 0);
    assert_eq!(e.out(), ["Số dư CapMonster: $4.25"]);
    let task = r#"{"type":"TurnstileTask","websiteURL":"https://a.example","websiteKey":"k"}"#;
    assert_eq!(e.run(&["captcha", "solve", task, "--timeout", "60"]).await, 0);
    assert_eq!(e.last_call(), json!(["solveCaptcha", {"type": "TurnstileTask", "websiteURL": "https://a.example", "websiteKey": "k"}, 60000]));
    assert_eq!(e.out_json(), json!({"token": "TOKEN-GIAI"}));
    e.file("task.json", r#"{"type":"ImageToTextTask","body":"abc"}"#);
    assert_eq!(e.run(&["captcha", "solve", "@task.json", "--json"]).await, 0);
    let r = e.out_json();
    assert_eq!(r["taskId"], 9);
    assert_eq!(r["cost"], 0.001);
    assert_eq!(e.run(&["captcha", "solve", "{khong-phai-json"]).await, 2);
    assert_eq!(e.run(&["captcha", "solve", r#"{"type":"X"}"#, "--timeout", "abc"]).await, 2);
    assert_eq!(e.run(&["captcha", "solve", "{}"]).await, 1);
    assert!(e.err()[0].contains("trường \"type\""));
}

#[tokio::test]
async fn create_and_list() {
    let e = env().await;
    assert_eq!(e.run(&["create", "IG-01", "--group", "g1", "--timezone", "Asia/Tokyo"]).await, 0);
    assert_eq!(e.out(), ["p1"]);
    assert_eq!(e.core.calls()[0], json!(["createProfile", {"name": "IG-01", "groupId": "g1", "timezone": "Asia/Tokyo"}]));
    e.run(&["create", "FB-01", "--group", "none", "--proxy", "none"]).await;
    assert_eq!(e.core.calls()[1], json!(["createProfile", {"name": "FB-01", "groupId": null, "proxyId": null}]));
    assert_eq!(e.run(&["list"]).await, 0);
    assert_eq!(e.out(), ["p1\tIG-01\tsẵn sàng", "p2\tFB-01\tsẵn sàng"]);
    e.run(&["list", "--search", "FB"]).await;
    assert_eq!(e.out(), ["p2\tFB-01\tsẵn sàng"]);
    e.run(&["list", "--group", "none"]).await;
    assert_eq!(e.out(), ["p2\tFB-01\tsẵn sàng"]);
}

#[tokio::test]
async fn json_output_parses() {
    let e = env().await;
    e.run(&["create", "a"]).await;
    assert_eq!(e.run(&["list", "--json"]).await, 0);
    assert_eq!(e.out_json()[0]["id"], "p1");
    assert_eq!(e.out_json()[0]["name"], "a");
    e.run(&["show", "p1"]).await;
    assert_eq!(e.out_json()["name"], "a");
    e.run(&["create", "b", "--json"]).await;
    assert_eq!(e.out_json()["id"], "p2");
}

#[tokio::test]
async fn update_and_delete() {
    let e = env().await;
    e.run(&["create", "a"]).await;
    assert_eq!(e.run(&["update", "p1", "--name", "b", "--accept-lang", "en-US,en", "--notes", "ghi chú"]).await, 0);
    assert_eq!(e.last_call(), json!(["updateProfile", "p1", {"name": "b", "acceptLang": "en-US,en", "notes": "ghi chú"}]));
    assert_eq!(e.run(&["update", "p1"]).await, 2);
    assert_eq!(e.err()[0], "Chưa nêu thay đổi nào");
    assert_eq!(e.run(&["delete", "p1"]).await, 0);
    assert_eq!(e.out(), ["Đã xoá p1"]);
    assert_eq!(e.run(&["show", "p1"]).await, 1);
    assert_eq!(e.err(), ["Lỗi: Không tìm thấy hồ sơ"]);
}

#[tokio::test]
async fn start_and_stop() {
    let e = env().await;
    e.run(&["create", "a"]).await;
    assert_eq!(e.run(&["start", "p1", "--headless"]).await, 0);
    assert_eq!(e.out(), ["ws://127.0.0.1:9333/devtools/browser/abc"]);
    assert_eq!(e.last_call(), json!(["launch", "p1", {"headless": true}]));
    e.run(&["list"]).await;
    assert_eq!(e.out(), ["p1\ta\tđang chạy ẩn"]);
    e.run(&["start", "p1", "--json"]).await;
    let r = e.out_json();
    assert_eq!(r["profileId"], "p1");
    assert_eq!(r["cdpPort"], 9333);
    assert_eq!(e.run(&["stop", "p1"]).await, 0);
    assert_eq!(e.out(), ["Đã dừng p1"]);
}

#[tokio::test]
async fn cookies_export() {
    let e = env().await;
    e.run(&["create", "a"]).await;
    assert_eq!(e.run(&["cookies", "export", "p1", "-o", "/tmp/c.json"]).await, 0);
    assert_eq!(e.out(), ["Đã lưu 1 cookie vào /tmp/c.json"]);
    assert!(!e.out().join("").contains(COOKIE_SECRET));
    let saved: Value = serde_json::from_str(&e.io.files.lock().unwrap()["/tmp/c.json"]).unwrap();
    assert_eq!(saved, json!([{"domain": ".a.com", "name": "sid", "value": COOKIE_SECRET, "path": "/"}]));
    e.run(&["cookies", "export", "p1"]).await;
    assert_eq!(e.out_json().as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn cookies_import() {
    let e = env().await;
    e.run(&["create", "a"]).await;
    e.file("/tmp/in.txt", r#"[{"name":"x"}]"#);
    assert_eq!(e.run(&["cookies", "import", "p1", "/tmp/in.txt"]).await, 0);
    assert_eq!(*e.core.last_cookie_text.lock().unwrap(), r#"[{"name":"x"}]"#);
    assert_eq!(e.out(), ["Đã nhập 1 cookie; 0 bị từ chối; bỏ qua 0 cookie phiên; 0 lỗi phân tích"]);
    assert_eq!(e.run(&["cookies", "import", "p1", "/tmp/khong-co.txt"]).await, 1);
    assert_eq!(e.err()[0], "Lỗi: Không đọc được file /tmp/khong-co.txt");
}

#[tokio::test]
async fn groups_proxies_info() {
    let e = env().await;
    e.run(&["groups"]).await;
    assert_eq!(e.out(), ["g1\tairdrop"]);
    e.run(&["proxies"]).await;
    assert_eq!(e.out(), ["x1\thttp://proxy.example:8080\tchưa kiểm tra"]);
    assert_eq!(e.run(&["proxy", "check", "x1"]).await, 0);
    assert_eq!(e.out(), ["x1\thttp://proxy.example:8080\tsống · 1.2.3.4 · US · America/Chicago"]);
    assert_eq!(e.run(&["proxy", "check", "zz"]).await, 1);
    assert_eq!(e.err(), ["Lỗi: Không tìm thấy proxy"]);
    e.run(&["info"]).await;
    assert_eq!(e.out(), ["Nhân: 1.2.3 (đã cài)", "Hệ điều hành: macos", "API: v1"]);
}

#[tokio::test]
async fn usage_errors_exit_2() {
    let e = env().await;
    let cases: Vec<Vec<&str>> = vec![vec![], vec!["khong-co"], vec!["create"], vec!["start"], vec!["cookies"], vec!["cookies", "import", "p1"], vec!["list", "--khong-co"], vec!["proxy", "check"]];
    for argv in cases {
        assert_eq!(e.run(&argv).await, 2, "{argv:?}");
        assert!(e.err().join("\n").contains("Cách dùng: bf"), "{argv:?}");
    }
    assert!(e.core.calls().is_empty());
    assert_eq!(e.run(&["--help"]).await, 0);
    assert_eq!(e.out(), [USAGE]);
    assert!(USAGE.contains("  mcp  "));
}

#[tokio::test]
async fn app_not_running_exit_1() {
    let mut e = env().await;
    e.server.take().unwrap().close().await;
    assert_eq!(e.run(&["list"]).await, 1);
    assert_eq!(e.err(), ["Lỗi: Không kết nối được tới app. Hãy mở Browser Fingerprint trước (API chỉ chạy khi app đang mở)."]);
}

#[tokio::test]
async fn option_reader_forms() {
    let e = env().await;
    assert_eq!(e.run(&["create", "--name=X", "Y", "-ofile", "--group=g1"]).await, 0);
    assert_eq!(e.last_call(), json!(["createProfile", {"name": "Y", "groupId": "g1"}]));
    assert_eq!(e.run(&["cookies", "export", "p1", "-o", "a.json"]).await, 0);
    assert_eq!(e.run(&["cookies", "export", "p1", "-ob.json"]).await, 0);
    assert_eq!(e.run(&["cookies", "export", "p1", "--output=c.json"]).await, 0);
    assert!(["a.json", "b.json", "c.json"].iter().all(|f| e.io.files.lock().unwrap().contains_key(*f)));
    assert_eq!(e.run(&["create", "--name", "A", "--name", "B", "Z"]).await, 0);
    assert_eq!(e.last_call(), json!(["createProfile", {"name": "Z"}]));
    assert_eq!(e.run(&["create", "--", "-x"]).await, 0);
    assert_eq!(e.last_call(), json!(["createProfile", {"name": "-x"}]));
    assert_eq!(e.run(&["create", "-"]).await, 0);
    assert_eq!(e.run(&["-h"]).await, 0);
    for argv in [vec!["list", "--json=1"], vec!["list", "--xyz"], vec!["create", "a", "--name"], vec!["create", "a", "--name", "--json"], vec!["list", "-x"]] {
        assert_eq!(e.run(&argv).await, 2, "{argv:?}");
        assert_eq!(e.err()[0], "Tuỳ chọn không hợp lệ", "{argv:?}");
    }
}

#[cfg(unix)]
#[test]
fn write_private_file_overwrites_with_0600() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cookies.json");
    std::fs::write(&file, "cu").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_private_file(&file, "moi").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "moi");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
}

#[cfg(unix)]
#[test]
fn write_private_file_new_leaves_no_temp() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("moi.json");
    write_private_file(&file, "x").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["moi.json"]);
}

#[test]
fn write_private_file_error_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    assert!(write_private_file(&dir.path().join("khong-co").join("a.json"), "x").is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn whole_number_balance_prints_like_js() {
    let e = env().await;
    *e.core.balance.lock().unwrap() = Some(4.0);
    assert_eq!(e.run(&["captcha", "balance"]).await, 0);
    assert_eq!(e.out(), ["Số dư CapMonster: $4"]);
    assert_eq!(e.run(&["captcha", "balance", "--json"]).await, 0);
    assert_eq!(e.out(), ["{\n  \"balance\": 4\n}"]);
    *e.core.balance.lock().unwrap() = Some(4.25);
    e.run(&["captcha", "balance"]).await;
    assert_eq!(e.out(), ["Số dư CapMonster: $4.25"]);
}
