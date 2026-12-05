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

// Host công khai (qua Caddy) được nhận, không phân biệt hoa thường; host khác vẫn bị 403.
#[tokio::test]
async fn public_host_is_accepted_and_others_still_rejected() {
    let srv = start_with_public_host(FakeCore::new(), Some("bf.example.com:9443")).await;
    let p = srv.port;
    for host in ["bf.example.com:9443", "BF.EXAMPLE.COM:9443"] {
        let r = http(p, "GET", "/v1/info", Req { headers: vec![hdr("host", host)], ..Default::default() }).await;
        assert_eq!(r.status, 200, "{host}");
    }
    for host in ["evil.com:9443", "bf.example.com", "bf.example.com:9444"] {
        let r = http(p, "GET", "/v1/info", Req { headers: vec![hdr("host", host)], ..Default::default() }).await;
        assert_eq!((r.status, r.json), (403, json!({"error": "Host không hợp lệ"})), "{host}");
    }
    // Host công khai không bỏ qua kiểm tra Origin và token.
    let r = http(p, "GET", "/v1/info", Req { headers: vec![hdr("host", "bf.example.com:9443"), hdr("origin", "https://bf.example.com:9443")], ..Default::default() }).await;
    assert_eq!(r.status, 403);
    let r = http(p, "GET", "/v1/info", Req { token: Some(None), headers: vec![hdr("host", "bf.example.com:9443")], ..Default::default() }).await;
    assert_eq!(r.status, 401);
    srv.close().await;
    // Không cấu hình public_host thì host đó bị từ chối.
    let srv = start(FakeCore::new()).await;
    let r = http(srv.port, "GET", "/v1/info", Req { headers: vec![hdr("host", "bf.example.com:9443")], ..Default::default() }).await;
    assert_eq!(r.status, 403);
    srv.close().await;
}

// remoteCdpUrl chỉ xuất hiện trong phản hồi start khi có public_host.
#[tokio::test]
async fn start_returns_remote_cdp_url_only_with_public_host() {
    let plain = start(FakeCore::new()).await;
    http(plain.port, "POST", "/v1/profiles", post(json!({"name": "a"}))).await;
    let r = http(plain.port, "POST", "/v1/profiles/p1/start", Req::default()).await;
    assert_eq!(r.status, 200);
    assert!(r.json.as_object().unwrap().get("remoteCdpUrl").is_none(), "{}", r.text);
    plain.close().await;

    let srv = start_with_public_host(FakeCore::new(), Some("bf.example.com:9443")).await;
    http(srv.port, "POST", "/v1/profiles", post(json!({"name": "a"}))).await;
    let r = http(srv.port, "POST", "/v1/profiles/p1/start", Req::default()).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json["remoteCdpUrl"], "wss://bf.example.com:9443/v1/profiles/p1/cdp");
    assert_eq!(r.json["cdpUrl"], "ws://127.0.0.1:9333/devtools/browser/abc");
    // Gọi lại (phiên đang chạy) cũng có remoteCdpUrl.
    let again = http(srv.port, "POST", "/v1/profiles/p1/start", Req::default()).await;
    assert_eq!(again.json["remoteCdpUrl"], "wss://bf.example.com:9443/v1/profiles/p1/cdp");
    // Các route khác không bị thêm trường.
    let g = http(srv.port, "GET", "/v1/profiles/p1", Req::default()).await;
    assert!(g.json["run"].as_object().unwrap().get("remoteCdpUrl").is_none());
    srv.close().await;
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

// 'đường dẫn lạ 404, sai phương thức 405'
#[tokio::test]
async fn unknown_path_404_wrong_method_405() {
    let s = start(FakeCore::new()).await;
    let r = http(s.port, "GET", "/v1/khong-co", Req::default()).await;
    assert_eq!((r.status, r.json), (404, json!({"error": "Không tìm thấy đường dẫn"})));
    assert_eq!(http(s.port, "GET", "/", Req::default()).await.status, 404);
    let r = http(s.port, "PUT", "/v1/profiles", Req::default()).await;
    assert_eq!((r.status, r.json), (405, json!({"error": "Phương thức không được hỗ trợ"})));
    assert_eq!(http(s.port, "OPTIONS", "/v1/profiles", Req::default()).await.status, 405);
    assert_eq!(http(s.port, "PUT", "/v1/info", Req::default()).await.status, 405);
    s.close().await;
}

