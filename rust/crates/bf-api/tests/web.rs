//! Máy chủ web `bf server` trên Core thật (nhân giả), cổng 0, thư mục tạm.
mod support;
use bf_api::web::{start_web_server, NoAssets, WebServerOptions};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Arc;
use support::realcore::{real_core, COOKIE_NAME};

const PASSWORD: &str = "mat-khau-dai-du-12";

async fn start(public_host: Option<&str>, with_password: bool) -> (bf_api::server::ApiServer, std::path::PathBuf, tempfile::TempDir) {
    let (core, dir) = real_core().await;
    if with_password {
        bf_api::webauth::set_password(dir.path(), PASSWORD).unwrap();
    }
    let srv = start_web_server(WebServerOptions {
        core,
        token: "a".repeat(64),
        port: Some(0),
        public_host: public_host.map(String::from),
        data_dir: dir.path().to_path_buf(),
        assets: Arc::new(NoAssets),
    })
    .await
    .unwrap();
    (srv, dir.path().to_path_buf(), dir)
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap()
}

fn origin(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

fn url(port: u16, p: &str) -> String {
    format!("http://127.0.0.1:{port}{p}")
}

async fn login(c: &reqwest::Client, port: u16) -> String {
    let r = c.post(url(port, "/ui/login")).header("origin", origin(port)).json(&json!({"password": PASSWORD})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let sc = r.headers()["set-cookie"].to_str().unwrap().to_string();
    sc.split(';').next().unwrap().to_string()
}

async fn call(c: &reqwest::Client, port: u16, cookie: &str, method: &str, args: Value) -> Value {
    let r = c.post(url(port, "/ui/call")).header("origin", origin(port)).header("cookie", cookie).json(&json!({"method": method, "args": args})).send().await.unwrap();
    assert_eq!(r.status(), 200, "{method}");
    r.json::<Value>().await.unwrap()["result"].clone()
}

fn zip_with_manifest(version: &str) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    w.start_file("manifest.json", opt).unwrap();
    w.write_all(json!({"manifest_version": 3, "name": "Ví thử", "version": version}).to_string().as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

#[tokio::test]
async fn session_reports_state() {
    let (srv, _, _d) = start(None, false).await;
    let v: Value = client().get(url(srv.port, "/ui/session")).send().await.unwrap().json().await.unwrap();
    assert_eq!(v, json!({"loggedIn": false, "passwordSet": false}));
    srv.close().await;
}

#[tokio::test]
async fn no_password_returns_503() {
    let (srv, _, _d) = start(None, false).await;
    let r = client().post(url(srv.port, "/ui/call")).header("origin", origin(srv.port)).json(&json!({"method":"info","args":[]})).send().await.unwrap();
    assert_eq!(r.status(), 503);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"], "Chưa đặt mật khẩu: chạy bf server set-password");
    srv.close().await;
}

#[tokio::test]
async fn login_then_call_info() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let unauth = c.post(url(srv.port, "/ui/call")).header("origin", origin(srv.port)).json(&json!({"method":"info","args":[]})).send().await.unwrap();
    assert_eq!(unauth.status(), 401);
    let cookie = login(&c, srv.port).await;
    let r = c.post(url(srv.port, "/ui/call")).header("origin", origin(srv.port)).header("cookie", &cookie).json(&json!({"method":"info","args":[]})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert!(v["result"]["engineVersion"].is_string(), "{v}");
    let s: Value = c.get(url(srv.port, "/ui/session")).header("cookie", &cookie).send().await.unwrap().json().await.unwrap();
    assert_eq!(s, json!({"loggedIn": true, "passwordSet": true}));
    srv.close().await;
}

#[tokio::test]
async fn call_error_is_400() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let r = c.post(url(srv.port, "/ui/call")).header("origin", origin(srv.port)).header("cookie", &cookie).json(&json!({"method":"xoaHet","args":[]})).send().await.unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "Phương thức không hợp lệ: xoaHet");
    srv.close().await;
}

#[tokio::test]
async fn logout_clears_session() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let r = c.post(url(srv.port, "/ui/logout")).header("origin", origin(srv.port)).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.headers()["set-cookie"].to_str().unwrap().contains("Max-Age=0"));
    let after = c.post(url(srv.port, "/ui/call")).header("origin", origin(srv.port)).header("cookie", &cookie).json(&json!({"method":"info","args":[]})).send().await.unwrap();
    assert_eq!(after.status(), 401);
    srv.close().await;
}

