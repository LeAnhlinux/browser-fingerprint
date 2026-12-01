use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdpError {
    pub message: String,
    /// true: nhân trả lời lệnh bằng một lỗi; false: lỗi kết nối hoặc hết thời gian.
    pub protocol: bool,
}

impl std::fmt::Display for CdpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for CdpError {}

const LOST: &str = "Mất kết nối CDP";
fn err(m: impl Into<String>, protocol: bool) -> CdpError {
    CdpError { message: m.into(), protocol }
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, CdpError>>>>>;

#[derive(Clone, Debug)]
pub struct CdpSession {
    out: mpsc::UnboundedSender<Option<String>>,
    pending: Pending,
    next: Arc<AtomicU64>,
    dead: Arc<AtomicBool>,
    timeout: Duration,
}

impl CdpSession {
    pub async fn open(url: &str, timeout: Duration) -> Result<CdpSession, CdpError> {
        let ws = match tokio::time::timeout(timeout, tokio_tungstenite::connect_async(url)).await {
            Err(_) => return Err(err("Hết thời gian kết nối CDP", false)),
            Ok(Err(_)) => return Err(err("Không kết nối được CDP", false)),
            Ok(Ok((ws, _))) => ws,
        };
        let (mut tx, mut rx) = ws.split();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let dead = Arc::new(AtomicBool::new(false));
        let (out, mut out_rx) = mpsc::unbounded_channel::<Option<String>>();
        let (p2, d2) = (pending.clone(), dead.clone());
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    msg = out_rx.recv() => match msg {
                        Some(Some(text)) => { if tx.send(Message::Text(text)).await.is_err() { break; } }
                        _ => { let _ = tx.close().await; break; }
                    },
                    m = rx.next() => match m {
                        Some(Ok(Message::Text(t))) => {
                            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                            let Some(id) = v.get("id").and_then(Value::as_u64) else { continue };
                            let Some(tx) = p2.lock().unwrap().remove(&id) else { continue };
                            let r = match v.get("error") {
                                Some(e) => Err(err(e.get("message").and_then(Value::as_str).unwrap_or("Lỗi CDP"), true)),
                                None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                            };
                            let _ = tx.send(r);
                        }
                        Some(Ok(_)) => continue,
                        _ => break,
                    },
                }
            }
            d2.store(true, Ordering::SeqCst);
            for (_, tx) in p2.lock().unwrap().drain() {
                let _ = tx.send(Err(err(LOST, false)));
            }
        });
        Ok(CdpSession { out, pending, next: Arc::new(AtomicU64::new(0)), dead, timeout })
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, CdpError> {
        if self.dead.load(Ordering::SeqCst) {
            return Err(err(LOST, false));
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        if self.out.send(Some(msg)).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err(err(LOST, false));
        }
        match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(err(LOST, false)),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(err(format!("Hết thời gian chờ lệnh CDP {method}"), false))
            }
        }
    }

    pub fn close(&self) {
        let _ = self.out.send(None);
    }
}

pub async fn browser_close(cdp_url: &str, timeout: Duration) -> Result<(), CdpError> {
    let s = CdpSession::open(cdp_url, timeout).await?;
    let _ = s.out.send(Some(json!({ "id": 1, "method": "Browser.close" }).to_string()));
    tokio::time::sleep(Duration::from_millis(50)).await;
    s.close();
    Ok(())
}

/// Số tab thường (không tính DevTools, extension nền) mà nhân đang mở; None khi không hỏi được.
pub async fn count_pages(cdp_port: u16) -> Option<usize> {
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().ok()?;
    let res = client.get(format!("http://127.0.0.1:{cdp_port}/json/list")).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let list: Value = res.json().await.ok()?;
    let arr = list.as_array()?;
    Some(arr.iter().filter(|t| t.get("type").and_then(Value::as_str) == Some("page") && !t.get("url").and_then(Value::as_str).unwrap_or("").starts_with("devtools://")).count())
}
