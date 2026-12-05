mod ws_support;
use bf_core::cdp::CdpSession;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn increasing_ids_and_results_by_id() {
    let (url, got, _) = ws_support::serve(Arc::new(|m: &Value| vec![json!({"id": m["id"], "result": {"echo": m["method"]}})])).await;
    let s = CdpSession::open(&url, Duration::from_secs(2)).await.unwrap();
    assert_eq!(s.call("A.one", json!({})).await.unwrap(), json!({"echo": "A.one"}));
    assert_eq!(s.call("B.two", json!({"x": 1})).await.unwrap(), json!({"echo": "B.two"}));
    let ids: Vec<i64> = got.lock().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![1, 2]);
}

#[tokio::test]
async fn protocol_error_is_cdp_error_with_protocol_true() {
    let (url, _, _) = ws_support::serve(Arc::new(|m: &Value| vec![json!({"id": m["id"], "error": {"message": "No target"}})])).await;
    let s = CdpSession::open(&url, Duration::from_secs(2)).await.unwrap();
    let e = s.call("X", json!({})).await.unwrap_err();
    assert_eq!((e.message.as_str(), e.protocol), ("No target", true));
}

#[tokio::test]
async fn unanswered_call_times_out_protocol_false() {
    let (url, _, _) = ws_support::serve(Arc::new(|_: &Value| vec![])).await;
    let s = CdpSession::open(&url, Duration::from_millis(200)).await.unwrap();
    let e = s.call("Slow.method", json!({})).await.unwrap_err();
    assert_eq!((e.message.as_str(), e.protocol), ("Hết thời gian chờ lệnh CDP Slow.method", false));
}

#[tokio::test]
async fn lost_connection_fails_pending_calls() {
    let (url, _, push) = ws_support::serve(Arc::new(|_: &Value| vec![])).await;
    let s = CdpSession::open(&url, Duration::from_secs(5)).await.unwrap();
    let pending = tokio::spawn({ let s = s.clone(); async move { s.call("Wait", json!({})).await } });
    tokio::time::sleep(Duration::from_millis(100)).await;
    push.send("__close__".into()).unwrap();
    assert_eq!(pending.await.unwrap().unwrap_err().message, "Mất kết nối CDP");
    assert_eq!(s.call("After", json!({})).await.unwrap_err().message, "Mất kết nối CDP");
}

#[tokio::test]
async fn cannot_open_rejects_even_when_hanging() {
    // Windows thử lại SYN khoảng 2 giây khi cổng bị từ chối: chừa thời hạn rộng hơn.
    let e = CdpSession::open("ws://127.0.0.1:9/x", Duration::from_secs(5)).await.unwrap_err();
    assert_eq!(e.message, "Không kết nối được CDP");
    // Máy chủ nhận TCP mà không bắt tay WebSocket: phải hết giờ.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { let _keep = l.accept().await; tokio::time::sleep(Duration::from_secs(10)).await; });
    let e = CdpSession::open(&format!("ws://127.0.0.1:{port}/x"), Duration::from_millis(300)).await.unwrap_err();
    assert_eq!(e.message, "Hết thời gian kết nối CDP");
}

#[tokio::test]
async fn ignores_non_json_and_events_without_id() {
    let (url, _, _) = ws_support::serve(Arc::new(|m: &Value| vec![
        Value::String("không phải json".into()),
        json!({"method": "Some.event", "params": {}}),
        json!({"id": m["id"], "result": {"ok": true}}),
    ])).await;
    let s = CdpSession::open(&url, Duration::from_secs(2)).await.unwrap();
    assert_eq!(s.call("X", json!({})).await.unwrap(), json!({"ok": true}));
}

#[tokio::test]
async fn close_closes_socket() {
    let (url, _, _) = ws_support::serve(Arc::new(|m: &Value| vec![json!({"id": m["id"], "result": {}})])).await;
    let s = CdpSession::open(&url, Duration::from_secs(2)).await.unwrap();
    s.close();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(s.call("X", json!({})).await.unwrap_err().message, "Mất kết nối CDP");
}

#[tokio::test]
async fn browser_close_sends_browser_close() {
    let (url, got, _) = ws_support::serve(Arc::new(|_: &Value| vec![])).await;
    bf_core::cdp::browser_close(&url, Duration::from_secs(2)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(got.lock().unwrap()[0]["method"], "Browser.close");
    assert!(bf_core::cdp::browser_close("ws://127.0.0.1:9/x", Duration::from_millis(500)).await.is_err());
}

#[tokio::test]
async fn count_pages_filters_devtools_and_non_pages() {
    let s = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::path("/json/list"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!([
            {"type": "page", "url": "https://a"}, {"type": "page", "url": "devtools://x"},
            {"type": "service_worker", "url": "chrome-extension://y"}, {"type": "page", "url": "about:blank"}
        ]))).mount(&s).await;
    assert_eq!(bf_core::cdp::count_pages(s.address().port()).await, Some(2));
    assert_eq!(bf_core::cdp::count_pages(9).await, None);
}
