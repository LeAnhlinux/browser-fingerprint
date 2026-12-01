mod support;
use bf_api::client::{ApiClient, TokenSource};
use bf_api::mcp::{read_cookie_file, serve_stdio, tool_names, McpHandler, MAX_COOKIE_FILE_BYTES};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use support::*;

struct Fx {
    core: Arc<FakeCore>,
    server: bf_api::server::ApiServer,
    tmp: tempfile::TempDir,
    files_dir: PathBuf,
    h: McpHandler,
}

async fn fx() -> Fx {
    let core = FakeCore::new();
    let server = start(core.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let files_dir = tmp.path().join("mcp-files");
    let client = ApiClient::new(TokenSource::Fixed(token()), server.port, Duration::from_secs(30));
    let h = McpHandler { client, files_dir: files_dir.clone() };
    Fx { core, server, tmp, files_dir, h }
}

impl Fx {
    async fn rpc(&self, method: &str, params: Option<Value>) -> Value {
        let mut m = json!({"jsonrpc": "2.0", "id": 1, "method": method});
        if let Some(p) = params {
            m["params"] = p;
        }
        self.h.handle(m).await.expect("có phản hồi")
    }
    async fn call(&self, name: &str, args: Value) -> (String, bool, Value) {
        let res = self.rpc("tools/call", Some(json!({"name": name, "arguments": args}))).await;
        assert!(res.get("error").is_none(), "{res}");
        let text = res["result"]["content"][0]["text"].as_str().unwrap().to_string();
        let data = serde_json::from_str(&text).unwrap_or(Value::Null);
        (text, res["result"]["isError"] == true, data)
    }
    fn calls_named(&self, names: &[&str]) -> Vec<Value> {
        self.core.calls().into_iter().filter(|c| names.contains(&c[0].as_str().unwrap())).collect()
    }
}

fn is_err(r: &(String, bool, Value), text: &str) {
    assert!(r.1, "phải là isError: {}", r.0);
    assert_eq!(r.0, text);
}

#[tokio::test]
async fn protocol_initialize() {
    let f = fx().await;
    let r = f.rpc("initialize", Some(json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}))).await;
    assert_eq!(r["jsonrpc"], "2.0");
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(r["result"]["capabilities"], json!({"tools": {}}));
    assert_eq!(r["result"]["serverInfo"]["name"], "browser-fingerprint");
    assert_eq!(r["result"]["serverInfo"]["version"], "0.1.0");
    assert!(r["result"]["instructions"].as_str().unwrap().starts_with("Điều khiển app Browser Fingerprint"));
    assert_eq!(f.rpc("initialize", Some(json!({"protocolVersion": "2099-01-01"}))).await["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(f.rpc("initialize", None).await["result"]["protocolVersion"], "2025-06-18");
    f.server.close().await;
}

#[tokio::test]
async fn protocol_ping_and_notifications() {
    let f = fx().await;
    assert_eq!(f.rpc("ping", None).await["result"], json!({}));
    assert!(f.h.handle(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await.is_none());
    assert!(f.h.handle(json!({"jsonrpc": "2.0", "method": "notifications/khong-biet", "params": {}})).await.is_none());
    assert!(f.h.handle(json!({"jsonrpc": "2.0", "id": 9, "result": {}})).await.is_none());
    f.server.close().await;
}

#[tokio::test]
async fn protocol_errors() {
    let f = fx().await;
    assert_eq!(f.rpc("resources/list", None).await["error"]["code"], -32601);
    let r = f.h.handle(json!({"id": 1, "method": "ping"})).await.unwrap();
    assert_eq!((r["jsonrpc"].clone(), r["id"].clone(), r["error"]["code"].clone()), (json!("2.0"), json!(1), json!(-32600)));
    let r = f.h.handle(json!("xin chào")).await.unwrap();
    assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (Value::Null, json!(-32600)));
    let r = f.h.handle(json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}])).await.unwrap();
    assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (Value::Null, json!(-32600)));
    assert_eq!(f.rpc("tools/call", Some(json!({"name": "khong_co", "arguments": {}}))).await["error"]["code"], -32602);
    assert_eq!(f.rpc("tools/call", Some(json!({"arguments": {}}))).await["error"]["code"], -32602);
    f.server.close().await;
}

