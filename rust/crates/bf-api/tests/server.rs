mod support;
use serde_json::json;
use support::*;

fn hdr(k: &str, v: &str) -> (String, String) {
    (k.to_string(), v.to_string())
}

fn no_cors(r: &Res) -> bool {
    !r.headers.iter().any(|(k, _)| k.starts_with("access-control"))
}

// 'chỉ nghe trên 127.0.0.1'
#[tokio::test]
async fn listens_on_loopback_only() {
    let s = start(FakeCore::new()).await;
    assert_eq!(s.address, "127.0.0.1");
    assert!(s.port > 0);
    s.close().await;
}

// 'thiếu token, sai token hoặc sai kiểu xác thực: 401 và lõi không được gọi'
#[tokio::test]
async fn bad_token_is_401_and_core_untouched() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let bad = format!("Bearer {}", "b".repeat(64));
    let cases: Vec<Vec<(String, String)>> = vec![
        vec![],
        vec![hdr("authorization", &bad)],
        vec![hdr("authorization", &format!("Basic {}", token()))],
        vec![hdr("authorization", &token())],
        vec![hdr("authorization", "Bearer ")],
    ];
    for headers in cases {
        let r = http(s.port, "POST", "/v1/profiles", Req { token: Some(None), body: Some(json!({"name": "a"})), headers: headers.clone(), ..Default::default() }).await;
        assert_eq!(r.status, 401, "{headers:?}");
        assert_eq!(r.json, json!({"error": "Thiếu hoặc sai token"}));
        assert_eq!(r.header("www-authenticate"), Some("Bearer"));
        assert!(!r.text.contains(&token()));
    }
    assert!(core.calls().is_empty());
    s.close().await;
}

// 'Host lạ bị từ chối 403 kể cả khi token đúng; localhost được nhận'
#[tokio::test]
async fn foreign_host_is_403_localhost_ok() {
    let s = start(FakeCore::new()).await;
    let p = s.port;
    for host in ["evil.example".to_string(), format!("evil.example:{p}"), "127.0.0.1".to_string(), format!("127.0.0.1:{}", p as u32 + 1)] {
        let r = http(p, "GET", "/v1/info", Req { headers: vec![hdr("host", &host)], ..Default::default() }).await;
        assert_eq!(r.status, 403, "{host}");
        assert_eq!(r.json, json!({"error": "Host không hợp lệ"}));
    }
    for host in [format!("localhost:{p}"), format!("LOCALHOST:{p}")] {
        let r = http(p, "GET", "/v1/info", Req { headers: vec![hdr("host", &host)], ..Default::default() }).await;
        assert_eq!(r.status, 200, "{host}");
    }
    s.close().await;
}

// 'request có Origin bị từ chối 403 kể cả khi token đúng, và không bao giờ có header CORS'
#[tokio::test]
async fn origin_is_403_and_no_cors() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let p = s.port;
    for origin in ["https://evil.example".to_string(), format!("http://127.0.0.1:{p}"), "null".to_string()] {
        let r = http(p, "POST", "/v1/profiles", Req { body: Some(json!({"name": "a"})), headers: vec![hdr("origin", &origin)], ..Default::default() }).await;
        assert_eq!(r.status, 403, "{origin}");
        assert_eq!(r.json, json!({"error": "Không nhận yêu cầu từ trang web"}));
        assert!(no_cors(&r));
    }
    let pre = http(p, "OPTIONS", "/v1/profiles", Req { token: Some(None), headers: vec![hdr("origin", "https://evil.example"), hdr("access-control-request-method", "POST")], ..Default::default() }).await;
    assert_eq!(pre.status, 403);
    assert!(no_cors(&pre));
    assert!(core.calls().is_empty());
    s.close().await;
}

