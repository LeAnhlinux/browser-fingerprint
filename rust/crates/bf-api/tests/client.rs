mod support;
use bf_api::client::{ApiClient, ApiError, TokenSource, client_from_env};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const LONG: Duration = Duration::from_secs(30);

fn client(port: u16) -> ApiClient {
    ApiClient::new(TokenSource::Fixed(token()), port, LONG)
}

fn names(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect()
}

async fn failure(r: impl std::future::Future<Output = Result<Value, ApiError>>) -> ApiError {
    r.await.expect_err("phải lỗi")
}

#[tokio::test]
async fn profile_operations() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let c = client(s.port);
    let info = c.info().await.unwrap();
    assert_eq!(info["engineVersion"], "1.2.3");
    assert_eq!(info["apiVersion"], 1);
    let p = c.create_profile(&json!({"name": "IG-01", "groupId": "g1"})).await.unwrap();
    assert_eq!(p["id"], "p1");
    assert_eq!(p["name"], "IG-01");
    c.create_profile(&json!({"name": "FB-01"})).await.unwrap();
    assert_eq!(names(&c.list_profiles(None, None).await.unwrap()), ["IG-01", "FB-01"]);
    assert_eq!(names(&c.list_profiles(Some("IG"), None).await.unwrap()), ["IG-01"]);
    assert_eq!(names(&c.list_profiles(None, Some(None)).await.unwrap()), ["FB-01"]);
    assert_eq!(names(&c.list_profiles(None, Some(Some("g1"))).await.unwrap()), ["IG-01"]);
    assert_eq!(c.get_profile("p1").await.unwrap()["name"], "IG-01");
    assert_eq!(c.update_profile("p1", &json!({"name": "IG-02"})).await.unwrap()["name"], "IG-02");
    let run = c.start_profile("p1", Some(true)).await.unwrap();
    assert_eq!(run["cdpUrl"], "ws://127.0.0.1:9333/devtools/browser/abc");
    assert_eq!(run["headless"], true);
    c.stop_profile("p1").await.unwrap();
    assert!(c.get_profile("p1").await.unwrap()["run"].is_null());
    c.delete_profile("p1").await.unwrap();
    assert_eq!(failure(c.get_profile("p1")).await.status, 404);
    s.close().await;
}

#[tokio::test]
async fn cookies_groups_proxies() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let c = client(s.port);
    c.create_profile(&json!({"name": "a"})).await.unwrap();
    assert_eq!(
        c.export_cookies("p1").await.unwrap(),
        json!({"count": 1, "cookies": [{"domain": ".a.com", "name": "sid", "value": COOKIE_SECRET, "path": "/"}]})
    );
    assert_eq!(c.import_cookies("p1", "[{\"name\":\"x\"}]").await.unwrap()["imported"], 1);
    assert_eq!(*core.last_cookie_text.lock().unwrap(), "[{\"name\":\"x\"}]");
    assert_eq!(c.list_groups().await.unwrap(), json!([{"id": "g1", "name": "airdrop"}]));
    assert_eq!(c.list_proxies().await.unwrap()[0]["id"], "x1");
    assert_eq!(c.check_proxy("x1").await.unwrap()["lastStatus"], "ok");
    s.close().await;
}

#[tokio::test]
async fn captcha_calls() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let c = client(s.port);
    assert_eq!(c.captcha_balance().await.unwrap()["balance"], 4.25);
    let r = c.solve_captcha(&json!({"type": "X"}), Some(5000)).await.unwrap();
    assert_eq!(r["taskId"], 9);
    assert!(core.calls().contains(&json!(["solveCaptcha", {"type": "X"}, 5000])));
    s.close().await;
}

