pub mod process;

use crate::cdp;
use crate::engine::EngineManager;
use crate::fingerprint::{fingerprint_args, profile_screen, screen_args};
use crate::page_keeper::{start_page_keeper, PageKeeper, PageSpec};
use crate::proxy::bridge::{assert_reachable, ProxyBridge};
use crate::proxy::check::{check_proxy, CheckOptions};
use crate::proxy::Upstream;
use crate::secrets::SecretBox;
use crate::store::Store;
use crate::webrtc_spoof::webrtc_spoof_script;
use async_trait::async_trait;
use process::{command_uses_dir, wait_for_cdp_file, SpawnedChild, CDP_FILE};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, watch, Notify};

pub const RUN_FILE: &str = ".bf-run.json";
const LOCK_FILES: [&str; 4] = ["SingletonLock", "SingletonCookie", "SingletonSocket", "lockfile"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInfo {
    pub profile_id: String,
    pub pid: u32,
    pub cdp_port: u16,
    pub cdp_url: String,
    pub started_at: i64,
    pub headless: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LaunchOptions {
    pub headless: bool,
}

/// `internal`: lỗi hệ thống (store, tệp, giải mã, panic), không phải thông báo dành cho người dùng.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchError {
    pub message: String,
    pub internal: bool,
}
impl LaunchError {
    pub fn user(m: impl Into<String>) -> Self {
        LaunchError { message: m.into(), internal: false }
    }
    pub fn internal(m: impl Into<String>) -> Self {
        LaunchError { message: m.into(), internal: true }
    }
}
impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for LaunchError {}
impl From<LaunchError> for crate::error::CoreError {
    fn from(e: LaunchError) -> Self {
        if e.internal {
            crate::error::CoreError::Internal(e.message)
        } else {
            crate::error::CoreError::User(e.message)
        }
    }
}
fn le(m: impl Into<String>) -> LaunchError {
    LaunchError::user(m)
}
fn li(m: impl ToString) -> LaunchError {
    LaunchError::internal(m.to_string())
}

pub trait EngineInfo: Send + Sync {
    fn executable_path(&self) -> Option<PathBuf>;
    fn version(&self) -> Result<String, String>;
}
impl EngineInfo for EngineManager {
    fn executable_path(&self) -> Option<PathBuf> {
        EngineManager::executable_path(self)
    }
    fn version(&self) -> Result<String, String> {
        self.release().map(|r| r.version.clone()).map_err(|e| e.to_string())
    }
}

#[async_trait]
pub trait BridgeHandle: Send + Sync {
    fn url(&self) -> String;
    async fn close(self: Box<Self>);
}
#[async_trait]
impl BridgeHandle for ProxyBridge {
    fn url(&self) -> String {
        ProxyBridge::url(self)
    }
    async fn close(self: Box<Self>) {
        ProxyBridge::close(*self).await
    }
}

pub trait KeeperHandle: Send + Sync {
    fn close(&self);
    /// Chuyển thành `true` khi bộ giữ tab chết mà không do `close()`. Mặc định: không bao giờ báo.
    fn dead(&self) -> Option<watch::Receiver<bool>> {
        None
    }
}
impl KeeperHandle for PageKeeper {
    fn close(&self) {
        PageKeeper::close(self)
    }
    fn dead(&self) -> Option<watch::Receiver<bool>> {
        Some(PageKeeper::dead(self))
    }
}

#[async_trait]
pub trait LaunchHooks: Send + Sync {
    async fn extension_dirs(&self, _profile_id: &str) -> Result<Vec<PathBuf>, LaunchError> {
        Ok(vec![])
    }
    fn spawn(&self, exe: &Path, args: &[String]) -> std::io::Result<SpawnedChild> {
        process::spawn_engine(exe, args)
    }
    async fn open_bridge(&self, up: Upstream) -> std::io::Result<Box<dyn BridgeHandle>> {
        Ok(Box::new(ProxyBridge::open(up).await?))
    }
    async fn check_reachable(&self, host: &str, port: u16) -> std::io::Result<()> {
        assert_reachable(host, port, Duration::from_secs(5)).await
    }
    async fn close_browser(&self, cdp_url: &str) -> Result<(), String> {
        cdp::browser_close(cdp_url, Duration::from_secs(2)).await.map_err(|e| e.message)
    }
    async fn pid_command(&self, pid: u32) -> Option<String> {
        process::pid_command(pid).await
    }
    fn kill_pid(&self, pid: u32) {
        process::kill_pid(pid)
    }
    async fn count_pages(&self, cdp_port: u16) -> Option<usize> {
        cdp::count_pages(cdp_port).await
    }
    async fn keep_pages(&self, cdp_url: &str, spec: PageSpec) -> Result<Box<dyn KeeperHandle>, String> {
        Ok(Box::new(start_page_keeper(cdp_url, spec, Duration::from_secs(5)).await?))
    }
    async fn lookup_exit_ip(&self, up: &Upstream) -> Option<String> {
        let r = check_proxy(up, &CheckOptions { lookup_url: None, timeout: Duration::from_secs(5) }).await;
        if r.ok {
            r.ip
        } else {
            None
        }
    }
}

pub struct DefaultHooks;
#[async_trait]
impl LaunchHooks for DefaultHooks {}

#[derive(Debug, Clone)]
pub struct LauncherConfig {
    pub profiles_dir: PathBuf,
    pub cdp_timeout: Duration,
    pub kill_after: Duration,
    /// ZERO = tắt theo dõi cửa sổ.
    pub window_watch: Duration,
    /// true: mọi hồ sơ chạy --headless=new (server Linux).
    pub force_headless: bool,
}

impl LauncherConfig {
    pub fn new(profiles_dir: PathBuf) -> Self {
        LauncherConfig {
            profiles_dir,
            cdp_timeout: Duration::from_secs(20),
            kill_after: Duration::from_secs(5),
            window_watch: Duration::from_secs(1),
            force_headless: false,
        }
    }
}

/// Chromium từ chối chạy bằng root nếu còn sandbox. Service chạy user `bf` nên thường là false.
fn running_as_root() -> bool {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: geteuid không có tiền điều kiện.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

type Terminator = Arc<dyn Fn() + Send + Sync>;

struct Entry {
    info: RunInfo,
    run_id: u64,
    terminate: Terminator,
    kill: Terminator,
    /// true khi nhân đã thoát và trạng thái đã được dọn xong.
    cleaned: watch::Receiver<bool>,
}

#[derive(Default)]
struct State {
    runs: HashMap<String, Entry>,
    starting: HashSet<String>,
    closing: bool,
    inflight: usize,
    exit_codes: HashMap<String, Option<i32>>,
    next_run: u64,
}

pub struct Launcher {
    store: Arc<Store>,
    engine: Arc<dyn EngineInfo>,
    secrets: Arc<dyn SecretBox>,
    cfg: LauncherConfig,
    hooks: Arc<dyn LaunchHooks>,
    state: Mutex<State>,
    idle: Notify,
    events: broadcast::Sender<String>,
}

type ExitRx = watch::Receiver<Option<Option<i32>>>;

/// (cdp_url, terminate, kill, cleaned) lấy ra dưới khoá `state` để chạy chuỗi dừng.
type StopParts = (String, Arc<dyn Fn() + Send + Sync>, Arc<dyn Fn() + Send + Sync>, watch::Receiver<bool>);

async fn wait_exit(rx: &mut ExitRx) -> Option<i32> {
    let code = match rx.wait_for(|v| v.is_some()).await {
        Ok(r) => (*r).flatten(),
        Err(_) => None,
    };
    code
}

async fn wait_cleaned(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|v| *v).await.map(|_| ());
}

/// Tài nguyên của một lần khởi chạy dở dang; lỗi thì `rollback` dọn hết.
#[derive(Default)]
struct Held {
    keeper: Option<Box<dyn KeeperHandle>>,
    terminate: Option<Terminator>,
    bridge: Option<Box<dyn BridgeHandle>>,
}
/// Lưới an toàn khi tác vụ khởi chạy bị panic: không để nhân/cầu proxy mồ côi.
/// Đường thường (`rollback` hoặc giao tài nguyên khi thành công) đã `take()` hết nên Drop không làm gì.
impl Drop for Held {
    fn drop(&mut self) {
        if let Some(k) = self.keeper.take() {
            k.close();
        }
        if let Some(t) = self.terminate.take() {
            t();
        }
        if let Some(b) = self.bridge.take() {
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(async move { b.close().await });
            }
        }
    }
}

