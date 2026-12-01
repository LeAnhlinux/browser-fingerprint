#![allow(dead_code)]
//! Dựng Core với nhân giả, như beforeEach của packages/core/test/core*.test.ts.
use async_trait::async_trait;
use bf_core::cdp::CdpError;
use bf_core::facade::{CdpCalls, CoreHooks, CoreOptions};
use bf_core::fingerprint_probe::ProbeResult;
use bf_core::launcher::process::SpawnedChild;
use bf_core::launcher::{BridgeHandle, EngineInfo, KeeperHandle, LaunchHooks};
use bf_core::page_keeper::PageSpec;
use bf_core::proxy::check::{CheckOptions, ProxyCheckResult};
use bf_core::proxy::Upstream;
use bf_core::secrets::SecretBox;
use bf_core::Core;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

pub struct Plain;
impl SecretBox for Plain {
    fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
        Ok(format!("enc:{p}"))
    }
    fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
        Ok(c.trim_start_matches("enc:").to_string())
    }
}

pub struct Eng {
    pub installed: bool,
}
impl EngineInfo for Eng {
    fn executable_path(&self) -> Option<PathBuf> {
        self.installed.then(|| PathBuf::from("/engine/chrome"))
    }
    fn version(&self) -> Result<String, String> {
        Ok("1.2.3".into())
    }
}

struct FakeBridge;
#[async_trait]
impl BridgeHandle for FakeBridge {
    fn url(&self) -> String {
        "http://127.0.0.1:9".into()
    }
    async fn close(self: Box<Self>) {}
}
struct NoKeeper;
impl KeeperHandle for NoKeeper {
    fn close(&self) {}
}

/// Nhân giả: ghi DevToolsActivePort ngay (hoặc sau `cdp_delay`), thoát khi bị terminate.
#[derive(Default)]
pub struct FakeLaunch {
    pub spawned: Mutex<Vec<Vec<String>>>,
    pub cdp_delay: Mutex<Option<Duration>>,
    pub kept: Mutex<Vec<PageSpec>>,
}