// 'thân request: JSON hỏng 400, sai Content-Type 415, quá lớn 413'
#[tokio::test]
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
    let opts = |c: std::sync::Arc<FakeCore>| ApiServerOptions { public_host: None, core: c, token: token(), port: Some(port), on_error: None };
    let err = start_api_server(opts(core.clone())).await.err().expect("phải lỗi");
    assert_eq!(err, format!("Cổng {port} đang được dùng bởi chương trình khác"));
    s.close().await;
    let again = start_api_server(opts(core)).await.expect("dùng lại được");
    assert_eq!(http(port, "GET", "/v1/info", Req::default()).await.status, 200);
    again.close().await;
}

fn names(r: &Res) -> Vec<String> {
    r.json.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
}

fn post(body: serde_json::Value) -> Req {
    Req { body: Some(body), ..Default::default() }
}

// 'GET /v1/info'
#[tokio::test]
async fn get_info() {
    let s = start(FakeCore::new()).await;
    let r = http(s.port, "GET", "/v1/info", Req::default()).await;
    assert_eq!(r.json, json!({"engineInstalled": true, "engineVersion": "1.2.3", "hostPlatform": "macos", "apiVersion": 1}));
    s.close().await;
}

// 'vòng đời hồ sơ: tạo, liệt kê có lọc, xem, sửa, xoá'
#[tokio::test]
async fn profile_lifecycle() {
    let s = start(FakeCore::new()).await;
    let p = s.port;
    let created = http(p, "POST", "/v1/profiles", post(json!({"name": "IG-01", "groupId": "g1"}))).await;
    assert_eq!(created.status, 201);
    assert_eq!(created.json["id"], "p1");
    assert_eq!(created.json["name"], "IG-01");
    assert_eq!(created.json["groupId"], "g1");
    assert!(created.json["run"].is_null());
    http(p, "POST", "/v1/profiles", post(json!({"name": "FB-01"}))).await;
    assert_eq!(names(&http(p, "GET", "/v1/profiles", Req::default()).await), ["IG-01", "FB-01"]);
    assert_eq!(names(&http(p, "GET", "/v1/profiles?search=IG", Req::default()).await), ["IG-01"]);
    assert_eq!(names(&http(p, "GET", "/v1/profiles?groupId=g1", Req::default()).await), ["IG-01"]);
    assert_eq!(names(&http(p, "GET", "/v1/profiles?groupId=none", Req::default()).await), ["FB-01"]);
    // search và groupId rỗng bị bỏ qua.
    assert_eq!(names(&http(p, "GET", "/v1/profiles?search=&groupId=", Req::default()).await).len(), 2);
    let got = http(p, "GET", "/v1/profiles/p1", Req::default()).await;
    assert_eq!((got.json["id"].as_str(), got.json["name"].as_str()), (Some("p1"), Some("IG-01")));
    let patched = http(p, "PATCH", "/v1/profiles/p1", post(json!({"name": "IG-02", "proxyId": null}))).await;
    assert_eq!(patched.status, 200);
    assert_eq!((patched.json["id"].as_str(), patched.json["name"].as_str()), (Some("p1"), Some("IG-02")));
    let del = http(p, "DELETE", "/v1/profiles/p1", Req::default()).await;
    assert_eq!((del.status, del.json), (200, json!({"ok": true})));
    let gone = http(p, "GET", "/v1/profiles/p1", Req::default()).await;
    assert_eq!((gone.status, gone.json), (404, json!({"error": "Không tìm thấy hồ sơ"})));
    s.close().await;
}

// 'hồ sơ không tồn tại: 404 ở mọi đường dẫn theo mã'
#[tokio::test]
async fn missing_profile_is_404_everywhere() {
    let s = start(FakeCore::new()).await;
    let cases = [
        ("GET", "/v1/profiles/zz", None),
        ("PATCH", "/v1/profiles/zz", Some(json!({"name": "a"}))),
        ("DELETE", "/v1/profiles/zz", None),
        ("POST", "/v1/profiles/zz/start", None),
        ("POST", "/v1/profiles/zz/stop", None),
        ("GET", "/v1/profiles/zz/cookies", None),
        ("POST", "/v1/profiles/zz/cookies", Some(json!({"text": "[]"}))),
    ];
    for (m, path, body) in cases {
        let r = http(s.port, m, path, Req { body, ..Default::default() }).await;
        assert_eq!(r.status, 404, "{m} {path}");
    }
    s.close().await;
}