/// Bỏ dấu "đang khởi chạy" và giảm bộ đếm dù thành công, lỗi hay bị huỷ giữa chừng.
struct StartGuard {
    launcher: Arc<Launcher>,
    id: String,
}
impl Drop for StartGuard {
    fn drop(&mut self) {
        {
            let mut st = self.launcher.st();
            st.starting.remove(&self.id);
            st.inflight = st.inflight.saturating_sub(1);
        }
        self.launcher.idle.notify_waiters();
    }
}

struct CleanupGuard {
    launcher: Arc<Launcher>,
    id: String,
    run_id: u64,
    cleaned: watch::Sender<bool>,
}
impl Drop for CleanupGuard {
    fn drop(&mut self) {
        {
            let mut st = self.launcher.st();
            if st.runs.get(&self.id).map(|e| e.run_id) == Some(self.run_id) {
                st.runs.remove(&self.id);
            }
        }
        self.launcher.emit(&self.id);
        self.cleaned.send_replace(true);
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl Launcher {
    pub fn new(
        store: Arc<Store>,
        engine: Arc<dyn EngineInfo>,
        secrets: Arc<dyn SecretBox>,
        config: LauncherConfig,
        hooks: Arc<dyn LaunchHooks>,
    ) -> Arc<Launcher> {
        let (events, _) = broadcast::channel(256);
        Self::with_events(store, engine, secrets, config, hooks, events)
    }

    /// Như `new` nhưng phát sự kiện vào kênh có sẵn (Core dùng chung kênh "change").
    pub fn with_events(
        store: Arc<Store>,
        engine: Arc<dyn EngineInfo>,
        secrets: Arc<dyn SecretBox>,
        config: LauncherConfig,
        hooks: Arc<dyn LaunchHooks>,
        events: broadcast::Sender<String>,
    ) -> Arc<Launcher> {
        Arc::new(Launcher { store, engine, secrets, cfg: config, hooks, state: Mutex::new(State::default()), idle: Notify::new(), events })
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, id: &str) {
        let _ = self.events.send(id.to_string());
    }

    /// Phát profile id mỗi khi trạng thái đổi. Receiver có thể nhận `RecvError::Lagged`
    /// khi đọc chậm; hãy coi đó là "làm mới tất cả".
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.events.subscribe()
    }

    pub fn last_exit_code(&self, id: &str) -> Option<i32> {
        self.st().exit_codes.get(id).copied().flatten()
    }

    pub fn status(&self, id: &str) -> Option<RunInfo> {
        self.st().runs.get(id).map(|e| e.info.clone())
    }

    /// Đang chạy hoặc đang trong quá trình khởi chạy.
    pub fn is_active(&self, id: &str) -> bool {
        let st = self.st();
        st.runs.contains_key(id) || st.starting.contains(id)
    }

    pub async fn launch(self: &Arc<Self>, id: &str, opts: LaunchOptions) -> Result<RunInfo, LaunchError> {
        {
            let mut st = self.st();
            if st.closing {
                return Err(le("Ứng dụng đang thoát"));
            }
            if st.runs.contains_key(id) || st.starting.contains(id) {
                return Err(le("Hồ sơ đang chạy"));
            }
            st.starting.insert(id.to_string());
            st.inflight += 1;
        }
        let guard = StartGuard { launcher: self.clone(), id: id.to_string() };
        // Chạy trong task riêng: bỏ future của người gọi không làm mồ côi nhân/cầu proxy.
        let this = self.clone();
        let id = id.to_string();
        let task = tokio::spawn(async move {
            let _guard = guard;
            let mut held = Held::default();
            match this.do_launch(&id, opts, &mut held).await {
                Ok(info) => Ok(info),
                Err(e) => {
                    this.rollback(&id, &mut held).await;
                    Err(e)
                }
            }
        });
        match task.await {
            Ok(r) => r,
            Err(_) => Err(LaunchError::internal("Lỗi nội bộ")),
        }
    }

    async fn rollback(&self, id: &str, held: &mut Held) {
        if let Some(k) = held.keeper.take() {
            k.close();
        }
        if let Some(t) = held.terminate.take() {
            let _ = tokio::task::spawn_blocking(move || t()).await;
        }
        if let Some(b) = held.bridge.take() {
            b.close().await;
        }
        let _ = tokio::fs::remove_file(self.cfg.profiles_dir.join(id).join(RUN_FILE)).await;
    }

    async fn do_launch(self: &Arc<Self>, id: &str, opts: LaunchOptions, held: &mut Held) -> Result<RunInfo, LaunchError> {
        let profile = self.store.lock().get_profile(id).map_err(li)?;
        let profile = profile.ok_or_else(|| le("Không tìm thấy hồ sơ"))?;
        let exe = self.engine.executable_path().ok_or_else(|| le("Chưa cài nhân trình duyệt"))?;
        let dir = self.cfg.profiles_dir.join(id);
        let screen = profile_screen(&profile);
        let headless = opts.headless || self.cfg.force_headless;
        let mut args = vec![format!("--user-data-dir={}", dir.display())];
        args.extend(fingerprint_args(&profile));
        args.extend(screen_args(screen.as_ref()));
        args.extend(["--remote-debugging-port=0".to_string(), "--no-first-run".into(), "--no-default-browser-check".into()]);
        if running_as_root() {
            args.push("--no-sandbox".into());
        }
        if headless {
            args.push("--headless=new".into());
        }
        let ext_dirs = self.hooks.extension_dirs(id).await?;
        // Nhân tách danh sách bằng dấu phẩy; đường dẫn có dấu phẩy làm nhân treo lúc khởi động.
        if ext_dirs.iter().any(|d| d.to_string_lossy().contains(',')) {
            return Err(le("Đường dẫn extension chứa dấu phẩy nên nhân không nạp được"));
        }
        if !ext_dirs.is_empty() {
            let joined = ext_dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>().join(",");
            args.push(format!("--load-extension={joined}"));
        }
        let mut exit_ip: Option<tokio::task::JoinHandle<Option<String>>> = None;
        let mut last_ip: Option<String> = None;
        if let Some(proxy_id) = &profile.proxy_id {
            let proxy = self.store.lock().get_proxy(proxy_id).map_err(li)?;
            let proxy = proxy.ok_or_else(|| le("Proxy của hồ sơ không còn tồn tại"))?;
            let port = u16::try_from(proxy.port).map_err(|_| le(format!("Proxy {}:{} không kết nối được", proxy.host, proxy.port)))?;
            if self.hooks.check_reachable(&proxy.host, port).await.is_err() {
                return Err(le(format!("Proxy {}:{} không kết nối được", proxy.host, proxy.port)));
            }
            let password = match &proxy.password_encrypted {
                Some(p) if !p.is_empty() => Some(self.secrets.decrypt(p).map_err(li)?),
                _ => None,
            };
            let upstream = Upstream { protocol: proxy.protocol, host: proxy.host.clone(), port, username: proxy.username.clone(), password };
            let bridge = self.hooks.open_bridge(upstream.clone()).await.map_err(li)?;
            args.push(format!("--proxy-server={}", bridge.url()));
            held.bridge = Some(bridge);
            // Tra IP ra ngoài của proxy song song với lúc nhân khởi động, để WebRTC giả hiện đúng IP này
            // (kể cả proxy xoay IP). Tra không được thì dùng IP của lần kiểm tra gần nhất.
            last_ip = proxy.last_ip.clone().filter(|ip| ip.parse::<IpAddr>().is_ok());
            let hooks = self.hooks.clone();
            let fallback = last_ip.clone();
            exit_ip = Some(tokio::spawn(async move {
                let ip = hooks.lookup_exit_ip(&upstream).await;
                match ip {
                    Some(ip) if ip.parse::<IpAddr>().is_ok() => Some(ip),
                    _ => fallback,
                }
            }));
        }
        // Chỉ tạo thư mục dữ liệu sau khi các kiểm tra proxy đã qua.
        tokio::fs::create_dir_all(&dir).await.map_err(li)?;
        let _ = tokio::fs::remove_file(dir.join(CDP_FILE)).await;
        let child = self.hooks.spawn(&exe, &args).map_err(|e| le(format!("Không chạy được nhân trình duyệt: {e}")))?;
        held.terminate = Some(child.terminate.clone());
        let SpawnedChild { pid, terminate, kill, exit } = child;
        let mut exit_wait = exit.clone();
        let (port, path) = tokio::select! {
            biased;
            code = wait_exit(&mut exit_wait) => {
                let code = code.map_or("null".to_string(), |c| c.to_string());
                let tail = process::take_stderr_tail_after_exit(pid).await;
                return Err(le(process::with_stderr_tail(&format!("Nhân thoát ngay khi khởi động (mã {code})"), &tail)));
            }
            r = wait_for_cdp_file(&dir, self.cfg.cdp_timeout) => r.map_err(le)?,
        };
        let info = RunInfo {
            profile_id: id.to_string(),
            pid,
            cdp_port: port,
            cdp_url: format!("ws://127.0.0.1:{port}{path}"),
            started_at: now_ms(),
            headless,
        };
        // Không có IP proxy thì không giả WebRTC: nhân vẫn chặn UDP nên trang không thấy IP nào, không lộ IP thật.
        let ip = match exit_ip {
            Some(h) => h.await.unwrap_or_else(|_| last_ip.clone()),
            None => None,
        };
        let script = match ip {
            Some(ip) => Some(webrtc_spoof_script(&ip).map_err(|e| match e {
                crate::error::CoreError::User(m) => le(m),
                crate::error::CoreError::Internal(m) => li(m),
            })?),
            None => None,
        };
        // Gắn vào tab thất bại thì không chạy, như proxy: thà không mở còn hơn lộ màn hình thật.
        if screen.is_some() || script.is_some() {
            let what = if screen.is_some() { "màn hình giả" } else { "WebRTC giả" };
            let keeper = self
                .hooks
                .keep_pages(&info.cdp_url, PageSpec { screen: screen.clone(), script })
                .await
                .map_err(|e| le(format!("Không đặt được {what}: {e}")))?;
            held.keeper = Some(keeper);
        }
        // Mọi bước có thể lỗi phải xong trước khi đăng ký chạy, để rollback dọn đúng.
        tokio::fs::write(dir.join(RUN_FILE), serde_json::json!({ "pid": info.pid }).to_string()).await.map_err(li)?;
        let version = self.engine.version().map_err(li)?;
        self.store.lock().mark_launched(id, &version).map_err(li)?;
        if exit.borrow().is_some() {
            let tail = process::take_stderr_tail_after_exit(pid).await;
            return Err(le(process::with_stderr_tail("Nhân đã thoát trong lúc khởi động", &tail)));
        }
        // Từ đây không còn lỗi: giao tài nguyên cho tác vụ dọn dẹp.
        let keeper = held.keeper.take();
        let keeper_dead = keeper.as_ref().and_then(|k| k.dead());
        let bridge = held.bridge.take();
        held.terminate = None;
        let (cleaned_tx, cleaned_rx) = watch::channel(false);
        let run_id = {
            let mut st = self.st();
            st.next_run += 1;
            let run_id = st.next_run;
            st.runs.insert(id.to_string(), Entry { info: info.clone(), run_id, terminate, kill, cleaned: cleaned_rx.clone() });
            run_id
        };
        let this = self.clone();
        let pid_s = id.to_string();
        let run_dir = dir.clone();
        let mut exit_rx = exit;
        tokio::spawn(async move {
            // Gỡ khỏi danh sách, phát sự kiện, báo xong: chạy cả khi một bước dọn dẹp bị panic.
            let _fin = CleanupGuard { launcher: this.clone(), id: pid_s.clone(), run_id, cleaned: cleaned_tx };
            let code = wait_exit(&mut exit_rx).await;
            if let Some(k) = keeper {
                k.close();
            }
            this.st().exit_codes.insert(pid_s.clone(), code);
            if let Some(b) = bridge {
                b.close().await;
            }
            let _ = tokio::fs::remove_file(run_dir.join(RUN_FILE)).await;
        });
        if let Some(dead) = keeper_dead {
            self.watch_keeper(id.to_string(), run_id, dead, cleaned_rx.clone());
        }
        if !info.headless {
            self.watch_windows(id.to_string(), run_id, info.cdp_port, cleaned_rx);
        }
        self.emit(id);
        Ok(info)
    }

    /// Bộ giữ tab (màn hình/WebRTC giả) chết khi nhân còn chạy thì dừng hồ sơ: không để chạy mà thiếu lớp giả.
    fn watch_keeper(self: &Arc<Self>, id: String, run_id: u64, mut dead: watch::Receiver<bool>, mut cleaned: watch::Receiver<bool>) {
        let this = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = wait_cleaned(&mut cleaned) => {}
                r = async { dead.wait_for(|v| *v).await.is_ok() } => {
                    // Err: bộ giữ đã đóng chủ động (bên gửi bị bỏ), không phải chết.
                    if r && this.is_same_run(&id, run_id) {
                        this.stop_run(&id, run_id).await;
                    }
                }
            }
        });
    }

    fn is_same_run(&self, id: &str, run_id: u64) -> bool {
        self.st().runs.get(id).map(|e| e.run_id) == Some(run_id)
    }

    /// Trên macOS nhân vẫn chạy ngầm khi người dùng đóng hết cửa sổ. Theo dõi số tab:
    /// đã từng có tab, rồi hai lần kiểm tra liền nhau đều không còn tab nào thì dừng hồ sơ.
    fn watch_windows(self: &Arc<Self>, id: String, run_id: u64, port: u16, mut cleaned: watch::Receiver<bool>) {
        let every = self.cfg.window_watch;
        if every.is_zero() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let mut seen_page = false;
            let mut empty_streak = 0;
            let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = wait_cleaned(&mut cleaned) => return,
                    _ = tick.tick() => {}
                }
                let n = tokio::select! {
                    _ = wait_cleaned(&mut cleaned) => return,
                    n = this.hooks.count_pages(port) => n,
                };
                if !this.is_same_run(&id, run_id) {
                    return;
                }
                let Some(n) = n else { continue }; // không hỏi được thì không kết luận gì
                if n > 0 {
                    seen_page = true;
                    empty_streak = 0;
                    continue;
                }
                if !seen_page {
                    continue;
                }
                empty_streak += 1;
                if empty_streak >= 2 {
                    this.stop(&id).await;
                    return;
                }
            }
        });
    }

    pub async fn stop(&self, id: &str) {
        let found = {
            let st = self.st();
            st.runs.get(id).map(|e| (e.info.cdp_url.clone(), e.terminate.clone(), e.kill.clone(), e.cleaned.clone()))
        };
        self.run_stop(found).await;
    }

    /// Chỉ dừng khi lần chạy hiện tại của `id` vẫn là `run_id`; kiểm và lấy hàm dừng trong cùng một lần giữ khoá.
    async fn stop_run(&self, id: &str, run_id: u64) {
        let found = {
            let st = self.st();
            st.runs.get(id).filter(|e| e.run_id == run_id).map(|e| (e.info.cdp_url.clone(), e.terminate.clone(), e.kill.clone(), e.cleaned.clone()))
        };
        self.run_stop(found).await;
    }

    async fn run_stop(&self, found: Option<StopParts>) {
        let Some((url, terminate, kill, cleaned)) = found else { return };
        // Cả chuỗi dừng chạy trong task riêng: người gọi bị huỷ cũng không làm mất hẹn giờ SIGKILL.
        let hooks = self.hooks.clone();
        let after = self.cfg.kill_after;
        let task = tokio::spawn(async move {
            // Hẹn giờ SIGKILL trước, để lệnh đóng qua CDP có treo thì stop() vẫn có giới hạn thời gian.
            let mut c0 = cleaned.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = tokio::time::sleep(after) => kill(),
                    _ = wait_cleaned(&mut c0) => {}
                }
            });
            let close = async {
                if hooks.close_browser(&url).await.is_err() {
                    let t = terminate.clone();
                    let _ = tokio::task::spawn_blocking(move || t()).await;
                }
            };
            let mut c1 = cleaned.clone();
            tokio::select! {
                _ = close => {}
                _ = wait_cleaned(&mut c1) => {}
            }
            let mut c2 = cleaned;
            wait_cleaned(&mut c2).await;
        });
        let _ = task.await;
    }

    pub async fn stop_all(&self) {
        self.st().closing = true;
        // Chờ các lần khởi chạy dở dang xong (thành công thì đã đăng ký, thất bại thì đã tự dọn) rồi mới dừng.
        loop {
            let notified = self.idle.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.st().inflight == 0 {
                break;
            }
            notified.await;
        }
        let ids: Vec<String> = self.st().runs.keys().cloned().collect();
        futures_util::future::join_all(ids.iter().map(|id| self.stop(id))).await;
    }

    pub async fn cleanup_stale(&self) {
        let Ok(mut rd) = tokio::fs::read_dir(&self.cfg.profiles_dir).await else { return };
        let mut names = Vec::new();
        while let Ok(Some(e)) = rd.next_entry().await {
            names.push(e.file_name());
        }
        futures_util::future::join_all(names.into_iter().map(|name| self.cleanup_one(self.cfg.profiles_dir.join(name)))).await;
    }

    async fn cleanup_one(&self, dir: PathBuf) {
        let run_file = dir.join(RUN_FILE);
        let Ok(raw) = tokio::fs::read_to_string(&run_file).await else { return };
        let pid = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|v| v.get("pid").and_then(|p| p.as_f64()))
            .filter(|p| *p > 0.0 && *p <= u32::MAX as f64)
            .map_or(0, |p| p as u32);
        if pid > 0 {
            if let Some(cmd) = self.hooks.pid_command(pid).await {
                if command_uses_dir(&cmd, &dir) {
                    self.hooks.kill_pid(pid);
                    // Chờ nhân thật sự thoát rồi mới xoá khoá Singleton.
                    for _ in 0..20 {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        match self.hooks.pid_command(pid).await {
                            Some(c) if command_uses_dir(&c, &dir) => {}
                            _ => break,
                        }
                    }
                }
            }
        }
        let _ = tokio::fs::remove_file(&run_file).await;
        for f in LOCK_FILES {
            let _ = tokio::fs::remove_file(dir.join(f)).await;
        }
    }
}