#[tokio::test]
async fn app_errors_become_api_error() {
    let s = start(FakeCore::new()).await;
    let c = client(s.port);
    let e = failure(c.create_profile(&json!({"name": ""}))).await;
    assert_eq!((e.status, e.message.as_str()), (400, "Tên hồ sơ không được để trống"));
    let e = failure(c.check_proxy("zz")).await;
    assert_eq!((e.status, e.message.as_str()), (404, "Không tìm thấy proxy"));
    let wrong = ApiClient::new(TokenSource::Fixed("b".repeat(64)), s.port, LONG);
    let e = failure(wrong.info()).await;
    assert_eq!((e.status, e.message.as_str()), (401, "Thiếu hoặc sai token"));
    s.close().await;
}

#[tokio::test]
async fn profile_id_is_percent_encoded() {
    let s = start(FakeCore::new()).await;
    let c = client(s.port);
    assert_eq!(failure(c.get_profile("a/b c?d")).await.status, 404);
    assert_eq!(failure(c.get_profile("../info")).await.status, 404);
    s.close().await;
}

#[tokio::test]
async fn app_not_running() {
    let s = start(FakeCore::new()).await;
    let c = client(s.port);
    s.close().await;
    let e = failure(c.info()).await;
    assert_eq!(e.status, 0);
    assert_eq!(e.message, "Không kết nối được tới app. Hãy mở Browser Fingerprint trước (API chỉ chạy khi app đang mở).");
}

#[tokio::test]
async fn redirect_is_bad_reply_and_never_followed() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let hits: Arc<Mutex<Vec<String>>> = Arc::default();
    let h = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { return };
            let h = h.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
                h.lock().unwrap().push(path);
                let res = format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/duoc-chuyen-huong\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = sock.write_all(res.as_bytes()).await;
            });
        }
    });
    let e = failure(client(port).info()).await;
    assert_eq!((e.status, e.message.as_str()), (0, "Máy chủ API trả lời không hợp lệ"));
    assert_eq!(*hits.lock().unwrap(), vec!["/v1/info".to_string()]);
}

#[tokio::test]
async fn silent_server_times_out() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            held.push(s);
        }
    });
    let c = ApiClient::new(TokenSource::Fixed(token()), port, Duration::from_millis(300));
    let e = failure(c.info()).await;
    assert_eq!((e.status, e.message.as_str()), (0, "App không trả lời kịp thời gian"));
}

#[tokio::test]
async fn token_reader_called_per_request() {
    let s = start(FakeCore::new()).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let k = calls.clone();
    let reader = TokenSource::Reader(Arc::new(move || {
        if k.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("Không đọc được token của API tại /x".to_string())
        } else {
            Ok(token())
        }
    }));
    let c = ApiClient::new(reader, s.port, LONG);
    let e = failure(c.info()).await;
    assert_eq!((e.status, e.message.as_str()), (0, "Không đọc được token của API tại /x"));
    assert_eq!(c.info().await.unwrap()["apiVersion"], 1);
    c.info().await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    s.close().await;
}

#[tokio::test]
async fn client_from_env_reads_port_and_token_file() {
    let s = start(FakeCore::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("api-token");
    let (port, f) = (s.port.to_string(), file.to_string_lossy().to_string());
    let env = move |k: &str| match k {
        "BF_API_PORT" => Some(port.clone()),
        "BF_API_TOKEN_FILE" => Some(f.clone()),
        _ => None,
    };
    let c = client_from_env(&env).unwrap();
    assert!(failure(c.info()).await.message.contains("Không đọc được token của API"));
    std::fs::write(&file, token()).unwrap();
    assert_eq!(c.info().await.unwrap()["apiVersion"], 1);
    // Khác Node: chỉ nhận số nguyên thập phân thuần ("8080.0" hay " 80" bị từ chối).
    for bad in ["abc", "0", "70000", "1.5", "8080.0", " 80"] {
        let e = |k: &str| (k == "BF_API_PORT").then(|| bad.to_string());
        assert_eq!(client_from_env(&e).err().as_deref(), Some("BF_API_PORT không hợp lệ"), "{bad}");
    }
    s.close().await;
}