// 'trường lạ và thân sai dạng bị từ chối 400 trước khi tới lõi'
#[tokio::test]
async fn unknown_fields_and_bad_bodies_are_400() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let p = s.port;
    let r = http(p, "POST", "/v1/profiles", post(json!({"name": "a", "proxy": "x1"}))).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "Trường không được hỗ trợ: proxy"})));
    let r = http(p, "POST", "/v1/profiles", post(json!({"name": "a", "seed": 1}))).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "Trường không được hỗ trợ: seed"})));
    let need = json!({"error": "Thân yêu cầu phải là một đối tượng JSON"});
    let r = http(p, "POST", "/v1/profiles", post(json!(["a"]))).await;
    assert_eq!((r.status, r.json), (400, need.clone()));
    let r = http(p, "POST", "/v1/profiles", Req::default()).await;
    assert_eq!((r.status, r.json), (400, need));
    assert!(core.calls().is_empty());
    s.close().await;
}

// 'lỗi do lõi báo thành 400 kèm thông báo; lỗi lập trình thành 500 không lộ chi tiết'
#[tokio::test]
async fn core_errors_map_to_400_and_500() {
    let s = start(FakeCore::new()).await;
    let r = http(s.port, "POST", "/v1/profiles", post(json!({"name": ""}))).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "Tên hồ sơ không được để trống"})));
    let boom = http(s.port, "POST", "/v1/profiles", post(json!({"name": "boom"}))).await;
    assert_eq!((boom.status, boom.json), (500, json!({"error": "Lỗi nội bộ"})));
    assert!(!boom.text.contains("bí mật"));
    s.close().await;
}

// '500 gọi onError với tên lỗi và route, không kèm thông báo, URL thật hay token; 4xx thì không gọi'
#[tokio::test]
async fn on_error_gets_name_and_route_only() {
    use bf_api::server::{start_api_server, ApiServerOptions, ErrorInfo};
    use std::sync::{Arc, Mutex};
    let seen: Arc<Mutex<Vec<ErrorInfo>>> = Arc::default();
    let sink = seen.clone();
    let traced = start_api_server(ApiServerOptions { public_host: None, core: FakeCore::new(), token: token(), port: Some(0), on_error: Some(Arc::new(move |i| sink.lock().unwrap().push(i))) }).await.unwrap();
    let p = traced.port;
    assert_eq!(http(p, "POST", "/v1/profiles", post(json!({"name": "boom"}))).await.status, 500);
    assert_eq!(http(p, "POST", "/v1/profiles", post(json!({"name": ""}))).await.status, 400);
    assert_eq!(http(p, "GET", "/v1/profiles/ma-nhay-cam", Req::default()).await.status, 404);
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    // Node ghi tên lớp lỗi JS ("TypeError"); Rust ghi tên biến thể lỗi của lõi.
    assert_eq!((got[0].method.as_str(), got[0].route.as_str(), got[0].name.as_str()), ("POST", r"^\/v1\/profiles$", "CoreError::Internal"));
    let logged = format!("{got:?}");
    for secret in ["bí mật", "chi tiết", &token(), "boom", "ma-nhay-cam"] {
        assert!(!logged.contains(secret), "{secret}");
    }
    // Route có {id}: dạng RegExp.source của Node.
    http(p, "GET", "/v1/info", Req::default()).await;
    traced.close().await;
}

