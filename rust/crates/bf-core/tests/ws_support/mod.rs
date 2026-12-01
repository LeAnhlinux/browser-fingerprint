#![allow(dead_code)]
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

pub type Handler = Arc<dyn Fn(&Value) -> Vec<Value> + Send + Sync>;

/// Máy chủ WebSocket cục bộ. Mỗi tin văn bản là JSON; handler trả danh sách tin để gửi lại (có thể rỗng: không trả lời).
/// Trả (ws://127.0.0.1:port/devtools/browser/x, các tin đã nhận, sender để đẩy tin chủ động).
pub async fn serve(handler: Handler) -> (String, Arc<Mutex<Vec<Value>>>, tokio::sync::mpsc::UnboundedSender<String>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(Vec::new()));
    let (push_tx, mut push_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let g = got.clone();
    tokio::spawn(async move {
        let Ok((s, _)) = l.accept().await else { return };
        let Ok(ws) = tokio_tungstenite::accept_async(s).await else { return };
        let (mut tx, mut rx) = ws.split();
        loop {
            tokio::select! {
                Some(raw) = push_rx.recv() => {
                    if raw == "__close__" { let _ = tx.close().await; return; }
                    let _ = tx.send(Message::Text(raw)).await;
                }
                m = rx.next() => {
                    let Some(Ok(Message::Text(t))) = m else { return };
                    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                    g.lock().unwrap().push(v.clone());
                    for out in handler(&v) { let _ = tx.send(Message::Text(out.to_string())).await; }
                }
            }
        }
    });
    (format!("ws://127.0.0.1:{port}/devtools/browser/x"), got, push_tx)
}
