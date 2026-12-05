#![allow(dead_code)]
//! Core thật với secrets `enc:`, nhân giả và launch hooks giả, dùng chung cho tests/ipc.rs, tests/web.rs, tests/cdp_proxy.rs.
use async_trait::async_trait;
use bf_core::cdp::CdpError;
use bf_core::facade::{CdpCalls, CoreHooks, CoreOptions};
use bf_core::launcher::process::SpawnedChild;
use bf_core::launcher::{BridgeHandle, EngineInfo, KeeperHandle, LaunchHooks};
use bf_core::page_keeper::PageSpec;
use bf_core::proxy::Upstream;
use bf_core::secrets::SecretBox;
use bf_core::Core;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Plain;
impl SecretBox for Plain {
    fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
        Ok(format!("enc:{p}"))
    }
    fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
        Ok(c.trim_start_matches("enc:").to_string())
    }
}

pub struct Eng;
impl EngineInfo for Eng {
    fn executable_path(&self) -> Option<PathBuf> {
        Some(PathBuf::from("/engine/chrome"))
    }
    fn version(&self) -> Result<String, String> {
        Ok("1.2.3".into())
    }
}

pub struct FakeBridge;
#[async_trait]
impl BridgeHandle for FakeBridge {
    fn url(&self) -> String {
        "http://127.0.0.1:9".into()
    }
    async fn close(self: Box<Self>) {}
}
pub struct NoKeeper;
impl KeeperHandle for NoKeeper {
    fn close(&self) {}
}

/// Cổng CDP ghi vào DevToolsActivePort (mặc định 9333, không có ai lắng nghe).
pub struct FakeLaunch {
    pub cdp_port: u16,
}
#[async_trait]
impl LaunchHooks for FakeLaunch {
    fn spawn(&self, _exe: &Path, args: &[String]) -> std::io::Result<SpawnedChild> {
        let dir = args.iter().find_map(|a| a.strip_prefix("--user-data-dir=")).unwrap().to_string();
        std::fs::write(Path::new(&dir).join("DevToolsActivePort"), format!("{}\n/devtools/browser/abc\n", self.cdp_port))?;
        let (tx, rx) = tokio::sync::watch::channel(None);
        let tx = Arc::new(tx);
        let (a, b) = (tx.clone(), tx);
        Ok(SpawnedChild {
            pid: 1,
            terminate: Arc::new(move || {
                a.send_replace(Some(Some(0)));
            }),
            kill: Arc::new(move || {
                b.send_replace(Some(None));
            }),
            exit: rx,
        })
    }
    async fn open_bridge(&self, _up: Upstream) -> std::io::Result<Box<dyn BridgeHandle>> {
        Ok(Box::new(FakeBridge))
    }
    async fn check_reachable(&self, _h: &str, _p: u16) -> std::io::Result<()> {
        Ok(())
    }
    async fn close_browser(&self, _u: &str) -> Result<(), String> {
        Err("no cdp".into())
    }
    async fn pid_command(&self, _pid: u32) -> Option<String> {
        None
    }
    fn kill_pid(&self, _pid: u32) {}
    async fn count_pages(&self, _p: u16) -> Option<usize> {
        None
    }
    async fn keep_pages(&self, _u: &str, _spec: PageSpec) -> Result<Box<dyn KeeperHandle>, String> {
        Ok(Box::new(NoKeeper))
    }
}

/// Cookie cố định mà nhân giả trả về cho `Storage.getCookies`.
pub const COOKIE_NAME: &str = "sid";

struct FakeCdp;
#[async_trait]
impl CdpCalls for FakeCdp {
    async fn call(&self, method: &str, _params: Value) -> Result<Value, CdpError> {
        match method {
            "Storage.getCookies" => Ok(json!({ "cookies": [{
                "name": COOKIE_NAME, "value": "v", "domain": ".a.com", "path": "/",
                "expires": -1, "httpOnly": false, "secure": false, "session": true
            }] })),
            m => panic!("lệnh CDP không mong đợi: {m}"),
        }
    }
    fn close(&self) {}
}

struct FakeHooks;
#[async_trait]
impl CoreHooks for FakeHooks {
    async fn cdp_connect(&self, _u: &str) -> Result<Box<dyn CdpCalls>, CdpError> {
        Ok(Box::new(FakeCdp))
    }
}

pub async fn real_core() -> (Arc<Core>, tempfile::TempDir) {
    real_core_with_cdp_port(9333).await
}

/// Như `real_core` nhưng hồ sơ khởi chạy sẽ có `RunInfo.cdp_url` trỏ tới `127.0.0.1:<cdp_port>/devtools/browser/abc`.
pub async fn real_core_with_cdp_port(cdp_port: u16) -> (Arc<Core>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut opts = CoreOptions::new(dir.path().to_path_buf(), Arc::new(Plain));
    opts.engine = Some(Arc::new(Eng));
    opts.launch_hooks = Some(Arc::new(FakeLaunch { cdp_port }) as Arc<dyn LaunchHooks>);
    opts.hooks = Some(Arc::new(FakeHooks) as Arc<dyn CoreHooks>);
    let core = Core::new(opts).unwrap();
    core.init().await;
    (core, dir)
}