// route string cho route có id
#[tokio::test]
async fn on_error_route_with_id_is_regexp_source() {
    use bf_api::server::{start_api_server, ApiServerOptions, ErrorInfo};
    use std::sync::{Arc, Mutex};
    struct Boom;
    #[async_trait::async_trait]
    impl bf_api::server::ApiCore for Boom {
        async fn info(&self) -> Result<serde_json::Value, bf_core::error::CoreError> {
            Err(bf_core::error::CoreError::Internal("x".into()))
        }
        async fn list_profiles(&self, _: Option<String>, _: bf_api::server::GroupQuery) -> Result<serde_json::Value, bf_core::error::CoreError> {
            unimplemented!()
        }
        async fn get_profile(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> {
            Err(bf_core::error::CoreError::Internal("x".into()))
        }
        async fn create_profile(&self, _: serde_json::Value) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn update_profile(&self, _: &str, _: serde_json::Value) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn delete_profile(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn launch(&self, _: &str, _: bool) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn stop(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn measure_fingerprint(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn regenerate_fingerprint(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn import_cookies(&self, _: &str, _: String) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn export_cookies(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn list_groups(&self) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn list_proxies(&self) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn check_proxy(&self, _: &str) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn capmonster_balance(&self) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
        async fn solve_captcha(&self, _: serde_json::Value, _: Option<serde_json::Value>) -> Result<serde_json::Value, bf_core::error::CoreError> { unimplemented!() }
    }
    let seen: Arc<Mutex<Vec<ErrorInfo>>> = Arc::default();
    let sink = seen.clone();
    let srv = start_api_server(ApiServerOptions { public_host: None, core: Arc::new(Boom), token: token(), port: Some(0), on_error: Some(Arc::new(move |i| sink.lock().unwrap().push(i))) }).await.unwrap();
    assert_eq!(http(srv.port, "GET", "/v1/profiles/abc", Req::default()).await.status, 500);
    assert_eq!(http(srv.port, "GET", "/v1/info", Req::default()).await.status, 500);
    let routes: Vec<String> = seen.lock().unwrap().iter().map(|i| i.route.clone()).collect();
    assert_eq!(routes, [r"^\/v1\/profiles\/([^/]+)$", r"^\/v1\/info$"]);
    srv.close().await;
}

// 'onError ném lỗi cũng không làm hỏng phản hồi 500'
#[tokio::test]
async fn panicking_on_error_does_not_break_500() {
    use bf_api::server::{start_api_server, ApiServerOptions};
    let bad = start_api_server(ApiServerOptions { public_host: None, core: FakeCore::new(), token: token(), port: Some(0), on_error: Some(std::sync::Arc::new(|_| panic!("log hỏng"))) }).await.unwrap();
    let r = http(bad.port, "POST", "/v1/profiles", post(json!({"name": "boom"}))).await;
    assert_eq!((r.status, r.json), (500, json!({"error": "Lỗi nội bộ"})));
    bad.close().await;
}

// 'start trả RunInfo có cdpUrl, nhận headless, và gọi lại thì trả phiên đang chạy'
#[tokio::test]
async fn start_stop_cycle() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let p = s.port;
    http(p, "POST", "/v1/profiles", post(json!({"name": "a"}))).await;
    let first = http(p, "POST", "/v1/profiles/p1/start", post(json!({"headless": true}))).await;
    assert_eq!(first.status, 200);
    assert_eq!(first.json["profileId"], "p1");
    assert_eq!(first.json["cdpUrl"], "ws://127.0.0.1:9333/devtools/browser/abc");
    assert_eq!(first.json["headless"], true);
    let again = http(p, "POST", "/v1/profiles/p1/start", Req::default()).await;
    assert_eq!(again.json, first.json);
    let launches: Vec<_> = core.calls().into_iter().filter(|c| c[0] == "launch").collect();
    assert_eq!(launches, [json!(["launch", "p1", {"headless": true}])]);
    let r = http(p, "DELETE", "/v1/profiles/p1", Req::default()).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "Hãy dừng hồ sơ trước khi xoá"})));
    let r = http(p, "POST", "/v1/profiles/p1/stop", Req::default()).await;
    assert_eq!((r.status, r.json), (200, json!({"ok": true})));
    assert!(http(p, "GET", "/v1/profiles/p1", Req::default()).await.json["run"].is_null());
    s.close().await;
}

// 'start không có thân thì chạy có cửa sổ; thân sai dạng bị từ chối'
#[tokio::test]
async fn start_body_validation() {
    let s = start(FakeCore::new()).await;
    http(s.port, "POST", "/v1/profiles", post(json!({"name": "a"}))).await;
    for body in [json!({"headless": "có"}), json!({"headless": true, "extra": 1}), json!([true])] {
        let r = http(s.port, "POST", "/v1/profiles/p1/start", post(body.clone())).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.json, json!({"error": "Thân yêu cầu chỉ nhận { \"headless\": true | false }"}));
    }
    let r = http(s.port, "POST", "/v1/profiles/p1/start", Req::default()).await;
    assert_eq!(r.json["headless"], false);
    s.close().await;
}