// 'thứ tự kiểm: Host trước, Origin sau, rồi mới tới token'
#[tokio::test]
async fn check_order_host_origin_token() {
    let s = start(FakeCore::new()).await;
    let r = http(s.port, "GET", "/v1/info", Req { token: Some(None), headers: vec![hdr("host", "evil.example"), hdr("origin", "https://x")], ..Default::default() }).await;
    assert_eq!((r.status, r.json["error"].as_str().unwrap()), (403, "Host không hợp lệ"));
    let r = http(s.port, "GET", "/v1/info", Req { token: Some(None), headers: vec![hdr("origin", "https://x")], ..Default::default() }).await;
    assert_eq!((r.status, r.json["error"].as_str().unwrap()), (403, "Không nhận yêu cầu từ trang web"));
    let r = http(s.port, "GET", "/v1/khong-co", Req { token: Some(None), ..Default::default() }).await;
    assert_eq!(r.status, 401);
    s.close().await;
}

// 'mọi phản hồi là JSON, không cho lưu đệm, không cho đoán kiểu'
#[tokio::test]
async fn every_response_has_safe_headers() {
    let s = start(FakeCore::new()).await;
    let rs = [
        http(s.port, "GET", "/v1/info", Req::default()).await,
        http(s.port, "GET", "/v1/khong-co", Req::default()).await,
        http(s.port, "GET", "/v1/info", Req { token: Some(None), ..Default::default() }).await,
    ];
    for r in rs {
        assert_eq!(r.header("content-type"), Some("application/json; charset=utf-8"));
        assert_eq!(r.header("cache-control"), Some("no-store"));
        assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    }
    s.close().await;
}

// 'đường dẫn lạ 404, sai phương thức 405' (route profiles do Task 3 thêm, nên dùng /v1/info)
#[tokio::test]
async fn unknown_path_404_wrong_method_405() {
    let s = start(FakeCore::new()).await;
    let r = http(s.port, "GET", "/v1/khong-co", Req::default()).await;
    assert_eq!((r.status, r.json), (404, json!({"error": "Không tìm thấy đường dẫn"})));
    assert_eq!(http(s.port, "GET", "/", Req::default()).await.status, 404);
    let r = http(s.port, "PUT", "/v1/info", Req::default()).await;
    assert_eq!((r.status, r.json), (405, json!({"error": "Phương thức không được hỗ trợ"})));
    assert_eq!(http(s.port, "OPTIONS", "/v1/info", Req::default()).await.status, 405);
    s.close().await;
}

// 'thân request: JSON hỏng 400, sai Content-Type 415, quá lớn 413' (cần route POST /v1/profiles của Task 3)
#[tokio::test]
#[ignore = "Task 3: cần route POST /v1/profiles"]
async fn body_errors() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let r = http(s.port, "POST", "/v1/profiles", Req { raw: Some("{hỏng".into()), ..Default::default() }).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "JSON không hợp lệ"})));
    let r = http(s.port, "POST", "/v1/profiles", Req { raw: Some("{\"name\":\"a\"}".into()), headers: vec![hdr("content-type", "text/plain")], ..Default::default() }).await;
    assert_eq!(r.status, 415);
    let big = json!({"text": "x".repeat(6_000_001)});
    let r = http(s.port, "POST", "/v1/profiles/p1/cookies", Req { body: Some(big), ..Default::default() }).await;
    assert_eq!((r.status, r.json), (413, json!({"error": "Nội dung quá lớn (tối đa 6 MB)"})));
    assert!(core.calls().is_empty());
    s.close().await;
}

// 'cổng đang bận thì báo lỗi rõ; đóng rồi thì cổng dùng lại được'
#[tokio::test]
async fn busy_port_then_reusable() {
    use bf_api::server::{start_api_server, ApiServerOptions};
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let port = s.port;
    let opts = |c: std::sync::Arc<FakeCore>| ApiServerOptions { core: c, token: token(), port: Some(port), on_error: None };
    let err = start_api_server(opts(core.clone())).await.err().expect("phải lỗi");
    assert_eq!(err, format!("Cổng {port} đang được dùng bởi chương trình khác"));
    s.close().await;
    let again = start_api_server(opts(core)).await.expect("dùng lại được");
    assert_eq!(http(port, "GET", "/v1/info", Req::default()).await.status, 200);
    again.close().await;
}
