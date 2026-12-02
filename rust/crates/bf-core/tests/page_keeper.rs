// rust/crates/bf-core/tests/page_keeper.rs
mod ws_support;
use bf_core::fingerprint::ScreenSpec;
use bf_core::page_keeper::{start_page_keeper, PageSpec};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

fn ok() -> ws_support::Handler { Arc::new(|m: &Value| vec![json!({"id": m["id"], "result": {}})]) }
fn attach(push: &tokio::sync::mpsc::UnboundedSender<String>, sid: &str, kind: &str) {
    push.send(json!({"method": "Target.attachedToTarget", "params": {"sessionId": sid, "targetInfo": {"type": kind}}}).to_string()).unwrap();
}
fn methods_of(got: &std::sync::Mutex<Vec<Value>>, sid: &str) -> Vec<String> {
    got.lock().unwrap().iter().filter(|m| m["sessionId"] == sid).map(|m| m["method"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn page_and_iframe_get_script_before_resume_screen_only_on_page() {
    let (url, got, push) = ws_support::serve(ok()).await;
    let spec = PageSpec { screen: Some(ScreenSpec { width: 1920, height: 1080, scale: 2.0 }), script: Some("SCRIPT".into()) };
    let k = start_page_keeper(&url, spec, Duration::from_secs(2)).await.unwrap();
    attach(&push, "p1", "page");
    attach(&push, "f1", "iframe");
    attach(&push, "w1", "service_worker");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(methods_of(&got, "p1"), ["Emulation.setDeviceMetricsOverride", "Page.enable", "Page.addScriptToEvaluateOnNewDocument", "Target.setAutoAttach", "Runtime.runIfWaitingForDebugger"]);
    assert_eq!(methods_of(&got, "f1"), ["Page.enable", "Page.addScriptToEvaluateOnNewDocument", "Target.setAutoAttach", "Runtime.runIfWaitingForDebugger"]);
    assert_eq!(methods_of(&got, "w1"), ["Runtime.runIfWaitingForDebugger"]);
    let add = got.lock().unwrap().iter().find(|m| m["sessionId"] == "p1" && m["method"] == "Page.addScriptToEvaluateOnNewDocument").cloned().unwrap();
    assert_eq!(add["params"], json!({"source": "SCRIPT", "runImmediately": true}));
    let emu = got.lock().unwrap().iter().find(|m| m["method"] == "Emulation.setDeviceMetricsOverride").cloned().unwrap();
    assert_eq!(emu["params"], json!({"width": 0, "height": 0, "deviceScaleFactor": 2.0, "mobile": false, "screenWidth": 1920, "screenHeight": 1080}));
    k.close();
}

#[tokio::test]
async fn script_only() {
    let (url, got, push) = ws_support::serve(ok()).await;
    let k = start_page_keeper(&url, PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(2)).await.unwrap();
    attach(&push, "p1", "page");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(methods_of(&got, "p1"), ["Page.enable", "Page.addScriptToEvaluateOnNewDocument", "Target.setAutoAttach", "Runtime.runIfWaitingForDebugger"]);
    k.close();
}

#[tokio::test]
async fn screen_only_no_script() {
    let (url, got, push) = ws_support::serve(ok()).await;
    let k = start_page_keeper(&url, PageSpec { screen: Some(ScreenSpec { width: 800, height: 600, scale: 1.0 }), script: None }, Duration::from_secs(2)).await.unwrap();
    attach(&push, "p1", "page");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(methods_of(&got, "p1"), ["Emulation.setDeviceMetricsOverride", "Target.setAutoAttach", "Runtime.runIfWaitingForDebugger"]);
    k.close();
}

#[tokio::test]
async fn refused_auto_attach_or_unreachable_fails() {
    let (url, _, _) = ws_support::serve(Arc::new(|m: &Value| vec![json!({"id": m["id"], "error": {"message": "no"}})])).await;
    assert_eq!(start_page_keeper(&url, PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(2)).await.unwrap_err(), "Nhân từ chối tự gắn vào tab");
    assert_eq!(start_page_keeper("ws://127.0.0.1:9/x", PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(5))  /* Windows thử lại SYN ~2 giây trước khi báo từ chối */.await.unwrap_err(), "Không kết nối được CDP để gắn vào tab");
}

#[tokio::test]
async fn attach_before_first_reply_is_handled_in_order() {
    let h: ws_support::Handler = Arc::new(|m: &Value| {
        if m["id"] == 1 {
            vec![
                json!({"method": "Target.attachedToTarget", "params": {"sessionId": "e1", "targetInfo": {"type": "page"}}}),
                json!({"id": 1, "result": {}}),
            ]
        } else {
            vec![json!({"id": m["id"], "result": {}})]
        }
    });
    let (url, got, _push) = ws_support::serve(h).await;
    let k = start_page_keeper(&url, PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(2)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(methods_of(&got, "e1"), ["Page.enable", "Page.addScriptToEvaluateOnNewDocument", "Target.setAutoAttach", "Runtime.runIfWaitingForDebugger"]);
    k.close();
}

#[tokio::test]
async fn dropping_handle_does_not_stop_keeper() {
    let (url, got, push) = ws_support::serve(ok()).await;
    let k = start_page_keeper(&url, PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(2)).await.unwrap();
    drop(k);
    attach(&push, "p1", "page");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(methods_of(&got, "p1").len(), 4);
}

#[tokio::test]
async fn dead_fires_when_server_closes_but_not_after_explicit_close() {
    let (url, _got, push) = ws_support::serve(ok()).await;
    let k = start_page_keeper(&url, PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(2)).await.unwrap();
    let mut dead = k.dead();
    assert!(!*dead.borrow());
    push.send("__close__".into()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), dead.wait_for(|v| *v)).await.unwrap().unwrap();

    let (url, _got, _push) = ws_support::serve(ok()).await;
    let k = start_page_keeper(&url, PageSpec { screen: None, script: Some("S".into()) }, Duration::from_secs(2)).await.unwrap();
    let mut dead = k.dead();
    k.close();
    // Đóng chủ động: bên gửi bị bỏ mà không bật cờ.
    let r = tokio::time::timeout(Duration::from_secs(2), dead.wait_for(|v| *v)).await.unwrap().is_err();
    assert!(r);
    assert!(!*dead.borrow());
}