// 'cookie: xuất trả count và mảng cookie; nhập nhận text hoặc mảng cookies'
#[tokio::test]
async fn cookies_export_and_import() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let p = s.port;
    http(p, "POST", "/v1/profiles", post(json!({"name": "a"}))).await;
    let out = http(p, "GET", "/v1/profiles/p1/cookies", Req::default()).await;
    assert_eq!(out.json, json!({"count": 1, "cookies": [{"domain": ".a.com", "name": "sid", "value": COOKIE_SECRET, "path": "/"}]}));
    let by_text = http(p, "POST", "/v1/profiles/p1/cookies", post(json!({"text": "# Netscape\n"}))).await;
    assert_eq!(by_text.status, 200);
    assert_eq!((by_text.json["imported"].as_i64(), by_text.json["failed"].as_i64()), (Some(1), Some(0)));
    assert_eq!(*core.last_cookie_text.lock().unwrap(), "# Netscape\n");
    http(p, "POST", "/v1/profiles/p1/cookies", post(json!({"cookies": [{"name": "a"}]}))).await;
    assert_eq!(*core.last_cookie_text.lock().unwrap(), "[{\"name\":\"a\"}]");
    for body in [json!({}), json!({"text": "a", "cookies": []}), json!({"text": 5}), json!({"cookies": "a"}), json!({"text": "a", "extra": 1}), json!("a")] {
        let r = http(p, "POST", "/v1/profiles/p1/cookies", post(body.clone())).await;
        assert_eq!(r.status, 400, "{body}");
    }
    let r = http(p, "POST", "/v1/profiles/p1/cookies", post(json!({}))).await;
    assert_eq!(r.json, json!({"error": "Thân yêu cầu phải có đúng một trong hai trường: \"text\" (chuỗi) hoặc \"cookies\" (mảng)"}));
    s.close().await;
}

// 'nhóm, proxy và kiểm tra proxy; phản hồi proxy không có mật khẩu'
#[tokio::test]
async fn groups_and_proxies() {
    let s = start(FakeCore::new()).await;
    let p = s.port;
    assert_eq!(http(p, "GET", "/v1/groups", Req::default()).await.json, json!([{"id": "g1", "name": "airdrop"}]));
    let proxies = http(p, "GET", "/v1/proxies", Req::default()).await;
    assert_eq!((proxies.json[0]["id"].as_str(), proxies.json[0]["host"].as_str(), proxies.json[0]["hasPassword"].as_bool()), (Some("x1"), Some("proxy.example"), Some(true)));
    assert!(!proxies.text.contains("password\"") && !proxies.text.contains("passwordEncrypted"));
    let ok = http(p, "POST", "/v1/proxies/x1/check", Req::default()).await;
    assert_eq!((ok.status, ok.json["lastStatus"].as_str(), ok.json["lastIp"].as_str()), (200, Some("ok"), Some("1.2.3.4")));
    let r = http(p, "POST", "/v1/proxies/zz/check", Req::default()).await;
    assert_eq!((r.status, r.json), (404, json!({"error": "Không tìm thấy proxy"})));
    s.close().await;
}

// 'captcha: số dư; giải nhận task và timeoutMs, thân sai dạng bị từ chối'
#[tokio::test]
async fn captcha_balance_and_solve() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let p = s.port;
    let r = http(p, "GET", "/v1/captcha/balance", Req::default()).await;
    assert_eq!((r.status, r.json), (200, json!({"balance": 4.25})));
    let task = json!({"type": "RecaptchaV2Task", "websiteURL": "https://a.example", "websiteKey": "k"});
    let r = http(p, "POST", "/v1/captcha/solve", post(json!({"task": task, "timeoutMs": 30000}))).await;
    assert_eq!((r.status, r.json), (200, json!({"taskId": 9, "solution": {"token": "TOKEN-GIAI"}, "cost": 0.001})));
    assert_eq!(core.calls().last().unwrap(), &json!(["solveCaptcha", task, 30000]));
    for body in [json!([]), json!("x"), json!({"task": task, "khac": 1})] {
        let r = http(p, "POST", "/v1/captcha/solve", post(body.clone())).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.json, json!({"error": "Thân yêu cầu phải là { \"task\": {...}, \"timeoutMs\"?: số }"}));
    }
    let r = http(p, "POST", "/v1/captcha/solve", post(json!({"task": {}}))).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "task phải là một đối tượng có trường \"type\""})));
    s.close().await;
}