#[async_trait]
impl LaunchHooks for FakeLaunch {
    fn spawn(&self, _exe: &Path, args: &[String]) -> std::io::Result<SpawnedChild> {
        self.spawned.lock().unwrap().push(args.to_vec());
        let dir = args.iter().find_map(|a| a.strip_prefix("--user-data-dir=")).unwrap().to_string();
        let file = Path::new(&dir).join("DevToolsActivePort");
        match *self.cdp_delay.lock().unwrap() {
            None => std::fs::write(&file, "9333\n/devtools/browser/abc\n")?,
            Some(d) => {
                std::thread::spawn(move || {
                    std::thread::sleep(d);
                    let _ = std::fs::write(file, "9333\n/devtools/browser/abc\n");
                });
            }
        }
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
    async fn keep_pages(&self, _u: &str, spec: PageSpec) -> Result<Box<dyn KeeperHandle>, String> {
        self.kept.lock().unwrap().push(spec);
        Ok(Box::new(NoKeeper))
    }
}

pub fn ok_check(ip: &str, country: &str, tz: &str) -> ProxyCheckResult {
    ProxyCheckResult { ok: true, ip: Some(ip.into()), country: Some(country.into()), timezone: Some(tz.into()), error: None, ms: 5, rate_limited: false }
}

/// Các hook của Core có thể điều khiển từ test.
pub struct FakeHooks {
    pub check: Mutex<ProxyCheckResult>,
    pub check_delay: Mutex<Duration>,
    pub checked: Mutex<Vec<Upstream>>,
    pub running_checks: AtomicUsize,
    pub max_running_checks: AtomicUsize,
    pub probe: Mutex<Result<ProbeResult, String>>,
    pub probe_delay: Mutex<Duration>,
    pub probes: AtomicUsize,
    pub cdp: Mutex<Option<Arc<dyn CdpCalls>>>,
    pub download: Mutex<Option<Vec<u8>>>,
    pub download_delay: Mutex<Duration>,
    pub downloads: AtomicUsize,
}

impl Default for FakeHooks {
    fn default() -> Self {
        FakeHooks {
            check: Mutex::new(ok_check("203.0.113.9", "US", "America/Chicago")),
            check_delay: Mutex::new(Duration::ZERO),
            checked: Mutex::new(vec![]),
            running_checks: AtomicUsize::new(0),
            max_running_checks: AtomicUsize::new(0),
            probe: Mutex::new(Err("chưa đặt kết quả đo".into())),
            probe_delay: Mutex::new(Duration::ZERO),
            probes: AtomicUsize::new(0),
            cdp: Mutex::new(None),
            download: Mutex::new(None),
            download_delay: Mutex::new(Duration::ZERO),
            downloads: AtomicUsize::new(0),
        }
    }
}

/// Bọc một Arc để trả về dạng Box<dyn CdpCalls> mà vẫn dùng chung trạng thái với test.
struct SharedCdp(Arc<dyn CdpCalls>);
#[async_trait]
impl CdpCalls for SharedCdp {
    async fn call(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, CdpError> {
        self.0.call(method, params).await
    }
    fn close(&self) {
        self.0.close()
    }
}

#[async_trait]
impl CoreHooks for FakeHooks {
    async fn proxy_check(&self, up: &Upstream, _o: &CheckOptions) -> ProxyCheckResult {
        self.checked.lock().unwrap().push(up.clone());
        let now = self.running_checks.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_running_checks.fetch_max(now, Ordering::SeqCst);
        let d = *self.check_delay.lock().unwrap();
        tokio::time::sleep(d).await;
        self.running_checks.fetch_sub(1, Ordering::SeqCst);
        self.check.lock().unwrap().clone()
    }
    async fn cdp_connect(&self, _u: &str) -> Result<Box<dyn CdpCalls>, CdpError> {
        match self.cdp.lock().unwrap().clone() {
            Some(c) => Ok(Box::new(SharedCdp(c))),
            None => Err(CdpError { message: "Không kết nối được CDP".into(), protocol: false }),
        }
    }
    async fn probe(&self, _exe: &Path, _args: &[String]) -> Result<ProbeResult, String> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        let d = *self.probe_delay.lock().unwrap();
        tokio::time::sleep(d).await;
        self.probe.lock().unwrap().clone()
    }
    async fn capmonster_download(&self, dest: &Path) -> bf_core::error::Result<()> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        let d = *self.download_delay.lock().unwrap();
        tokio::time::sleep(d).await;
        let bytes = self.download.lock().unwrap().clone();
        match bytes {
            Some(b) => std::fs::write(dest, b).map_err(|e| bf_core::error::CoreError::Internal(e.to_string())),
            None => Err(bf_core::error::CoreError::user("tải lỗi")),
        }
    }
}

pub struct Env {
    pub core: Arc<Core>,
    pub dir: tempfile::TempDir,
    pub launch: Arc<FakeLaunch>,
    pub hooks: Arc<FakeHooks>,
}

impl Env {
    pub fn data(&self) -> &Path {
        self.dir.path()
    }
}

pub async fn env() -> Env {
    env_with(|_| {}).await
}

/// `f` sửa thêm CoreOptions, ví dụ đổi `secrets` hay `engine`.
pub async fn env_with(f: impl FnOnce(&mut CoreOptions)) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let launch = Arc::new(FakeLaunch::default());
    let hooks = Arc::new(FakeHooks::default());
    let mut opts = CoreOptions::new(dir.path().to_path_buf(), Arc::new(Plain));
    opts.engine = Some(Arc::new(Eng { installed: true }));
    opts.launch_hooks = Some(launch.clone() as Arc<dyn LaunchHooks>);
    opts.hooks = Some(hooks.clone() as Arc<dyn CoreHooks>);
    f(&mut opts);
    let core = Core::new(opts).unwrap();
    core.init().await;
    Env { core, dir, launch, hooks }
}

/// Lấy hết sự kiện "change" đang chờ.
pub fn drain(rx: &mut broadcast::Receiver<String>) -> Vec<String> {
    let mut out = vec![];
    while let Ok(id) = rx.try_recv() {
        out.push(id);
    }
    out
}

pub fn json(v: serde_json::Value) -> serde_json::Value {
    v
}