#[tokio::test]
async fn csrf_wrong_or_missing_origin_rejected() {
    let (srv, _, _d) = start(Some("bf.example.com:9443"), true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    for o in [None, Some("https://evil.com"), Some("http://bf.example.com:9443")] {
        let mut rb = c.post(url(srv.port, "/ui/call")).header("cookie", &cookie).json(&json!({"method":"info","args":[]}));
        if let Some(o) = o {
            rb = rb.header("origin", o);
        }
        let r = rb.send().await.unwrap();
        assert_eq!(r.status(), 403, "{o:?}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "Origin không hợp lệ");
    }
    srv.close().await;
}

#[tokio::test]
async fn wrong_password_limited_after_five() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    for _ in 0..5 {
        let r = c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).json(&json!({"password":"sai-mat-khau-1234"})).send().await.unwrap();
        assert_eq!(r.status(), 401);
    }
    let r = c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).json(&json!({"password": PASSWORD})).send().await.unwrap();
    assert_eq!(r.status(), 429);
    srv.close().await;
}

#[tokio::test]
async fn forwarded_for_selects_limiter_bucket_and_proto_sets_secure() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    for _ in 0..5 {
        c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).header("x-forwarded-for", "9.9.9.9").json(&json!({"password":"sai-mat-khau-1234"})).send().await.unwrap();
    }
    let blocked = c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).header("x-forwarded-for", "1.1.1.1, 9.9.9.9").json(&json!({"password": PASSWORD})).send().await.unwrap();
    assert_eq!(blocked.status(), 429);
    // IP khác (phần tử cuối) không bị chặn, và https qua proxy thì cookie có Secure.
    let ok = c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).header("x-forwarded-for", "8.8.8.8").header("x-forwarded-proto", "https").json(&json!({"password": PASSWORD})).send().await.unwrap();
    assert_eq!(ok.status(), 200);
    assert!(ok.headers()["set-cookie"].to_str().unwrap().contains("Secure"));
    srv.close().await;
}

#[tokio::test]
async fn login_body_is_capped_and_long_password_rejected() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let big = c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).json(&json!({"password": "x".repeat(10_000)})).send().await.unwrap();
    assert_eq!(big.status(), 413);
    let long = c.post(url(srv.port, "/ui/login")).header("origin", origin(srv.port)).json(&json!({"password": "x".repeat(2000)})).send().await.unwrap();
    assert_eq!(long.status(), 401);
    srv.close().await;
}

#[tokio::test]
async fn bad_host_rejected_everywhere() {
    let (srv, _, _d) = start(None, true).await;
    for p in ["/", "/ui/session", "/v1/info"] {
        let r = client().get(url(srv.port, p)).header("host", "evil.com").send().await.unwrap();
        assert_eq!(r.status(), 403, "{p}");
    }
    srv.close().await;
}

#[tokio::test]
async fn v1_still_works_with_token() {
    let (srv, _, _d) = start(None, true).await;
    let r = client().get(url(srv.port, "/v1/info")).bearer_auth("a".repeat(64)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let r = client().get(url(srv.port, "/v1/info")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    srv.close().await;
}

#[tokio::test]
async fn static_has_security_headers_and_spa_fallback() {
    let (srv, _, _d) = start(None, true).await;
    let r = client().get(url(srv.port, "/ho-so/abc")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'self'"));
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    assert_eq!(r.headers()["referrer-policy"], "no-referrer");
    assert!(r.text().await.unwrap().contains("không kèm giao diện web"));
    let r = client().get(url(srv.port, "/missing.js")).send().await.unwrap();
    assert_eq!(r.status(), 404);
    srv.close().await;
}

#[tokio::test]
async fn sse_emits_change_after_call() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let mut ev = c.get(url(srv.port, "/ui/events")).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(ev.headers()["content-type"], "text/event-stream");
    assert_eq!(ev.headers()["cache-control"], "no-store");
    assert_eq!(ev.headers()["x-accel-buffering"], "no");
    call(&c, srv.port, &cookie, "createGroup", json!(["Nhóm A"])).await;
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), ev.chunk()).await.unwrap().unwrap().unwrap();
    assert!(String::from_utf8_lossy(&chunk).contains("event: change"));
    srv.close().await;
}

#[tokio::test]
async fn events_require_session() {
    let (srv, _, _d) = start(None, true).await;
    let r = client().get(url(srv.port, "/ui/events")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    srv.close().await;
}

#[tokio::test]
async fn extension_upload_validates_name_and_size() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let up = |name: &'static str, body: Vec<u8>| {
        c.post(url(srv.port, "/ui/extensions")).header("origin", origin(srv.port)).header("cookie", &cookie).header("x-file-name", name).body(body).send()
    };
    assert_eq!(up("x.exe", vec![0u8; 10]).await.unwrap().status(), 400);
    assert_eq!(up("x.zip", vec![0u8; 50 * 1024 * 1024 + 1]).await.unwrap().status(), 413);
    srv.close().await;
}