// 'mã trong đường dẫn được giải mã phần trăm; mã hoá hỏng thì 400'
#[tokio::test]
async fn percent_encoded_ids() {
    let s = start(FakeCore::new()).await;
    let r = http(s.port, "GET", "/v1/profiles/%E0%A4%A", Req::default()).await;
    assert_eq!((r.status, r.json), (400, json!({"error": "Mã không hợp lệ"})));
    assert_eq!(http(s.port, "GET", "/v1/profiles/a%20b", Req::default()).await.status, 404);
    s.close().await;
}

// Lõi thật (Core) với nhân giả không cài, secrets kiểu "enc:".
#[tokio::test]
async fn real_core_round_trip() {
    use bf_api::core_impl::CoreApi;
    use bf_api::server::{start_api_server, ApiServerOptions};
    use bf_core::facade::CoreOptions;
    use bf_core::launcher::EngineInfo;
    use bf_core::secrets::SecretBox;
    use bf_core::Core;
    use std::sync::Arc;

    struct Plain;
    impl SecretBox for Plain {
        fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
            Ok(format!("enc:{p}"))
        }
        fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
            Ok(c.trim_start_matches("enc:").to_string())
        }
    }
    struct NoEngine;
    impl EngineInfo for NoEngine {
        fn executable_path(&self) -> Option<std::path::PathBuf> {
            None
        }
        fn version(&self) -> Result<String, String> {
            Ok("1.2.3".into())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let mut opts = CoreOptions::new(dir.path().to_path_buf(), Arc::new(Plain));
    opts.engine = Some(Arc::new(NoEngine));
    let core = Core::new(opts).unwrap();
    core.init().await;
    let srv = start_api_server(ApiServerOptions { public_host: None, core: Arc::new(CoreApi(core.clone())), token: token(), port: Some(0), on_error: None }).await.unwrap();
    let p = srv.port;

    let created = http(p, "POST", "/v1/profiles", post(json!({"name": "A"}))).await;
    assert_eq!(created.status, 201, "{}", created.text);
    let id = created.json["id"].as_str().unwrap().to_string();
    let list = http(p, "GET", "/v1/profiles", Req::default()).await;
    assert_eq!(names(&list), ["A"]);
    let bad = http(p, "PATCH", &format!("/v1/profiles/{id}"), post(json!({"timezone": "Khong/Hop-Le"}))).await;
    assert_eq!((bad.status, bad.json), (400, json!({"error": "Múi giờ không hợp lệ"})));
    let missing = http(p, "GET", "/v1/profiles/khong-co", Req::default()).await;
    assert_eq!((missing.status, missing.json), (404, json!({"error": "Không tìm thấy hồ sơ"})));
    let info = http(p, "GET", "/v1/info", Req::default()).await;
    assert_eq!((info.status, info.json["apiVersion"].as_i64()), (200, Some(1)));
    srv.close().await;
}

#[tokio::test]
async fn whole_float_is_sent_as_integer() {
    let core = FakeCore::new();
    *core.balance.lock().unwrap() = Some(4.0);
    let s = start(core).await;
    let r = http(s.port, "GET", "/v1/captcha/balance", Req::default()).await;
    assert_eq!(r.text, r#"{"balance":4}"#);
}

// Node: JSON.parse("8.0") là số nguyên 8.
#[tokio::test]
async fn whole_float_in_body_reaches_core_as_integer() {
    let core = FakeCore::new();
    let s = start(core.clone()).await;
    let r = http(s.port, "POST", "/v1/profiles", Req { raw: Some(r#"{"name":"a","hardwareConcurrency":8.0}"#.into()), ..Default::default() }).await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(core.calls()[0][1]["hardwareConcurrency"].to_string(), "8");
    s.close().await;
}

// Client gửi header dở dang bị ngắt sau thời hạn đọc header.
#[tokio::test]
async fn incomplete_headers_are_disconnected_after_timeout() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let opts = bf_api::server::ApiServerOptions { public_host: None, core: FakeCore::new(), token: token(), port: Some(0), on_error: None };
    let s = bf_api::server::start_api_server_with_header_timeout(opts, std::time::Duration::from_millis(300)).await.unwrap();
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", s.port)).await.unwrap();
    c.write_all(b"GET /v1/info HTTP/1.1\r\nHost: 127.0.0.1\r\n").await.unwrap();
    let mut buf = Vec::new();
    let r = tokio::time::timeout(std::time::Duration::from_secs(5), c.read_to_end(&mut buf)).await;
    assert!(r.is_ok(), "máy chủ phải ngắt kết nối");
    s.close().await;
}
