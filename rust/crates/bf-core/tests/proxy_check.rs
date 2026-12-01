mod support;
use bf_core::proxy::check::{check_proxy, CheckOptions, RATE_LIMITED};
use bf_core::proxy::Upstream;
use bf_core::types::ProxyProtocol;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

const OK_BODY: &str = r#"{"status":"success","query":"203.0.113.7","countryCode":"US","timezone":"America/Chicago"}"#;

async fn lookup(status: u16, body: &str) -> MockServer {
    let s = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&s).await;
    s
}
fn up(port: u16, pass: &str) -> Upstream {
    Upstream { protocol: ProxyProtocol::Http, host: "127.0.0.1".into(), port, username: Some("user".into()), password: Some(pass.into()) }
}
async fn good() -> (Upstream, Arc<AtomicUsize>) {
    let (p, seen) = support::http_proxy("user", "pass").await;
    (up(p, "pass"), seen)
}
fn opts(url: String) -> CheckOptions {
    CheckOptions { lookup_url: Some(url), timeout: Duration::from_secs(10) }
}
fn opts_t(url: String, ms: u64) -> CheckOptions {
    CheckOptions { lookup_url: Some(url), timeout: Duration::from_millis(ms) }
}
/// Chạy một lần kiểm tra với thân tuỳ ý (mã 200) qua proxy tốt.
async fn with_body(body: &str) -> bf_core::proxy::check::ProxyCheckResult {
    let l = lookup(200, body).await;
    let (u, _) = good().await;
    check_proxy(&u, &opts(format!("{}/json", l.uri()))).await
}

#[tokio::test]
async fn live_proxy_returns_ip_country_timezone() {
    let l = lookup(200, OK_BODY).await;
    let (u, seen) = good().await;
    let r = check_proxy(&u, &opts(format!("{}/json", l.uri()))).await;
    assert!(r.ok);
    assert!(seen.load(Ordering::SeqCst) >= 1, "request must go through the proxy");
    assert_eq!((r.ip.as_deref(), r.country.as_deref(), r.timezone.as_deref(), r.error), (Some("203.0.113.7"), Some("US"), Some("America/Chicago"), None));
}

