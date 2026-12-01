use crate::fingerprint::ScreenSpec;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageSpec {
    pub screen: Option<ScreenSpec>,
    pub script: Option<String>,
}

#[derive(Debug)]
pub struct PageKeeper {
    stop: mpsc::UnboundedSender<()>,
    dead: watch::Receiver<bool>,
}

impl PageKeeper {
    /// Chuyển `true` khi tác vụ giữ kết nối kết thúc vì lý do khác `close()` (mất kết nối, lỗi gửi).
    /// `close()` chủ động không bật cờ này (bên gửi bị bỏ nên `wait_for` trả lỗi).
    pub fn dead(&self) -> watch::Receiver<bool> {
        self.dead.clone()
    }

    pub fn close(&self) {
        let _ = self.stop.send(());
    }
}

fn build(id: &mut u64, method: &str, params: Value, session: Option<&str>) -> String {
    *id += 1;
    let mut m = json!({ "id": *id, "method": method, "params": params });
    if let Some(s) = session {
        m["sessionId"] = Value::String(s.to_string());
    }
    m.to_string()
}

/// Lệnh cần gửi cho một sự kiện `Target.attachedToTarget` (rỗng nếu không phải sự kiện đó).
fn handle_attached(next: &mut u64, spec: &PageSpec, v: &Value) -> Vec<String> {
    if v.get("method").and_then(Value::as_str) != Some("Target.attachedToTarget") {
        return Vec::new();
    }
    let sid = v["params"]["sessionId"].as_str().filter(|s| !s.is_empty());
    let kind = v["params"]["targetInfo"]["type"].as_str().unwrap_or("");
    let frame = kind == "page" || kind == "iframe";
    let mut out = Vec::new();
    if kind == "page" {
        if let Some(s) = &spec.screen {
            out.push(build(next, "Emulation.setDeviceMetricsOverride", json!({ "width": 0, "height": 0, "deviceScaleFactor": s.scale, "mobile": false, "screenWidth": s.width, "screenHeight": s.height }), sid));
        }
    }
    if frame {
        if let Some(src) = &spec.script {
            // Nhân chỉ chạy script cho trang mới khi miền Page đã bật (đo trên nhân thật).
            out.push(build(next, "Page.enable", json!({}), sid));
            out.push(build(next, "Page.addScriptToEvaluateOnNewDocument", json!({ "source": src, "runImmediately": true }), sid));
        }
        out.push(build(next, "Target.setAutoAttach", json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }), sid));
    }
    out.push(build(next, "Runtime.runIfWaitingForDebugger", json!({}), sid));
    out
}

/// Giữ một kết nối CDP suốt lúc hồ sơ chạy để mọi tab nhận màn hình giả và script giả lập.
/// Nhân tự gắn phiên này vào từng tab và iframe mới, tạm dừng nó đến khi ta cài xong.
/// Gửi liền các lệnh, không chờ trả lời từng lệnh (tab đang tạm dừng có thể chỉ trả lời sau khi chạy tiếp);
/// nhân xử lý lệnh của một phiên theo thứ tự nên mọi thứ được cài trước khi tab chạy tiếp.
/// Bỏ `PageKeeper` không dừng bộ giữ; chỉ `close()` mới dừng.
pub async fn start_page_keeper(cdp_url: &str, spec: PageSpec, timeout: Duration) -> Result<PageKeeper, String> {
    let lost = || "Mất kết nối CDP khi gắn vào tab".to_string();
    let deadline = tokio::time::Instant::now() + timeout;
    let ws = match tokio::time::timeout_at(deadline, tokio_tungstenite::connect_async(cdp_url)).await {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(_)) => return Err("Không kết nối được CDP để gắn vào tab".into()),
        Err(_) => return Err("Hết thời gian gắn vào tab".into()),
    };
    let (mut tx, mut rx) = ws.split();
    let mut next = 0u64;
    let first = build(&mut next, "Target.setAutoAttach", json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }), None);
    tx.send(Message::Text(first)).await.map_err(|_| lost())?;
    // Chờ trả lời lệnh đầu tiên (id 1) trong hạn; sự kiện gắn tab đến trước đó vẫn được xử lý ngay.
    let reply = tokio::time::timeout_at(deadline, async {
        while let Some(m) = rx.next().await {
            let t = match m {
                Ok(Message::Text(t)) => t,
                Ok(Message::Close(_)) | Err(_) => return Err(lost()),
                Ok(_) => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            if v.get("id").and_then(Value::as_u64) == Some(1) {
                return if v.get("error").is_some() { Err("Nhân từ chối tự gắn vào tab".to_string()) } else { Ok(()) };
            }
            for c in handle_attached(&mut next, &spec, &v) {
                tx.send(Message::Text(c)).await.map_err(|_| lost())?;
            }
        }
        Err(lost())
    })
    .await;
    match reply {
        Err(_) => return Err("Hết thời gian gắn vào tab".into()),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(())) => {}
    }
    let (stop, mut stopped) = mpsc::unbounded_channel::<()>();
    let (dead_tx, dead) = watch::channel(false);
    tokio::spawn(async move {
        // Mọi lối thoát khác `close()` đều đánh dấu "chết" (kể cả panic, nhờ Drop).
        struct Mark(Option<watch::Sender<bool>>);
        impl Drop for Mark {
            fn drop(&mut self) {
                if let Some(t) = self.0.take() {
                    t.send_replace(true);
                }
            }
        }
        let mut mark = Mark(Some(dead_tx));
        loop {
            tokio::select! {
                Some(()) = stopped.recv() => { mark.0 = None; let _ = tx.close().await; return; }
                m = rx.next() => {
                    let t = match m {
                        Some(Ok(Message::Text(t))) => t,
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                        Some(Ok(_)) => continue,
                    };
                    let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                    for c in handle_attached(&mut next, &spec, &v) {
                        if tx.send(Message::Text(c)).await.is_err() { return; }
                    }
                }
            }
        }
    });
    Ok(PageKeeper { stop, dead })
}
