//! Proxy WebSocket CDP `/v1/profiles/:id/cdp` trên Core thật (nhân giả) và "trình duyệt" WebSocket giả.
mod support;
use bf_api::web::{start_web_server, NoAssets, WebServerOptions};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use support::realcore::real_core_with_cdp_port;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

/// WebSocket "trình duyệt" giả: trả lại mọi tin nhắn, thêm tiền tố "echo:". Mỗi kết nối xong thì báo qua `done`.
async fn fake_browser(done: Option<oneshot::Sender<()>>) -> (u16, tokio::task::JoinHandle<()>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let done = std::sync::Mutex::new(done);
    let h = tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let tx = done.lock().unwrap().take();
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                while let Some(Ok(m)) = ws.next().await {
                    match m {
                        Message::Text(t) => ws.send(Message::Text(format!("echo:{t}"))).await.unwrap(),
                        Message::Binary(b) => ws.send(Message::Binary(b)).await.unwrap(),
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
                if let Some(tx) = tx {
                    let _ = tx.send(());
                }
            });
        }
    });
    (port, h)
}

struct Env {
    srv: bf_api::server::ApiServer,
    _dir: tempfile::TempDir,
    _browser: tokio::task::JoinHandle<()>,
}

async fn start(done: Option<oneshot::Sender<()>>) -> Env {
    let (cdp_port, browser) = fake_browser(done).await;
    let (core, dir) = real_core_with_cdp_port(cdp_port).await;
    let srv = start_web_server(WebServerOptions { core, token: "a".repeat(64), port: Some(0), public_host: None, data_dir: dir.path().to_path_buf(), assets: Arc::new(NoAssets) }).await.unwrap();
    Env { srv, _dir: dir, _browser: browser }
}

fn token() -> String {
    "a".repeat(64)
}

async fn create_profile(port: u16) -> String {
    let c = reqwest::Client::new();
    let r = c.post(format!("http://127.0.0.1:{port}/v1/profiles")).bearer_auth(token()).json(&json!({"name": "A"})).send().await.unwrap();
    assert_eq!(r.status(), 201);
    r.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string()
}

async fn start_profile(port: u16, id: &str) {
    let c = reqwest::Client::new();
    let r = c.post(format!("http://127.0.0.1:{port}/v1/profiles/{id}/start")).bearer_auth(token()).json(&json!({})).send().await.unwrap();
    assert_eq!(r.status(), 200, "{:?}", r.text().await);
}

fn request(port: u16, id_segment: &str, auth: Option<&str>, origin: Option<&str>) -> tokio_tungstenite::tungstenite::handshake::client::Request {
    let mut req = format!("ws://127.0.0.1:{port}/v1/profiles/{id_segment}/cdp").into_client_request().unwrap();
    if let Some(t) = auth {
        req.headers_mut().insert("authorization", format!("Bearer {t}").parse().unwrap());
    }
    if let Some(o) = origin {
        req.headers_mut().insert("origin", o.parse().unwrap());
    }
    req
}

/// Mã trạng thái HTTP mà kết nối WebSocket bị từ chối, kèm thân JSON.
async fn rejected(req: tokio_tungstenite::tungstenite::handshake::client::Request) -> (u16, Value) {
    match tokio_tungstenite::connect_async(req).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            let body = resp.body().clone().unwrap_or_default();
            (resp.status().as_u16(), serde_json::from_slice(&body).unwrap_or(Value::Null))
        }
        Err(e) => panic!("lỗi không mong đợi: {e}"),
        Ok(_) => panic!("lẽ ra phải bị từ chối"),
    }
}

#[tokio::test]
async fn proxies_text_and_binary_both_ways() {
    let env = start(None).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    start_profile(port, &id).await;
    let (mut ws, resp) = tokio_tungstenite::connect_async(request(port, &id, Some(&token()), None)).await.unwrap();
    assert_eq!(resp.status(), 101);
    ws.send(Message::Text("hi".into())).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::Text("echo:hi".into()));
    ws.send(Message::Binary(vec![1, 2, 3])).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::Binary(vec![1, 2, 3]));
    let big: Vec<u8> = (0..5 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    ws.send(Message::Binary(big.clone())).await.unwrap();
    let Message::Binary(back) = ws.next().await.unwrap().unwrap() else { panic!("không phải nhị phân") };
    assert_eq!(back.len(), 5 * 1024 * 1024);
    assert!(back == big);
    env.srv.close().await;
}

#[tokio::test]
async fn id_with_percent_encoded_dash_connects() {
    let env = start(None).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    assert!(id.contains('-'), "mã hồ sơ phải chứa dấu '-': {id}");
    start_profile(port, &id).await;
    // remoteCdpUrl mã hoá bằng NON_ALPHANUMERIC nên '-' tới nơi dưới dạng %2D.
    let encoded = percent_encoding::utf8_percent_encode(&id, percent_encoding::NON_ALPHANUMERIC).to_string();
    assert!(encoded.contains("%2D"));
    let (mut ws, resp) = tokio_tungstenite::connect_async(request(port, &encoded, Some(&token()), None)).await.unwrap();
    assert_eq!(resp.status(), 101);
    ws.send(Message::Text("x".into())).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::Text("echo:x".into()));
    env.srv.close().await;
}

#[tokio::test]
async fn invalid_percent_sequence_400() {
    let env = start(None).await;
    let (status, _) = rejected(request(env.srv.port, "%ZZ", Some(&token()), None)).await;
    assert_eq!(status, 400);
    env.srv.close().await;
}

#[tokio::test]
async fn missing_token_401() {
    let env = start(None).await;
    let (status, body) = rejected(request(env.srv.port, "abc", None, None)).await;
    assert_eq!(status, 401);
    assert_eq!(body, json!({"error": "Thiếu hoặc sai token"}));
    let (status, _) = rejected(request(env.srv.port, "abc", Some("sai"), None)).await;
    assert_eq!(status, 401);
    env.srv.close().await;
}

