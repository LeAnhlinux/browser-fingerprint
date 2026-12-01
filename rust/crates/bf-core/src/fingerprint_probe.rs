//! Đo những gì trang web thấy: mở ẩn nhân với đúng tham số vân tay trên thư mục dữ liệu tạm,
//! rồi đọc lại qua CDP. Trang đo nằm trên 127.0.0.1 (trang "an toàn" nên deviceMemory có giá trị).
//! Mọi kết nối ra ngoài bị đẩy vào một proxy chết, để lần đo không gửi gì ra Internet.

use crate::cdp::CdpSession;
use crate::launcher::process::{spawn_engine, wait_for_cdp_file};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub user_agent: String,
    pub platform: String,
    pub cores: Option<i64>,
    pub memory: Option<f64>,
    pub gpu_vendor: Option<String>,
    pub gpu_renderer: Option<String>,
    pub languages: Vec<String>,
    pub timezone: String,
}

const PAGE: &str = r#"<!doctype html><html><head><meta charset="utf-8"></head><body></body></html>"#;

const READ: &str = r#"(() => {
  const gl = document.createElement('canvas').getContext('webgl');
  const ext = gl && gl.getExtension('WEBGL_debug_renderer_info');
  return {
    userAgent: navigator.userAgent,
    platform: navigator.platform,
    cores: navigator.hardwareConcurrency ?? null,
    memory: navigator.deviceMemory ?? null,
    gpuVendor: ext ? String(gl.getParameter(ext.UNMASKED_VENDOR_WEBGL)) : null,
    gpuRenderer: ext ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) : null,
    languages: [...navigator.languages],
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  };
})()"#;

pub async fn probe_fingerprint(exe: &Path, fingerprint_args: &[String], timeout: Duration) -> Result<ProbeResult, String> {
    let dir = tempfile::Builder::new().prefix("bf-probe-").tempdir().map_err(|e| format!("Không chạy được nhân: {e}"))?;
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("Không chạy được nhân: {e}"))?;
    let port = listener.local_addr().map_err(|e| format!("Không chạy được nhân: {e}"))?.port();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
                let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", PAGE.len(), PAGE);
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    // Khai báo SAU `dir` để bị bỏ TRƯỚC: nhân dừng rồi mới xoá thư mục tạm, kể cả khi người gọi huỷ.
    let mut guard = ProbeGuard { child: None, server: Some(server) };
    let mut args = vec![format!("--user-data-dir={}", dir.path().display())];
    args.extend(fingerprint_args.iter().cloned());
    args.extend(
        ["--headless=new", "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check", "--proxy-server=http://127.0.0.1:9"]
            .map(String::from),
    );
    let result = match spawn_engine(exe, &args) {
        Err(e) => Err(format!("Không chạy được nhân: {e}")),
        Ok(child) => {
            let mut exit = child.exit.clone();
            guard.child = Some((child.terminate.clone(), child.kill.clone(), child.exit.clone()));
            tokio::select! {
                biased;
                code = async { exit.wait_for(|v| v.is_some()).await.ok().and_then(|v| *v) } => {
                    let code = code.flatten().map_or("null".to_string(), |c| c.to_string());
                    Err(format!("Nhân thoát khi đo (mã {code})"))
                }
                r = measure(dir.path(), port, timeout) => r,
            }
        }
    };
    guard.shutdown().await;
    drop(dir);
    result
}

type Action = std::sync::Arc<dyn Fn() + Send + Sync>;
type ExitRx = tokio::sync::watch::Receiver<Option<Option<i32>>>;
type ChildHandles = (Action, Action, ExitRx);

/// Dọn nhân + máy chủ đo: `shutdown` là đường thường (SIGTERM, chờ tối đa 300 ms, rồi SIGKILL);
/// `Drop` là đường khi người gọi bị huỷ giữa chừng (SIGTERM ngay, SIGKILL sau 300 ms nếu còn sống).
struct ProbeGuard {
    child: Option<ChildHandles>,
    server: Option<tokio::task::JoinHandle<()>>,
}

const GRACE: Duration = Duration::from_millis(300);

impl ProbeGuard {
    async fn shutdown(&mut self) {
        if let Some((terminate, kill, mut exit)) = self.child.take() {
            terminate();
            if tokio::time::timeout(GRACE, exit.wait_for(|v| v.is_some())).await.is_err() {
                kill();
                let _ = tokio::time::timeout(GRACE, exit.wait_for(|v| v.is_some())).await;
            }
        }
        if let Some(s) = self.server.take() {
            s.abort();
        }
    }
}

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        if let Some(s) = self.server.take() {
            s.abort();
        }
        if let Some((terminate, kill, exit)) = self.child.take() {
            terminate();
            if exit.borrow().is_some() {
                return;
            }
            match tokio::runtime::Handle::try_current() {
                Ok(h) => {
                    h.spawn(async move {
                        let mut exit = exit;
                        if tokio::time::timeout(GRACE, exit.wait_for(|v| v.is_some())).await.is_err() {
                            kill();
                        }
                    });
                }
                Err(_) => kill(),
            }
        }
    }
}