#[tokio::test]
async fn tools_list() {
    let f = fx().await;
    let r = f.rpc("tools/list", None).await;
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, tool_names());
    assert_eq!(tool_names(), vec![
        "list_profiles", "get_profile", "create_profile", "update_profile", "delete_profile", "start_profile", "stop_profile",
        "import_cookies", "export_cookies", "list_groups", "list_proxies", "check_proxy", "captcha_balance", "solve_captcha",
    ]);
    for t in tools {
        let name = t["name"].as_str().unwrap();
        assert!(t["description"].as_str().unwrap().chars().count() > 20, "{name}");
        assert_eq!(t["inputSchema"]["type"], "object", "{name}");
        for req in t["inputSchema"]["required"].as_array().into_iter().flatten() {
            assert!(t["inputSchema"]["properties"].get(req.as_str().unwrap()).is_some(), "{name}");
        }
    }
    let by = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap();
    assert_eq!(by("delete_profile")["annotations"]["destructiveHint"], true);
    assert_eq!(by("list_profiles")["annotations"]["readOnlyHint"], true);
    assert!(by("create_profile").get("annotations").is_none());
    f.server.close().await;
}

#[tokio::test]
async fn profile_lifecycle() {
    let f = fx().await;
    let created = f.call("create_profile", json!({"name": "IG-01", "groupId": "g1", "timezone": "Asia/Tokyo"})).await;
    assert_eq!(created.2["id"], "p1");
    assert_eq!(created.2["name"], "IG-01");
    assert_eq!(f.core.calls()[0], json!(["createProfile", {"name": "IG-01", "groupId": "g1", "timezone": "Asia/Tokyo"}]));
    assert_eq!(f.call("list_profiles", json!({})).await.2.as_array().unwrap().len(), 1);
    assert_eq!(f.call("list_profiles", json!({"search": "khong-khop"})).await.2, json!([]));
    assert_eq!(f.call("get_profile", json!({"id": "p1"})).await.2["name"], "IG-01");
    assert_eq!(f.call("update_profile", json!({"id": "p1", "name": "IG-02", "proxyId": null})).await.2["name"], "IG-02");
    assert_eq!(f.core.calls().last().unwrap(), &json!(["updateProfile", "p1", {"name": "IG-02", "proxyId": null}]));
    let started = f.call("start_profile", json!({"id": "p1", "headless": true})).await;
    assert_eq!(started.2["cdpUrl"], "ws://127.0.0.1:9333/devtools/browser/abc");
    assert_eq!(started.2["headless"], true);
    assert_eq!(f.call("stop_profile", json!({"id": "p1"})).await.2, json!({"ok": true}));
    assert_eq!(f.call("delete_profile", json!({"id": "p1"})).await.2, json!({"ok": true}));
    f.server.close().await;
}

#[tokio::test]
async fn tool_errors_are_results() {
    let f = fx().await;
    is_err(&f.call("get_profile", json!({"id": "zz"})).await, "Không tìm thấy hồ sơ");
    is_err(&f.call("get_profile", json!({})).await, "Thiếu tham số: id");
    is_err(&f.call("create_profile", json!({"name": 5})).await, "Thiếu tham số: name");
    is_err(&f.call("start_profile", json!({"id": "zz", "headless": "có"})).await, "Tham số headless phải là true hoặc false");
    is_err(&f.call("create_profile", json!({"name": "a", "seed": 1})).await, "Tham số không được hỗ trợ: seed");
    let r = f.rpc("tools/call", Some(json!({"name": "list_groups", "arguments": 5}))).await;
    assert_eq!(r["result"]["content"][0]["text"], "arguments phải là một đối tượng");
    assert_eq!(r["result"]["isError"], true);
    // Không có arguments: coi như {}.
    let r = f.rpc("tools/call", Some(json!({"name": "list_groups"}))).await;
    assert!(r["result"].get("isError").is_none());
    f.server.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn files_dir_created_0700_and_tightened() {
    use std::os::unix::fs::PermissionsExt;
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    assert!(!f.files_dir.exists());
    f.call("export_cookies", json!({"id": "p1", "fileName": "a.json"})).await;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&f.files_dir), 0o700);
    std::fs::set_permissions(&f.files_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    f.call("export_cookies", json!({"id": "p1", "fileName": "b.json"})).await;
    assert_eq!(mode(&f.files_dir), 0o700);
    f.server.close().await;
}