#[tokio::test]
async fn accepts_ip_and_country_field_names() {
    let r = with_body(r#"{"ip":"198.51.100.9","country":"DE","timezone":"Europe/Berlin"}"#).await;
    assert!(r.ok);
    assert_eq!((r.ip.as_deref(), r.country.as_deref(), r.timezone.as_deref()), (Some("198.51.100.9"), Some("DE"), Some("Europe/Berlin")));
}

#[tokio::test]
async fn wrong_password_reports_error_without_leaking() {
    let l = lookup(200, OK_BODY).await;
    let (p, _) = support::http_proxy("user", "pass").await;
    let r = check_proxy(&up(p, "sai"), &opts(format!("{}/json", l.uri()))).await;
    assert!(!r.ok);
    assert!(r.ip.is_none());
    let e = r.error.unwrap();
    assert!(!e.is_empty());
    assert!(!e.contains("sai"));
    assert_eq!(e, "Proxy từ chối tài khoản hoặc mật khẩu");
}

#[tokio::test]
async fn dead_proxy_reports_error() {
    let l = lookup(200, OK_BODY).await;
    let p = support::closed_port().await;
    let r = check_proxy(&up(p, "pass"), &opts_t(format!("{}/json", l.uri()), 3000)).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Không kết nối được qua proxy"));
}

#[tokio::test]
async fn non_success_status_reports_message() {
    let r = with_body(r#"{"status":"fail","message":"reserved range"}"#).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP báo lỗi: reserved range"));
}

#[tokio::test]
async fn non_json_reports_unreadable() {
    let r = with_body("<html>").await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP trả dữ liệu không đọc được"));
}

#[tokio::test]
async fn invalid_timezone_dropped_but_ok() {
    let r = with_body(r#"{"status":"success","query":"203.0.113.7","countryCode":"US","timezone":"Sao/Hoa"}"#).await;
    assert!(r.ok);
    assert_eq!((r.ip.as_deref(), r.timezone), (Some("203.0.113.7"), None));
}

#[tokio::test]
async fn rejects_non_http_lookup_url() {
    let (u, seen) = good().await;
    let r = check_proxy(&u, &opts("https://example.test/json".into())).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Địa chỉ tra IP phải dùng http://"));
    assert_eq!(seen.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn timeout_when_lookup_never_answers() {
    let hole = support::blackhole().await;
    let (u, _) = good().await;
    let r = check_proxy(&u, &opts_t(format!("http://127.0.0.1:{hole}/json"), 300)).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Hết thời gian chờ"));
}

#[tokio::test]
async fn error_message_sanitised_and_truncated() {
    let prefix = "Dịch vụ tra IP báo lỗi: ";
    let msg = format!("a\nb\u{0}c\u{7f}d{}", "x".repeat(5000));
    let r = with_body(&serde_json::json!({"status":"fail","message":msg}).to_string()).await;
    assert!(!r.ok);
    let e = r.error.unwrap();
    assert!(e.starts_with(prefix));
    assert!(!e.chars().any(|c| c.is_ascii_control()));
    assert!(e.chars().count() <= prefix.chars().count() + 120);
    let r = with_body(r#"{"status":"fail","message":{"a":1}}"#).await;
    assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP báo lỗi: fail"));
}

#[tokio::test]
async fn oversized_body_reports_fast() {
    let body = serde_json::json!({"status":"success","query":"203.0.113.7","pad":"y".repeat(200_000)}).to_string();
    let t = Instant::now();
    let r = with_body(&body).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP trả dữ liệu không đọc được"));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn ip_must_be_valid_ipv6_accepted() {
    for q in ["not-an-ip".to_string(), "1".repeat(10_000)] {
        let r = with_body(&serde_json::json!({"status":"success","query":q,"countryCode":"US"}).to_string()).await;
        assert!(!r.ok);
        assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP không trả địa chỉ IP"));
    }
    let r = with_body(r#"{"status":"success","query":"2001:db8::1","countryCode":"US"}"#).await;
    assert!(r.ok);
    assert_eq!(r.ip.as_deref(), Some("2001:db8::1"));
}

#[tokio::test]
async fn country_validation_and_uppercase() {
    for c in ["USA".to_string(), "U$".to_string(), "A".repeat(5000)] {
        let r = with_body(&serde_json::json!({"status":"success","query":"203.0.113.7","countryCode":c}).to_string()).await;
        assert!(r.ok);
        assert_eq!(r.country, None);
    }
    let r = with_body(r#"{"status":"success","query":"203.0.113.7","countryCode":"us"}"#).await;
    assert_eq!(r.country.as_deref(), Some("US"));
    let r = with_body(r#"{"status":"success","query":"203.0.113.7","country":"de"}"#).await;
    assert_eq!(r.country.as_deref(), Some("DE"));
}

#[tokio::test]
async fn trickling_lookup_cut_by_overall_deadline_and_connection_closed() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let closed = Arc::new(AtomicUsize::new(0));
    let c2 = closed.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let c = c2.clone();
            tokio::spawn(async move {
                if support::read_head(&mut s).await.is_none() {
                    return;
                }
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{").await;
                loop {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if s.write_all(b" ").await.is_err() {
                        c.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                }
            });
        }
    });
    let (u, _) = good().await;
    let t = Instant::now();
    let r = check_proxy(&u, &opts_t(format!("http://127.0.0.1:{port}/json"), 400)).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Hết thời gian chờ"));
    assert!(t.elapsed() < Duration::from_secs(2));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(closed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn timezone_canonicalised_and_odd_values_rejected() {
    let r = with_body(r#"{"status":"success","query":"203.0.113.7","timezone":"america/chicago"}"#).await;
    assert!(r.ok);
    assert_eq!(r.timezone.as_deref(), Some("America/Chicago"));
    for tz in ["+01:00".to_string(), "America/Chi cago".to_string(), "--flag=1".to_string(), "A".repeat(65)] {
        let r = with_body(&serde_json::json!({"status":"success","query":"203.0.113.7","timezone":tz}).to_string()).await;
        assert!(r.ok);
        assert_eq!(r.timezone, None);
    }
}

#[tokio::test]
async fn lookup_with_credentials_sends_no_request() {
    let l = lookup(200, OK_BODY).await;
    let (u, seen) = good().await;
    let r = check_proxy(&u, &opts(format!("{}/json", l.uri()).replace("http://", "http://user:pw@"))).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Địa chỉ tra IP không được chứa tài khoản"));
    assert_eq!(seen.load(Ordering::SeqCst), 0);
    assert!(l.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn does_not_follow_302() {
    let (tp, heads) = support::recording_target("{}").await;
    let l = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(302).insert_header("Location", format!("http://127.0.0.1:{tp}/x").as_str()))
        .mount(&l)
        .await;
    let (u, _) = good().await;
    let r = check_proxy(&u, &opts(format!("{}/json", l.uri()))).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Proxy hoặc dịch vụ tra IP trả mã 302"));
    assert!(heads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn http_429_is_rate_limited_not_dead_proxy() {
    let l = lookup(429, "{}").await;
    let (u, _) = good().await;
    let r = check_proxy(&u, &opts(format!("{}/json", l.uri()))).await;
    assert!(!r.ok && r.rate_limited);
    assert_eq!(r.error.as_deref(), Some(RATE_LIMITED));
    let l = lookup(200, OK_BODY).await;
    assert!(!check_proxy(&u, &opts(format!("{}/json", l.uri()))).await.rate_limited);
    let (p, _) = support::http_proxy("user", "pass").await;
    assert!(!check_proxy(&up(p, "sai"), &opts(format!("{}/json", l.uri()))).await.rate_limited);
}

#[tokio::test]
async fn bridge_codes_590_599_are_connect_failures_and_500_is_generic() {
    let (u, _) = good().await;
    for code in [590u16, 594, 599] {
        let l = lookup(code, "{}").await;
        let r = check_proxy(&u, &opts(format!("{}/json", l.uri()))).await;
        assert!(!r.ok && !r.rate_limited);
        assert_eq!(r.error.as_deref(), Some("Không kết nối được qua proxy"));
    }
    let l = lookup(500, "{}").await;
    assert_eq!(check_proxy(&u, &opts(format!("{}/json", l.uri()))).await.error.as_deref(), Some("Proxy hoặc dịch vụ tra IP trả mã 500"));
}

#[tokio::test]
async fn ip_with_percent_or_over_45_chars_rejected() {
    let long = format!("::ffff:{}", "1".repeat(40));
    for q in ["fe80::1%eth0".to_string(), format!("fe80::1%{}", "a".repeat(100)), "1".repeat(46), long] {
        let r = with_body(&serde_json::json!({"status":"success","query":q,"countryCode":"US"}).to_string()).await;
        assert!(!r.ok);
        assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP không trả địa chỉ IP"));
    }
}

#[tokio::test]
async fn socks5_proxy_success() {
    let l = lookup(200, OK_BODY).await;
    let p = support::socks5_proxy("u", "p").await;
    let u = Upstream { protocol: ProxyProtocol::Socks5, host: "127.0.0.1".into(), port: p, username: Some("u".into()), password: Some("p".into()) };
    let r = check_proxy(&u, &opts(format!("{}/json", l.uri()))).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(r.ip.as_deref(), Some("203.0.113.7"));
    let bad = Upstream { password: Some("zzz".into()), ..u };
    let r = check_proxy(&bad, &opts(format!("{}/json", l.uri()))).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Không kết nối được qua proxy"));
}

#[tokio::test]
async fn null_country_code_falls_through_to_country() {
    let r = with_body(r#"{"status":"success","query":"203.0.113.7","countryCode":null,"country":"de"}"#).await;
    assert_eq!(r.country.as_deref(), Some("DE"));
}

#[tokio::test]
async fn sanitise_keeps_c1_but_strips_c0_and_del() {
    let r = with_body(&serde_json::json!({"status":"fail","message":"a\u{1}b\u{7f}c\u{85}d"}).to_string()).await;
    assert_eq!(r.error.as_deref(), Some("Dịch vụ tra IP báo lỗi: a b c\u{85}d"));
}