#[tokio::test]
async fn extension_upload_zip_adds_updates_and_cleans_tmp() {
    let (srv, data, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let r = c.post(url(srv.port, "/ui/extensions")).header("origin", origin(srv.port)).header("cookie", &cookie).header("x-file-name", "Ví.ZIP").body(zip_with_manifest("1.0")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let ext: Value = r.json().await.unwrap();
    let id = ext["id"].as_str().expect("có id").to_string();
    assert_eq!(ext["name"], "Ví thử");
    let list = call(&c, srv.port, &cookie, "listExtensions", json!([])).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    // PUT: cập nhật cùng extension.
    let r = c.put(url(srv.port, &format!("/ui/extensions/{id}"))).header("origin", origin(srv.port)).header("cookie", &cookie).header("x-file-name", "b.zip").body(zip_with_manifest("2.0")).send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    // File zip hỏng: lỗi của lõi (400) và vẫn dọn file tạm.
    let bad = c.post(url(srv.port, "/ui/extensions")).header("origin", origin(srv.port)).header("cookie", &cookie).header("x-file-name", "bad.zip").body("không phải zip").send().await.unwrap();
    assert_eq!(bad.status(), 400);
    let left: Vec<_> = std::fs::read_dir(data.join("tmp")).unwrap().collect();
    assert!(left.is_empty(), "file tạm còn sót: {left:?}");
    srv.close().await;
}

#[tokio::test]
async fn cookie_download_headers() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let p = call(&c, srv.port, &cookie, "createProfile", json!([{"name": "Hồ sơ #1"}])).await;
    let id = p["id"].as_str().unwrap();
    let r = c.get(url(srv.port, &format!("/ui/profiles/{id}/cookies.json"))).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "application/json");
    let cd = r.headers()["content-disposition"].to_str().unwrap().to_string();
    assert!(cd.starts_with("attachment; filename=\"cookies-"), "{cd}");
    assert!(cd.contains("filename*=UTF-8''cookies-"), "{cd}");
    assert!(cd.contains("%E1%BB%93"), "tên Unicode phải được mã hoá phần trăm: {cd}");
    assert_eq!(r.headers()["x-cookie-count"], "1");
    assert_eq!(r.headers()["cache-control"], "no-store");
    let body: Value = r.json().await.unwrap();
    assert_eq!(body[0]["name"], COOKIE_NAME);
    let missing = c.get(url(srv.port, "/ui/profiles/khong-co/cookies.json")).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(missing.status(), 404);
    srv.close().await;
}

#[tokio::test]
async fn api_info_reports_port_and_public_url() {
    let (srv, data, _d) = start(Some("bf.example.com"), true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let v: Value = c.get(url(srv.port, "/ui/api-info")).header("cookie", &cookie).send().await.unwrap().json().await.unwrap();
    assert_eq!(v["port"], srv.port);
    assert_eq!(v["publicUrl"], "https://bf.example.com");
    assert_eq!(v["tokenPath"], data.join("api-token").to_string_lossy().as_ref());
    srv.close().await;
}

#[tokio::test]
async fn concurrent_wrong_logins_are_limited_atomically() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let port = srv.port;
    let tasks: Vec<_> = (0..10)
        .map(|_| {
            let c = c.clone();
            tokio::spawn(async move { c.post(url(port, "/ui/login")).header("origin", origin(port)).json(&json!({"password":"sai-mat-khau-1234"})).send().await.unwrap().status().as_u16() })
        })
        .collect();
    let mut codes = Vec::new();
    for t in tasks {
        codes.push(t.await.unwrap());
    }
    assert_eq!(codes.iter().filter(|c| **c == 401).count(), 5, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 429).count(), 5, "{codes:?}");
    srv.close().await;
}

#[tokio::test]
async fn protected_get_routes_require_session() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    for p in ["/ui/api-info", "/ui/profiles/abc/cookies.json"] {
        let r = c.get(url(srv.port, p)).send().await.unwrap();
        assert_eq!(r.status(), 401, "{p}");
    }
    srv.close().await;
}

#[tokio::test]
async fn extension_put_without_origin_is_forbidden() {
    let (srv, _, _d) = start(None, true).await;
    let c = client();
    let cookie = login(&c, srv.port).await;
    let r = c.put(url(srv.port, "/ui/extensions/abc")).header("cookie", &cookie).header("x-file-name", "a.zip").body(zip_with_manifest("1.0")).send().await.unwrap();
    assert_eq!(r.status(), 403);
    srv.close().await;
}