#[tokio::test]
async fn export_cookies_writes_file() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    let target = f.files_dir.join("out.json");
    let res = f.call("export_cookies", json!({"id": "p1", "fileName": "out.json"})).await;
    assert_eq!(res.2, json!({"count": 1, "filePath": target.to_string_lossy()}));
    assert!(!res.0.contains(COOKIE_SECRET));
    assert!(std::fs::read_to_string(&target).unwrap().contains(COOKIE_SECRET));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
    }
    is_err(&f.call("export_cookies", json!({"id": "p1"})).await, "Thiếu tham số: fileName");
    is_err(&f.call("export_cookies", json!({"id": "p1", "fileName": 5})).await, "Thiếu tham số: fileName");
    f.server.close().await;
}

#[tokio::test]
async fn export_cookies_does_not_overwrite() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    std::fs::create_dir_all(&f.files_dir).unwrap();
    let p = f.files_dir.join("co-san.json");
    std::fs::write(&p, "noi dung cu").unwrap();
    let res = f.call("export_cookies", json!({"id": "p1", "fileName": "co-san.json"})).await;
    is_err(&res, &format!("File đã tồn tại, hãy chọn tên khác: {}", p.display()));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "noi dung cu");
    assert!(f.calls_named(&["exportCookies"]).is_empty());
    f.server.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn export_cookies_does_not_follow_links() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    std::fs::create_dir_all(&f.files_dir).unwrap();
    let outside = f.tmp.path().join("ngoai.json");
    std::os::unix::fs::symlink(&outside, f.files_dir.join("link.json")).unwrap();
    assert!(f.call("export_cookies", json!({"id": "p1", "fileName": "link.json"})).await.1);
    assert!(!outside.exists());
    assert!(f.calls_named(&["exportCookies"]).is_empty());
    f.server.close().await;
}

#[tokio::test]
async fn export_cookies_app_error_leaves_no_file() {
    let f = fx().await;
    is_err(&f.call("export_cookies", json!({"id": "khong-co", "fileName": "x.json"})).await, "Không tìm thấy hồ sơ");
    assert!(!f.files_dir.join("x.json").exists());
    assert_eq!(std::fs::read_dir(&f.files_dir).unwrap().count(), 0);
    f.server.close().await;
}

#[tokio::test]
async fn bad_file_names_rejected_without_calling_app() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    let long = "a".repeat(101);
    let bad = [
        "../x.json", "a/b.json", "/etc/passwd", "/tmp/abs.json", "..", ".", ".an.json", "a\\b.json", "C:\\x.json", "a..\\x", &long, "",
        "co khoang.json", "a\nb.json", "a\0b.json", "tên.json", "a:stream", "ket-thuc-cham.", "con", "NUL.json", "com1.txt", "LPT9",
    ];
    for name in bad {
        for tool in ["export_cookies", "import_cookies"] {
            let (text, err, _) = f.call(tool, json!({"id": "p1", "fileName": name})).await;
            assert!(err, "{tool} {name:?}");
            assert!(text.starts_with("fileName không hợp lệ") || text.starts_with("Thiếu tham số: fileName"), "{tool} {name:?}: {text}");
        }
    }
    assert!(f.calls_named(&["exportCookies", "importCookies"]).is_empty());
    assert!(!f.files_dir.exists());
    assert_eq!(std::fs::read_dir(f.tmp.path()).unwrap().count(), 0);
    f.server.close().await;
}