async fn measure(dir: &Path, port: u16, timeout: Duration) -> Result<ProbeResult, String> {
    let (cdp_port, path) = wait_for_cdp_file(dir, timeout).await?;
    let call_to = Duration::from_secs(10);
    let browser = CdpSession::open(&format!("ws://127.0.0.1:{cdp_port}{path}"), call_to).await.map_err(|e| e.message)?;
    let r = async {
        let t = browser.call("Target.createTarget", json!({ "url": format!("http://127.0.0.1:{port}/") })).await.map_err(|e| e.message)?;
        let target_id = t["targetId"].as_str().ok_or("Không đọc được thông số từ trang đo")?.to_string();
        let page = CdpSession::open(&format!("ws://127.0.0.1:{cdp_port}/devtools/page/{target_id}"), call_to).await.map_err(|e| e.message)?;
        let r = read_page(&page, port).await;
        page.close();
        r
    }
    .await;
    browser.close();
    r
}

async fn read_page(page: &CdpSession, port: u16) -> Result<ProbeResult, String> {
    let want = format!("http://127.0.0.1:{port}/|complete");
    for _ in 0..50 {
        let r = page
            .call("Runtime.evaluate", json!({ "expression": "location.href + \"|\" + document.readyState", "returnByValue": true }))
            .await
            .map_err(|e| e.message)?;
        if r["result"]["value"].as_str().is_some_and(|v| v.starts_with(&want)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let r = page.call("Runtime.evaluate", json!({ "expression": READ, "returnByValue": true })).await.map_err(|e| e.message)?;
    let v: Value = r["result"]["value"].clone();
    serde_json::from_value(v).map_err(|_| "Không đọc được thông số từ trang đo".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_exe_reports_spawn_error_and_cleans_tmp() {
        let before: Vec<_> = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with("bf-probe-")).collect();
        let e = probe_fingerprint(Path::new("/nonexistent/engine"), &[], Duration::from_secs(1)).await.unwrap_err();
        assert!(e.starts_with("Không chạy được nhân"), "{e}");
        let after: Vec<_> = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with("bf-probe-")).collect();
        assert!(after.iter().all(|n| before.contains(n)), "thư mục tạm còn sót: {after:?}");
    }

    #[cfg(unix)]
    async fn gone(exit: &mut tokio::sync::watch::Receiver<Option<Option<i32>>>, ms: u64) -> bool {
        tokio::time::timeout(Duration::from_millis(ms), exit.wait_for(|v| v.is_some())).await.is_ok()
    }

    #[cfg(unix)]
    fn guard_for(c: &crate::launcher::process::SpawnedChild) -> ProbeGuard {
        let server = tokio::spawn(std::future::pending::<()>());
        ProbeGuard { child: Some((c.terminate.clone(), c.kill.clone(), c.exit.clone())), server: Some(server) }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn guard_drop_terminates_and_aborts_server() {
        let c = spawn_engine(Path::new("/bin/sleep"), &["30".into()]).unwrap();
        let mut exit = c.exit.clone();
        let g = guard_for(&c);
        let server_abort = g.server.as_ref().unwrap().abort_handle();
        drop(g); // như khi future của người gọi bị huỷ
        assert!(gone(&mut exit, 2000).await, "nhân phải bị SIGTERM");
        tokio::task::yield_now().await;
        assert!(server_abort.is_finished());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn guard_drop_kills_engine_that_ignores_sigterm() {
        let c = spawn_engine(Path::new("/bin/sh"), &["-c".into(), "trap '' TERM; while :; do sleep 1; done".into()]).unwrap();
        let mut exit = c.exit.clone();
        tokio::time::sleep(Duration::from_millis(200)).await; // để sh kịp cài trap
        drop(guard_for(&c));
        assert!(!gone(&mut exit, 100).await, "SIGTERM bị bỏ qua nên chưa thoát");
        assert!(gone(&mut exit, 2000).await, "sau 300 ms phải bị SIGKILL");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn guard_shutdown_escalates_to_kill() {
        let c = spawn_engine(Path::new("/bin/sh"), &["-c".into(), "trap '' TERM; while :; do sleep 1; done".into()]).unwrap();
        let exit = c.exit.clone();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut g = guard_for(&c);
        g.shutdown().await;
        assert!(exit.borrow().is_some());
    }
}