#[tokio::test]
async fn origin_header_403() {
    let env = start(None).await;
    let (status, body) = rejected(request(env.srv.port, "abc", Some(&token()), Some("http://evil.example"))).await;
    assert_eq!(status, 403);
    assert_eq!(body, json!({"error": "Không nhận yêu cầu từ trang web"}));
    env.srv.close().await;
}

#[tokio::test]
async fn unknown_profile_404() {
    let env = start(None).await;
    let (status, _) = rejected(request(env.srv.port, "khong-co", Some(&token()), None)).await;
    assert_eq!(status, 404);
    env.srv.close().await;
}

#[tokio::test]
async fn not_running_409() {
    let env = start(None).await;
    let id = create_profile(env.srv.port).await;
    let (status, body) = rejected(request(env.srv.port, &id, Some(&token()), None)).await;
    assert_eq!(status, 409);
    assert_eq!(body, json!({"error": "Hồ sơ chưa chạy"}));
    env.srv.close().await;
}

#[tokio::test]
async fn non_websocket_request_400() {
    let env = start(None).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    start_profile(port, &id).await;
    // Có Upgrade nhưng thiếu Sec-WebSocket-Key / Version.
    let r = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/v1/profiles/{id}/cdp"))
        .bearer_auth(token())
        .header("upgrade", "websocket")
        .header("connection", "upgrade")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    env.srv.close().await;
}

#[tokio::test]
async fn closing_client_closes_upstream() {
    let (tx, rx) = oneshot::channel();
    let env = start(Some(tx)).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    start_profile(port, &id).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(request(port, &id, Some(&token()), None)).await.unwrap();
    ws.send(Message::Text("hi".into())).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::Text("echo:hi".into()));
    ws.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), rx).await.expect("kết nối tới trình duyệt không đóng trong 2 giây").unwrap();
    env.srv.close().await;
}

#[tokio::test]
async fn closing_upstream_closes_client() {
    // Trình duyệt giả đóng ngay sau khi nhận tin đầu tiên.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cdp_port = l.local_addr().unwrap().port();
    let browser = tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        let _ = ws.next().await;
        let _ = ws.close(None).await;
    });
    let (core, dir) = real_core_with_cdp_port(cdp_port).await;
    let srv = start_web_server(WebServerOptions { core, token: token(), port: Some(0), public_host: None, data_dir: dir.path().to_path_buf(), assets: Arc::new(NoAssets) }).await.unwrap();
    let id = create_profile(srv.port).await;
    start_profile(srv.port, &id).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(request(srv.port, &id, Some(&token()), None)).await.unwrap();
    ws.send(Message::Text("bye".into())).await.unwrap();
    let end = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(end.is_ok(), "client không bị đóng khi trình duyệt đóng");
    browser.abort();
    srv.close().await;
}

#[tokio::test]
async fn upstream_connect_failure_closes_client_with_1011() {
    // Cổng đã đóng: bind rồi thả ngay.
    let port_closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let (core, dir) = real_core_with_cdp_port(port_closed).await;
    let srv = start_web_server(WebServerOptions { core, token: token(), port: Some(0), public_host: None, data_dir: dir.path().to_path_buf(), assets: Arc::new(NoAssets) }).await.unwrap();
    let id = create_profile(srv.port).await;
    start_profile(srv.port, &id).await;
    let (mut ws, resp) = tokio_tungstenite::connect_async(request(srv.port, &id, Some(&token()), None)).await.unwrap();
    assert_eq!(resp.status(), 101);
    let m = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("client bị treo").unwrap().unwrap();
    let Message::Close(Some(frame)) = m else { panic!("mong đợi khung đóng, nhận {m:?}") };
    assert_eq!(u16::from(frame.code), 1011);
    srv.close().await;
}

#[tokio::test]
async fn server_close_terminates_running_proxies() {
    let env = start(None).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    start_profile(port, &id).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(request(port, &id, Some(&token()), None)).await.unwrap();
    ws.send(Message::Text("hi".into())).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::Text("echo:hi".into()));
    env.srv.close().await;
    let end = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(end.is_ok(), "đường hầm CDP vẫn sống sau khi đóng máy chủ");
}

#[tokio::test]
async fn too_many_proxies_503() {
    let env = start(None).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    start_profile(port, &id).await;
    let mut held = Vec::new();
    for _ in 0..16 {
        let (ws, resp) = tokio_tungstenite::connect_async(request(port, &id, Some(&token()), None)).await.unwrap();
        assert_eq!(resp.status(), 101);
        held.push(ws);
    }
    let (status, body) = rejected(request(port, &id, Some(&token()), None)).await;
    assert_eq!(status, 503);
    assert_eq!(body, json!({"error": "Quá nhiều kết nối CDP"}));
    drop(held);
    env.srv.close().await;
}

#[tokio::test]
async fn client_close_handshake_completes() {
    let env = start(None).await;
    let port = env.srv.port;
    let id = create_profile(port).await;
    start_profile(port, &id).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(request(port, &id, Some(&token()), None)).await.unwrap();
    ws.send(Message::Close(None)).await.unwrap();
    // Phải nhận được khung đóng trả lời rồi kết thúc, không bị cắt ngang.
    let got = tokio::time::timeout(Duration::from_secs(2), async {
        let mut saw_close = false;
        while let Some(m) = ws.next().await {
            match m {
                Ok(Message::Close(_)) => saw_close = true,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        saw_close
    })
    .await
    .expect("kết nối không kết thúc");
    assert!(got, "không nhận được khung đóng trả lời");
    env.srv.close().await;
}