#[tokio::test]
async fn bad_file_name_message_is_verbatim() {
    let f = fx().await;
    let r = f.call("export_cookies", json!({"id": "p1", "fileName": "../x"})).await;
    is_err(&r, "fileName không hợp lệ: chỉ là tên file (1-100 ký tự gồm chữ, số, dấu chấm, gạch ngang, gạch dưới), không bắt đầu hoặc kết thúc bằng dấu chấm, không phải đường dẫn");
    f.server.close().await;
}

#[tokio::test]
async fn valid_boundary_file_names_accepted() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    for name in ["a", "a.b-c_d.json", &"x".repeat(100), "console.json", "a..b"] {
        assert!(!f.call("export_cookies", json!({"id": "p1", "fileName": name})).await.1, "{name}");
    }
    f.server.close().await;
}

#[tokio::test]
async fn import_cookies_reads_file() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    std::fs::create_dir_all(&f.files_dir).unwrap();
    std::fs::write(f.files_dir.join("in.json"), format!(r#"[{{"name":"sid","value":"{COOKIE_SECRET}"}}]"#)).unwrap();
    let res = f.call("import_cookies", json!({"id": "p1", "fileName": "in.json"})).await;
    assert_eq!((res.2["imported"].clone(), res.2["failed"].clone()), (json!(1), json!(0)));
    assert!(!res.0.contains(COOKIE_SECRET));
    assert!(f.core.last_cookie_text.lock().unwrap().contains(COOKIE_SECRET));
    let missing = f.files_dir.join("khong-co.json");
    is_err(&f.call("import_cookies", json!({"id": "p1", "fileName": "khong-co.json"})).await, &format!("Không đọc được file: {}", missing.display()));
    is_err(&f.call("import_cookies", json!({"id": "p1"})).await, "Thiếu tham số: fileName");
    f.server.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn import_cookies_rejects_symlink() {
    let f = fx().await;
    f.call("create_profile", json!({"name": "a"})).await;
    std::fs::create_dir_all(&f.files_dir).unwrap();
    let outside = f.tmp.path().join("ngoai.json");
    std::fs::write(&outside, format!(r#"[{{"name":"sid","value":"{COOKIE_SECRET}"}}]"#)).unwrap();
    let link = f.files_dir.join("link.json");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    is_err(&f.call("import_cookies", json!({"id": "p1", "fileName": "link.json"})).await, &format!("Không đọc được file: {}", link.display()));
    assert!(!f.core.last_cookie_text.lock().unwrap().contains(COOKIE_SECRET));
    assert!(f.calls_named(&["importCookies"]).is_empty());
    f.server.close().await;
}

#[tokio::test]
async fn groups_and_proxies() {
    let f = fx().await;
    assert_eq!(f.call("list_groups", json!({})).await.2, json!([{"id": "g1", "name": "airdrop"}]));
    let p = f.call("list_proxies", json!({})).await.2;
    assert_eq!((p[0]["id"].clone(), p[0]["hasPassword"].clone()), (json!("x1"), json!(true)));
    assert_eq!(f.call("check_proxy", json!({"id": "x1"})).await.2["lastStatus"], "ok");
    is_err(&f.call("check_proxy", json!({"id": "zz"})).await, "Không tìm thấy proxy");
    f.server.close().await;
}

#[tokio::test]
async fn capmonster_tools() {
    let f = fx().await;
    assert_eq!(f.call("captcha_balance", json!({})).await.2, json!({"balance": 4.25}));
    let task = json!({"type": "TurnstileTask", "websiteURL": "https://a.example", "websiteKey": "k"});
    let r = f.call("solve_captcha", json!({"task": task, "timeoutSeconds": 60})).await;
    assert_eq!(r.2, json!({"taskId": 9, "solution": {"token": "TOKEN-GIAI"}, "cost": 0.001}));
    assert_eq!(f.core.calls().last().unwrap(), &json!(["solveCaptcha", task, 60_000]));
    is_err(&f.call("solve_captcha", json!({"task": "x"})).await, "Thiếu tham số: task (đối tượng)");
    is_err(&f.call("solve_captcha", json!({"task": task, "timeoutSeconds": 1.5})).await, "timeoutSeconds phải là số nguyên");
    is_err(&f.call("solve_captcha", json!({"task": task, "timeoutSeconds": "9"})).await, "timeoutSeconds phải là số nguyên");
    f.server.close().await;
}

#[tokio::test]
async fn whole_number_floats_print_like_js() {
    let f = fx().await;
    *f.core.balance.lock().unwrap() = Some(4.0);
    assert_eq!(f.call("captcha_balance", json!({})).await.0, "{\n  \"balance\": 4\n}");
    f.server.close().await;
}

#[tokio::test]
async fn app_not_running_gives_guidance_and_server_survives() {
    let f = fx().await;
    let Fx { core, server, tmp, files_dir, h } = f;
    server.close().await;
    // Cổng của máy chủ đã đóng; máy chủ thay thế chỉ để thoả cấu trúc.
    let f = Fx { core, server: start(FakeCore::new()).await, tmp, files_dir, h };
    let res = f.call("list_profiles", json!({})).await;
    assert!(res.1);
    assert!(res.0.contains("Hãy mở Browser Fingerprint trước"));
    assert_eq!(f.rpc("ping", None).await["result"], json!({}));
}

#[tokio::test]
async fn stdio_lines_in_order() {
    let f = fx().await;
    let mut input = String::new();
    input += &format!("{}\n", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}));
    input += &format!("{}\n", json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    input += "\n";
    input += "đây không phải JSON\n";
    input += &format!("{}\r\n", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let mut out: Vec<u8> = Vec::new();
    serve_stdio(&f.h, input.as_bytes(), &mut out).await.unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.ends_with('\n'));
    let lines: Vec<&str> = text.lines().collect();
    let replies: Vec<Value> = lines.iter().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.iter().map(|r| r["id"].clone()).collect::<Vec<_>>(), vec![json!(1), Value::Null, json!(2)]);
    assert_eq!(replies[1]["error"]["code"], -32700);
    assert_eq!(replies[1]["error"]["message"], "Parse error");
    assert_eq!(replies[2]["result"]["tools"].as_array().unwrap().len(), tool_names().len());
    f.server.close().await;
}

#[tokio::test]
async fn read_cookie_file_small_and_limit() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a.json");
    std::fs::write(&a, r#"[{"name":"sid"}]"#).unwrap();
    assert_eq!(read_cookie_file(&a).await.unwrap(), r#"[{"name":"sid"}]"#);
    std::fs::OpenOptions::new().write(true).open(&a).unwrap().set_len(MAX_COOKIE_FILE_BYTES).unwrap();
    assert_eq!(read_cookie_file(&a).await.unwrap().len() as u64, MAX_COOKIE_FILE_BYTES);
}

#[tokio::test]
async fn read_cookie_file_rejects_dir_missing_big() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("d")).unwrap();
    assert!(read_cookie_file(&d.path().join("d")).await.is_err());
    assert!(read_cookie_file(&d.path().join("khong-co")).await.is_err());
    let big = d.path().join("big.json");
    std::fs::write(&big, "").unwrap();
    std::fs::OpenOptions::new().write(true).open(&big).unwrap().set_len(MAX_COOKIE_FILE_BYTES + 1).unwrap();
    assert!(read_cookie_file(&big).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn read_cookie_file_rejects_devices_and_fifo_immediately() {
    let d = tempfile::tempdir().unwrap();
    let run = async {
        assert!(read_cookie_file(Path::new("/dev/zero")).await.is_err());
        let fifo = d.path().join("f");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } == 0 {
            assert!(read_cookie_file(&fifo).await.is_err());
        }
    };
    tokio::time::timeout(Duration::from_secs(3), run).await.expect("không được treo");
}

#[tokio::test]
async fn import_cookies_directory_name_gives_fixed_error() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("d")).unwrap();
    let client = ApiClient::new(TokenSource::Fixed(token()), 1, Duration::from_secs(1));
    let h = McpHandler { client, files_dir: d.path().to_path_buf() };
    let res = h.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "import_cookies", "arguments": {"id": "p1", "fileName": "d"}}})).await.unwrap();
    assert_eq!(res["result"]["isError"], true);
    assert_eq!(res["result"]["content"][0]["text"], format!("Không đọc được file: {}", d.path().join("d").display()));
}
