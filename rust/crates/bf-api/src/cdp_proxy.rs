//! WebSocket CDP xuyên cổng API: Playwright/Puppeteer ở máy khác điều khiển hồ sơ mà không mở cổng CDP của hồ sơ.
// Err là cả phản hồi HTTP hoàn chỉnh (trả thẳng cho client), nên cố ý lớn.
#![allow(clippy::result_large_err)]
use crate::server::{bearer_ok, valid_percent};
use crate::web::{err, full, Body, WebShared};
use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::WebSocketStream;

/// Số đường hầm CDP đồng thời tối đa.
pub(crate) const MAX_PROXIES: usize = 16;
/// Thời gian chờ nối tới trình duyệt.
const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Thời gian chờ nửa còn lại hoàn tất bắt tay đóng.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

fn ws_config() -> WebSocketConfig {
    // Ảnh chụp màn hình/PDF qua CDP có thể rất lớn.
    WebSocketConfig { max_message_size: Some(256 << 20), max_frame_size: Some(256 << 20), ..Default::default() }
}

/// Header `name` có chứa token `want` (không phân biệt hoa thường, ngăn cách bằng dấu phẩy) không.
fn header_has_token(req: &Request<Incoming>, name: &str, want: &str) -> bool {
    req.headers().get_all(name).iter().filter_map(|v| v.to_str().ok()).any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(want)))
}

/// Lấy mã hồ sơ từ `/v1/profiles/<id>/cdp`, giải mã phần trăm như route /v1. Lỗi là phản hồi trả thẳng.
fn profile_id(req: &Request<Incoming>) -> Result<String, Response<Body>> {
    let raw = req.uri().path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let url = url::Url::parse(&format!("http://127.0.0.1{raw}")).map_err(|_| err(400, "Đường dẫn không hợp lệ"))?;
    let parts: Vec<&str> = url.path().split('/').collect();
    if parts.len() != 5 || parts[1] != "v1" || parts[2] != "profiles" || parts[4] != "cdp" {
        return Err(err(404, "Không tìm thấy đường dẫn"));
    }
    if !valid_percent(parts[3]) {
        return Err(err(400, "Mã không hợp lệ"));
    }
    percent_encoding::percent_decode_str(parts[3]).decode_utf8().map(|c| c.into_owned()).map_err(|_| err(400, "Mã không hợp lệ"))
}

/// Mọi kiểm tra đều chạy TRƯỚC khi nâng cấp kết nối: Origin, token, WebSocket hợp lệ, hồ sơ, trạng thái chạy.
pub(crate) async fn handle(s: &Arc<WebShared>, mut req: Request<Incoming>) -> Response<Body> {
    if req.headers().contains_key("origin") {
        return err(403, "Không nhận yêu cầu từ trang web");
    }
    if !bearer_ok(req.headers(), &s.v1.token) {
        return err(401, "Thiếu hoặc sai token");
    }
    let key = req.headers().get("sec-websocket-key").and_then(|v| v.to_str().ok()).map(str::to_string);
    let version_ok = req.headers().get("sec-websocket-version").and_then(|v| v.to_str().ok()).is_some_and(|v| v.trim() == "13");
    let key = match key {
        Some(k) if req.method() == Method::GET && header_has_token(&req, "upgrade", "websocket") && header_has_token(&req, "connection", "upgrade") && version_ok => k,
        _ => return err(400, "Yêu cầu WebSocket không hợp lệ"),
    };
    let id = match profile_id(&req) {
        Ok(id) => id,
        Err(r) => return r,
    };
    let view = match s.core.get_profile(&id) {
        Ok(v) => v,
        Err(bf_core::error::CoreError::User(_)) => return err(404, "Không tìm thấy hồ sơ"),
        Err(_) => return err(500, "Lỗi nội bộ"),
    };
    let Some(run) = view.run else {
        return err(409, "Hồ sơ chưa chạy");
    };
    let Ok(permit) = s.cdp_slots.clone().try_acquire_owned() else {
        return err(503, "Quá nhiều kết nối CDP");
    };
    let cdp_url = run.cdp_url;
    let mut shutdown = s.cdp_shutdown.subscribe();
    let on_upgrade = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        let Ok(up) = on_upgrade.await else { return };
        let ws = WebSocketStream::from_raw_socket(TokioIo::new(up), Role::Server, Some(ws_config())).await;
        // Lỗi nối tới trình duyệt đã được báo cho client bằng khung đóng 1011 trong `pipe`.
        // Máy chủ đóng thì bỏ `pipe`: hai nửa bị thả nên cả hai kết nối đóng.
        tokio::select! {
            _ = pipe(ws, &cdp_url) => {}
            _ = shutdown.wait_for(|v| *v) => {}
        }
        drop(permit);
    });
    Response::builder()
        .status(101)
        .header("upgrade", "websocket")
        .header("connection", "Upgrade")
        .header("sec-websocket-accept", derive_accept_key(key.as_bytes()))
        .body(full(Vec::new()))
        .unwrap()
}

/// Chuyển tiếp một chiều. Tin đóng được chuyển đi rồi dừng (chiều kia lo phần trả lời). Lỗi đọc thì đóng bên ghi
/// với mã 1009 (quá lớn) hoặc 1011 (lỗi khác).
async fn forward<R, W>(mut r: R, mut w: W)
where
    R: futures_util::Stream<Item = Result<Message, WsError>> + Unpin,
    W: futures_util::Sink<Message> + Unpin,
{
    loop {
        match r.next().await {
            None => {
                let _ = w.close().await;
                return;
            }
            Some(Ok(m)) => {
                let close = m.is_close();
                if w.send(m).await.is_err() || close {
                    return;
                }
            }
            Some(Err(e)) => {
                let code = if matches!(e, WsError::Capacity(_)) { CloseCode::Size } else { CloseCode::Error };
                let _ = w.send(Message::Close(Some(CloseFrame { code, reason: "Lỗi chuyển tiếp CDP".into() }))).await;
                let _ = w.close().await;
                return;
            }
        }
    }
}

/// Chuyển tiếp hai chiều giữa client và WebSocket CDP của trình duyệt cho tới khi một bên đóng.
/// Không nối được tới trình duyệt (hoặc quá 10 giây) thì đóng client bằng mã 1011.
pub async fn pipe<S>(client: WebSocketStream<S>, upstream_url: &str) -> Result<(), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut cw, cr) = client.split();
    let connected = tokio::time::timeout(UPSTREAM_CONNECT_TIMEOUT, tokio_tungstenite::connect_async_with_config(upstream_url, Some(ws_config()), false)).await;
    let upstream = match connected {
        Ok(Ok((u, _))) => u,
        other => {
            let msg = match other {
                Ok(Err(e)) => e.to_string(),
                _ => "Hết thời gian nối tới trình duyệt".to_string(),
            };
            let _ = cw.send(Message::Close(Some(CloseFrame { code: CloseCode::Error, reason: "Không nối được tới trình duyệt".into() }))).await;
            let _ = cw.close().await;
            return Err(msg);
        }
    };
    let (uw, ur) = upstream.split();
    let a = forward(cr, uw);
    let b = forward(ur, cw);
    tokio::pin!(a, b);
    // Khi một chiều xong, cho chiều còn lại một lúc để khung đóng trả lời kịp tới đích.
    tokio::select! {
        _ = &mut a => { let _ = tokio::time::timeout(CLOSE_GRACE, &mut b).await; }
        _ = &mut b => { let _ = tokio::time::timeout(CLOSE_GRACE, &mut a).await; }
    }
    Ok(())
}
