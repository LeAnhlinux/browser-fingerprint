mod support;
use bf_core::proxy::check::{check_proxy, CheckOptions};
use bf_core::proxy::Upstream;
use bf_core::types::ProxyProtocol;
use std::sync::atomic::Ordering;
use std::time::Duration;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

const OK_BODY: &str = r#"{"status":"success","query":"203.0.113.7","countryCode":"US","timezone":"America/Chicago"}"#;

// Một test duy nhất trong binary này nên set_var không đua với test khác.
#[tokio::test]
async fn env_proxy_is_ignored_and_configured_proxy_always_used() {
    let (env_port, env_seen) = support::http_proxy("user", "pass").await;
    let env_url = format!("http://user:pass@127.0.0.1:{env_port}");
    std::env::set_var("HTTP_PROXY", &env_url);
    std::env::set_var("http_proxy", &env_url);
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");
    let l = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(200).set_body_string(OK_BODY)).mount(&l).await;
    let (port, seen) = support::http_proxy("user", "pass").await;
    let u = Upstream { protocol: ProxyProtocol::Http, host: "127.0.0.1".into(), port, username: Some("user".into()), password: Some("pass".into()) };
    let o = CheckOptions { lookup_url: Some(format!("{}/json", l.uri())), timeout: Duration::from_secs(10) };
    let r = check_proxy(&u, &o).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    assert_eq!(env_seen.load(Ordering::SeqCst), 0, "env proxy must not be used");
}
