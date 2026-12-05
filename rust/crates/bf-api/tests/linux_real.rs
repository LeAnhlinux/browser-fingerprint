#![cfg(all(target_os = "linux", feature = "server"))]
//! Nhân Chromium thật trên Linux: cài nhân, chạy hồ sơ headless, nối CDP qua proxy `/v1/profiles/:id/cdp`.
//! Chạy tay/CI: `BF_LINUX_REAL=1 cargo test -p bf-api --test linux_real -- --ignored --nocapture` (tải ~146 MB).
use bf_api::web::{start_web_server, NoAssets, WebServerOptions};
use bf_core::facade::CoreOptions;
use bf_core::secrets::OsCrypt;
use bf_core::Core;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Gửi một lệnh CDP và đợi phản hồi có cùng `id` (bỏ qua các sự kiện xen giữa).
async fn call(ws: &mut Ws, id: u64, method: &str, params: Value, session: Option<&str>) -> Value {
    let mut msg = json!({ "id": id, "method": method, "params": params });
    if let Some(s) = session {
        msg["sessionId"] = json!(s);
    }
    ws.send(Message::Text(msg.to_string())).await.unwrap();
    loop {
        let m = tokio::time::timeout(std::time::Duration::from_secs(30), ws.next()).await.expect("hết thời gian đợi CDP").expect("kết nối CDP đóng").unwrap();
        if let Message::Text(t) = m {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["id"] == json!(id) {
                assert!(v.get("error").is_none(), "{method} lỗi: {v}");
                return v["result"].clone();
            }
        }
    }
}

#[tokio::test]
#[ignore]
async fn real_engine_headless_user_agent() {
    if std::env::var("BF_LINUX_REAL").as_deref() != Ok("1") {
        eprintln!("bỏ qua: đặt BF_LINUX_REAL=1 để chạy với nhân thật");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let secrets = OsCrypt::for_app("Browser Fingerprint", dir.path(), true).unwrap();
    let mut opts = CoreOptions::new(dir.path().to_path_buf(), Arc::new(secrets));
    opts.force_headless = true;
    let core: Arc<Core> = Core::new(opts).unwrap();
    core.init().await;
    core.install_engine(|_, _| {}).await.expect("cài nhân thất bại");

    let token = "b".repeat(64);
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let srv = start_web_server(WebServerOptions { core: core.clone(), token: token.clone(), port: Some(free), public_host: Some(format!("127.0.0.1:{free}")), data_dir: dir.path().to_path_buf(), assets: Arc::new(NoAssets) }).await.unwrap();
    let port = srv.port;

    let c = reqwest::Client::new();
    let r = c.post(format!("http://127.0.0.1:{port}/v1/profiles")).bearer_auth(&token).json(&json!({"name": "Real"})).send().await.unwrap();
    assert_eq!(r.status(), 201);
    let id = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();

    let run = core.launch(&id, None).await.expect("launch thất bại");
    assert!(run.headless, "hồ sơ phải chạy headless: {run:?}");

    let mut req = format!("ws://127.0.0.1:{port}/v1/profiles/{id}/cdp").into_client_request().unwrap();
    req.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, resp) = tokio_tungstenite::connect_async(req).await.unwrap();
    assert_eq!(resp.status(), 101);

    let t = call(&mut ws, 1, "Target.createTarget", json!({"url": "about:blank"}), None).await;
    let target_id = t["targetId"].as_str().unwrap().to_string();
    let a = call(&mut ws, 2, "Target.attachToTarget", json!({"targetId": target_id, "flatten": true}), None).await;
    let session = a["sessionId"].as_str().unwrap().to_string();
    let e = call(&mut ws, 3, "Runtime.evaluate", json!({"expression": "navigator.userAgent", "returnByValue": true}), Some(&session)).await;
    let ua = e["result"]["value"].as_str().unwrap().to_string();
    eprintln!("UA: {ua}");
    assert!(!ua.contains("Headless"), "UA lộ Headless: {ua}");

    let _ = ws.close(None).await;
    core.stop(&id).await;
    srv.close().await;
    core.shutdown().await;
}
