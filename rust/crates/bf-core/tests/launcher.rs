use async_trait::async_trait;
use bf_core::fingerprint::ScreenSpec;
use bf_core::launcher::process::SpawnedChild;
use bf_core::launcher::*;
use bf_core::page_keeper::PageSpec;
use bf_core::proxy::Upstream;
use bf_core::secrets::SecretBox;
use bf_core::store::{NewProfile, NewProxyRow, ProxyCheckRecord, Store};
use bf_core::types::{Platform, ProxyProtocol};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Plain;
impl SecretBox for Plain {
    fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
        Ok(format!("enc:{p}"))
    }
    fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
        Ok(c.trim_start_matches("enc:").to_string())
    }
}

struct Eng;
impl EngineInfo for Eng {
    fn executable_path(&self) -> Option<PathBuf> {
        Some("/engine/chrome".into())
    }
    fn version(&self) -> Result<String, String> {
        Ok("1.2.3".into())
    }
}

struct NoEng;
impl EngineInfo for NoEng {
    fn executable_path(&self) -> Option<PathBuf> {
        None
    }
    fn version(&self) -> Result<String, String> {
        Ok("1.2.3".into())
    }
}

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<(PathBuf, Vec<String>)>>,
    /// `terminate` (SIGTERM, như child.kill() của Node).
    terminated: Arc<AtomicUsize>,
    /// `kill` (SIGKILL, hẹn giờ kill_after).
    killed: Arc<AtomicUsize>,
    bridges_closed: Arc<AtomicUsize>,
    keepers_closed: Arc<AtomicUsize>,
    opened: Mutex<Vec<Upstream>>,
    /// Nhân thoát ngay (mã 1), không ghi cổng CDP.
    die_before_cdp: bool,
    /// spawn trả lỗi, như ENOENT.
    spawn_err: bool,
    /// Ghi cổng CDP sau từng này.
    delay_cdp: Option<Duration>,
    pages: Mutex<Vec<Option<usize>>>,
    ports: Mutex<Vec<u16>>,
    kept: Mutex<Vec<(String, PageSpec)>>,
    keep_fails: bool,
    exit_ip: Mutex<Option<String>>,
    lookups: Mutex<Vec<Upstream>>,
    unreachable: bool,
    close_hangs: bool,
    exts: Mutex<HashMap<String, Vec<PathBuf>>>,
    ext_err: Option<String>,
    cmd: Mutex<Option<String>>,
    killed_pids: Mutex<Vec<u32>>,
    bridge_panics: bool,
    keep_panics: bool,
    /// Receiver mà FakeKeeper::dead() trả về.
    keeper_dead: Mutex<Option<tokio::sync::watch::Receiver<bool>>>,
    /// Sau kill_pid, pid_command còn trả lệnh khớp thêm từng này lần.
    polls_after_kill: Mutex<Option<usize>>,
}

struct FakeBridge(Arc<AtomicUsize>, bool);
#[async_trait]
impl BridgeHandle for FakeBridge {
    fn url(&self) -> String {
        "http://127.0.0.1:5555".into()
    }
    async fn close(self: Box<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
        if self.1 {
            panic!("bridge close panic");
        }
    }
}
struct FakeKeeper(Arc<AtomicUsize>, Option<tokio::sync::watch::Receiver<bool>>);
impl KeeperHandle for FakeKeeper {
    fn close(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn dead(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.1.clone()
    }
}

#[async_trait]
impl LaunchHooks for Fake {
    async fn extension_dirs(&self, id: &str) -> Result<Vec<PathBuf>, LaunchError> {
        if let Some(e) = &self.ext_err {
            return Err(LaunchError::user(e.clone()));
        }
        Ok(self.exts.lock().unwrap().get(id).cloned().unwrap_or_default())
    }
    fn spawn(&self, exe: &Path, args: &[String]) -> std::io::Result<SpawnedChild> {
        self.calls.lock().unwrap().push((exe.into(), args.to_vec()));
        if self.spawn_err {
            return Err(std::io::Error::other("spawn ENOENT"));
        }
        let dir = args.iter().find_map(|a| a.strip_prefix("--user-data-dir=")).unwrap().to_string();
        let cdp = Path::new(&dir).join("DevToolsActivePort");
        if !self.die_before_cdp {
            match self.delay_cdp {
                None => std::fs::write(cdp, "9333\n/devtools/browser/abc\n").unwrap(),
                Some(d) => {
                    std::thread::spawn(move || {
                        std::thread::sleep(d);
                        let _ = std::fs::write(cdp, "9333\n/devtools/browser/abc\n");
                    });
                }
            }
        }
        let (tx, rx) = tokio::sync::watch::channel(None);
        let tx = Arc::new(tx);
        if self.die_before_cdp {
            tx.send_replace(Some(Some(1)));
        }
        let (t1, t2) = (tx.clone(), tx.clone());
        let (terminated, killed) = (self.terminated.clone(), self.killed.clone());
        Ok(SpawnedChild {
            pid: 4242,
            terminate: Arc::new(move || {
                terminated.fetch_add(1, Ordering::SeqCst);
                t1.send_replace(Some(Some(0)));
            }),
            kill: Arc::new(move || {
                killed.fetch_add(1, Ordering::SeqCst);
                t2.send_replace(Some(Some(0)));
            }),
            exit: rx,
        })
    }
    async fn open_bridge(&self, up: Upstream) -> std::io::Result<Box<dyn BridgeHandle>> {
        self.opened.lock().unwrap().push(up);
        Ok(Box::new(FakeBridge(self.bridges_closed.clone(), self.bridge_panics)))
    }
    async fn check_reachable(&self, _h: &str, _p: u16) -> std::io::Result<()> {
        if self.unreachable {
            Err(std::io::Error::other("refused"))
        } else {
            Ok(())
        }
    }
    async fn close_browser(&self, _url: &str) -> Result<(), String> {
        if self.close_hangs {
            std::future::pending::<()>().await;
        }
        Err("không có CDP thật".into())
    }
    async fn pid_command(&self, _pid: u32) -> Option<String> {
        if !self.killed_pids.lock().unwrap().is_empty() {
            if let Some(n) = self.polls_after_kill.lock().unwrap().as_mut() {
                if *n == 0 {
                    return None;
                }
                *n -= 1;
            }
        }
        self.cmd.lock().unwrap().clone()
    }
    fn kill_pid(&self, pid: u32) {
        self.killed_pids.lock().unwrap().push(pid);
    }
    async fn count_pages(&self, port: u16) -> Option<usize> {
        self.ports.lock().unwrap().push(port);
        let mut p = self.pages.lock().unwrap();
        if p.len() > 1 {
            p.remove(0)
        } else {
            p.first().cloned().flatten()
        }
    }
    async fn keep_pages(&self, url: &str, spec: PageSpec) -> Result<Box<dyn KeeperHandle>, String> {
        if self.keep_fails {
            return Err("hỏng".into());
        }
        if self.keep_panics {
            panic!("keep_pages panic");
        }
        self.kept.lock().unwrap().push((url.to_string(), spec));
        Ok(Box::new(FakeKeeper(self.keepers_closed.clone(), self.keeper_dead.lock().unwrap().clone())))
    }
    async fn lookup_exit_ip(&self, up: &Upstream) -> Option<String> {
        self.lookups.lock().unwrap().push(up.clone());
        self.exit_ip.lock().unwrap().clone()
    }
}

struct Env {
    l: Arc<Launcher>,
    store: Arc<Store>,
    fake: Arc<Fake>,
    dir: tempfile::TempDir,
}

fn build(f: Fake, watch: Duration, kill_after: Duration, store: Arc<Store>, engine: Arc<dyn EngineInfo>) -> Env {
    build_with(f, watch, kill_after, store, engine, |_| {})
}

fn build_with(f: Fake, watch: Duration, kill_after: Duration, store: Arc<Store>, engine: Arc<dyn EngineInfo>, tweak: impl FnOnce(&mut LauncherConfig)) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(f);
    let mut cfg = LauncherConfig::new(dir.path().to_path_buf());
    cfg.cdp_timeout = Duration::from_millis(500);
    cfg.kill_after = kill_after;
    cfg.window_watch = watch;
    tweak(&mut cfg);
    let l = Launcher::new(store.clone(), engine, Arc::new(Plain), cfg, fake.clone());
    Env { l, store, fake, dir }
}

fn setup(f: Fake, watch: Duration) -> Env {
    build(f, watch, Duration::from_millis(500), Arc::new(Store::open_in_memory().unwrap()), Arc::new(Eng))
}

fn new_proxy(store: &Store, protocol: ProxyProtocol, host: &str, port: i64, user: Option<&str>, pw: Option<&str>) -> bf_core::types::Proxy {
    store
        .lock()
        .create_proxy(NewProxyRow { protocol, host: host.into(), port, username: user.map(Into::into), password_encrypted: pw.map(Into::into) })
        .unwrap()
}

fn http_proxy(store: &Store) -> bf_core::types::Proxy {
    new_proxy(store, ProxyProtocol::Http, "9.9.9.9", 8080, None, None)
}

fn profile(store: &Store, np: NewProfile) -> bf_core::types::Profile {
    store.lock().create_profile(np).unwrap()
}

fn named(name: &str) -> NewProfile {
    NewProfile { name: name.into(), ..Default::default() }
}

fn proxied(name: &str, proxy_id: &str) -> NewProfile {
    NewProfile { name: name.into(), proxy_id: Some(proxy_id.into()), ..Default::default() }
}

fn run_file(env: &Env, id: &str) -> PathBuf {
    env.dir.path().join(id).join(".bf-run.json")
}

async fn tick(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

fn headless() -> LaunchOptions {
    LaunchOptions { headless: true }
}

fn count(a: &Arc<AtomicUsize>) -> usize {
    a.load(Ordering::SeqCst)
}

fn pages(seq: &[Option<usize>]) -> Fake {
    Fake { pages: Mutex::new(seq.to_vec()), ..Default::default() }
}

// ---- Launcher: đóng hết cửa sổ thì dừng ----

#[tokio::test]
async fn stops_after_two_consecutive_empty_counts() {
    let env = setup(pages(&[Some(1), Some(2), Some(0), Some(0)]), Duration::from_millis(5));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    tick(150).await;
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(env.l.status(&p.id), None);
    assert_eq!(env.fake.ports.lock().unwrap()[0], 9333);
}

#[tokio::test]
async fn never_had_tabs_does_not_stop() {
    let env = setup(pages(&[Some(0)]), Duration::from_millis(5));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    tick(150).await;
    assert!(env.l.status(&p.id).is_some());
}

#[tokio::test]
async fn single_zero_or_unknown_does_not_stop() {
    let env = setup(pages(&[Some(1), Some(0), Some(1), None, None, Some(0), None, Some(1)]), Duration::from_millis(5));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    tick(150).await;
    assert!(env.l.status(&p.id).is_some());
}

#[tokio::test]
async fn headless_is_not_watched() {
    let env = setup(pages(&[Some(1), Some(0)]), Duration::from_millis(5));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, headless()).await.unwrap();
    tick(150).await;
    assert!(env.fake.ports.lock().unwrap().is_empty());
    assert!(env.l.status(&p.id).is_some());
}

#[tokio::test]
async fn manual_stop_stops_polling() {
    let env = setup(pages(&[Some(1)]), Duration::from_millis(5));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    tick(40).await;
    env.l.stop(&p.id).await;
    let n = env.fake.ports.lock().unwrap().len();
    tick(150).await;
    assert_eq!(env.fake.ports.lock().unwrap().len(), n);
}

// ---- Launcher ----

#[tokio::test]
async fn launches_with_right_flags_and_returns_cdp_info() {
    let env = setup(Fake::default(), Duration::ZERO);
    let p = profile(
        &env.store,
        NewProfile {
            name: "a".into(),
            lang: Some("en-US".into()),
            accept_lang: Some("en-US,en".into()),
            timezone: Some("UTC".into()),
            platform: Some(Platform::Macos),
            ..Default::default()
        },
    );
    let info = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert_eq!((info.cdp_port, info.cdp_url.as_str(), info.pid), (9333, "ws://127.0.0.1:9333/devtools/browser/abc", 4242));
    let (exe, args) = env.fake.calls.lock().unwrap()[0].clone();
    assert_eq!(exe, PathBuf::from("/engine/chrome"));
    assert!(args.contains(&format!("--user-data-dir={}", env.dir.path().join(&p.id).display())));
    assert!(args.contains(&format!("--fingerprint={}", p.seed)));
    assert!(args.contains(&"--timezone=UTC".to_string()) && args.contains(&"--remote-debugging-port=0".to_string()));
    assert!(!args.iter().any(|a| a.starts_with("--proxy-server=")));
    assert_eq!(env.l.status(&p.id), Some(info));
    assert_eq!(env.store.lock().get_profile(&p.id).unwrap().unwrap().engine_version.as_deref(), Some("1.2.3"));
}

#[tokio::test]
async fn refuses_second_launch_while_running() {
    let env = setup(Fake::default(), Duration::ZERO);
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Hồ sơ đang chạy");
    assert_eq!(env.fake.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn engine_not_installed_errors() {
    let env = build(Fake::default(), Duration::ZERO, Duration::from_millis(500), Arc::new(Store::open_in_memory().unwrap()), Arc::new(NoEng));
    let p = profile(&env.store, named("a"));
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Chưa cài nhân trình duyệt");
}

#[tokio::test]
async fn proxy_profile_always_gets_bridge_and_decrypted_password() {
    let env = setup(Fake::default(), Duration::ZERO);
    let x = new_proxy(&env.store, ProxyProtocol::Socks5, "9.9.9.9", 1080, Some("u"), Some("enc:secret"));
    let p = profile(&env.store, proxied("a", &x.id));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let seen = env.fake.opened.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![Upstream { protocol: ProxyProtocol::Socks5, host: "9.9.9.9".into(), port: 1080, username: Some("u".into()), password: Some("secret".into()) }]
    );
    let args = env.fake.calls.lock().unwrap()[0].1.clone();
    assert!(args.contains(&"--proxy-server=http://127.0.0.1:5555".to_string()));
}

#[tokio::test]
async fn unreachable_proxy_does_not_start_engine() {
    let env = setup(Fake { unreachable: true, ..Default::default() }, Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Proxy 9.9.9.9:8080 không kết nối được");
    assert!(env.fake.calls.lock().unwrap().is_empty());
    assert_eq!(env.l.status(&p.id), None);
    assert!(!env.dir.path().join(&p.id).exists());
}

#[tokio::test]
async fn engine_exit_resets_state_closes_bridge_emits_change() {
    let env = setup(Fake::default(), Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let mut rx = env.l.subscribe();
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert!(run_file(&env, &p.id).exists());
    env.l.stop(&p.id).await;
    tick(20).await;
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(env.l.status(&p.id), None);
    assert_eq!(env.l.last_exit_code(&p.id), Some(0));
    assert_eq!(count(&env.fake.bridges_closed), 1);
    assert!(!run_file(&env, &p.id).exists());
    let mut changes = vec![];
    while let Ok(id) = rx.try_recv() {
        changes.push(id);
    }
    assert_eq!(changes, vec![p.id.clone(), p.id.clone()]);
}

#[tokio::test]
async fn engine_exit_before_cdp_errors_and_closes_bridge() {
    let env = setup(Fake { die_before_cdp: true, ..Default::default() }, Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Nhân thoát ngay khi khởi động (mã 1)");
    assert_eq!(count(&env.fake.bridges_closed), 1);
    assert_eq!(env.l.status(&p.id), None);
}

#[tokio::test]
async fn cleanup_stale_kills_leftover_and_removes_locks() {
    let env = setup(Fake::default(), Duration::ZERO);
    let dir = env.dir.path().join("old");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(".bf-run.json"), r#"{"pid":777}"#).unwrap();
    std::fs::write(dir.join("SingletonLock"), "").unwrap();
    *env.fake.cmd.lock().unwrap() = Some(format!("/engine/chrome --user-data-dir={}", dir.display()));
    env.l.cleanup_stale().await;
    assert_eq!(*env.fake.killed_pids.lock().unwrap(), vec![777]);
    assert!(!dir.join(".bf-run.json").exists());
    assert!(!dir.join("SingletonLock").exists());
}

#[tokio::test]
async fn cleanup_stale_ignores_reused_pid() {
    let env = setup(Fake::default(), Duration::ZERO);
    let dir = env.dir.path().join("old");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(".bf-run.json"), r#"{"pid":777}"#).unwrap();
    *env.fake.cmd.lock().unwrap() = Some("/usr/bin/some-other-app".into());
    env.l.cleanup_stale().await;
    assert!(env.fake.killed_pids.lock().unwrap().is_empty());
    assert!(!dir.join(".bf-run.json").exists());
}

#[tokio::test]
async fn spawn_error_is_fast_and_closes_bridge() {
    // Rust: spawn lỗi (ENOENT) trả Err ngay, không có tiến trình con để diệt.
    let env = build(Fake { spawn_err: true, ..Default::default() }, Duration::ZERO, Duration::from_millis(500), Arc::new(Store::open_in_memory().unwrap()), Arc::new(Eng));
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let t0 = std::time::Instant::now();
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Không chạy được nhân trình duyệt: spawn ENOENT");
    assert!(t0.elapsed() < Duration::from_millis(1000));
    assert_eq!(env.fake.calls.lock().unwrap().len(), 1);
    assert_eq!(count(&env.fake.bridges_closed), 1);
    assert_eq!(env.l.status(&p.id), None);
    assert!(!run_file(&env, &p.id).exists());
}

#[tokio::test]
async fn failure_after_engine_started_kills_and_allows_retry() {
    // Node ghi đè store.markLaunched; ở đây dùng trigger SQLite làm UPDATE profile lỗi.
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("bf.db");
    let store = Arc::new(Store::open(&db).unwrap());
    let env = build(Fake::default(), Duration::ZERO, Duration::from_millis(500), store, Arc::new(Eng));
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let side = rusqlite::Connection::open(&db).unwrap();
    side.execute_batch("CREATE TRIGGER fail_update BEFORE UPDATE ON profile BEGIN SELECT RAISE(ABORT, 'db hỏng'); END;").unwrap();
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert!(err.message.contains("db hỏng"), "{}", err.message);
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(count(&env.fake.bridges_closed), 1);
    assert_eq!(env.l.status(&p.id), None);
    assert!(!run_file(&env, &p.id).exists());
    side.execute_batch("DROP TRIGGER fail_update").unwrap();
    let info = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert_eq!(env.l.status(&p.id), Some(info));
    assert_eq!(env.fake.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn cleanup_stale_ignores_same_prefix_dir() {
    let env = setup(Fake::default(), Duration::ZERO);
    let dir = env.dir.path().join("old");
    let sibling = env.dir.path().join("old2");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(".bf-run.json"), r#"{"pid":777}"#).unwrap();
    *env.fake.cmd.lock().unwrap() = Some(format!("/engine/chrome --user-data-dir={} --x", sibling.display()));
    env.l.cleanup_stale().await;
    assert!(env.fake.killed_pids.lock().unwrap().is_empty());
    std::fs::write(dir.join(".bf-run.json"), r#"{"pid":777}"#).unwrap();
    *env.fake.cmd.lock().unwrap() = Some(format!("/engine/chrome --user-data-dir={} --x", dir.display()));
    env.l.cleanup_stale().await;
    assert_eq!(*env.fake.killed_pids.lock().unwrap(), vec![777]);
}

#[tokio::test]
async fn proxy_profile_never_runs_without_proxy_server() {
    let env = setup(Fake::default(), Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let calls = env.fake.calls.lock().unwrap();
    assert!(calls.iter().all(|(_, args)| args.iter().any(|a| a.starts_with("--proxy-server="))));
    assert_eq!(calls.len(), 1);
}

#[tokio::test]
async fn cleanup_errors_still_emit_change_and_stop_ok() {
    // Rust: BridgeHandle::close không thể ném lỗi; thay vào đó làm xoá .bf-run.json lỗi
    // (nó là thư mục không rỗng). Dọn dẹp lỗi vẫn phải phát sự kiện và stop() không hỏng.
    let env = setup(Fake::default(), Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let mut rx = env.l.subscribe();
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let rf = run_file(&env, &p.id);
    std::fs::remove_file(&rf).unwrap();
    std::fs::create_dir(&rf).unwrap();
    std::fs::write(rf.join("x"), "").unwrap();
    env.l.stop(&p.id).await;
    assert_eq!(env.l.status(&p.id), None);
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    assert_eq!(n, 2);
    assert_eq!(count(&env.fake.bridges_closed), 1);
}

#[tokio::test]
async fn is_active_during_launch_running_and_after_stop() {
    let env = setup(Fake::default(), Duration::ZERO);
    let p = profile(&env.store, named("a"));
    assert!(!env.l.is_active(&p.id));
    let (l2, id) = (env.l.clone(), p.id.clone());
    let pending = tokio::spawn(async move { l2.launch(&id, LaunchOptions::default()).await });
    tokio::task::yield_now().await;
    assert!(env.l.is_active(&p.id));
    pending.await.unwrap().unwrap();
    assert!(env.l.is_active(&p.id));
    env.l.stop(&p.id).await;
    assert!(!env.l.is_active(&p.id));
}

#[tokio::test]
async fn stop_all_waits_inflight_and_refuses_new() {
    let env = setup(Fake { delay_cdp: Some(Duration::from_millis(150)), ..Default::default() }, Duration::ZERO);
    let p = profile(&env.store, named("a"));
    let q = profile(&env.store, named("b"));
    let (l2, id) = (env.l.clone(), p.id.clone());
    let pending = tokio::spawn(async move { l2.launch(&id, LaunchOptions::default()).await });
    tick(30).await;
    assert_eq!(env.l.status(&p.id), None);
    env.l.stop_all().await;
    assert_eq!(env.fake.calls.lock().unwrap().len(), 1);
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(env.l.status(&p.id), None);
    assert!(!env.l.is_active(&p.id));
    let _ = pending.await;
    let err = env.l.launch(&q.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Ứng dụng đang thoát");
    assert!(env.l.launch(&q.id, LaunchOptions::default()).await.is_err());
    assert_eq!(env.fake.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn stop_finishes_even_if_cdp_close_hangs() {
    let env = build(Fake { close_hangs: true, ..Default::default() }, Duration::ZERO, Duration::from_millis(30), Arc::new(Store::open_in_memory().unwrap()), Arc::new(Eng));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    env.l.stop(&p.id).await;
    // Hẹn giờ kill_after dùng SIGKILL (`kill`), không phải `terminate`.
    assert_eq!(count(&env.fake.killed), 1);
    assert_eq!(count(&env.fake.terminated), 0);
    assert_eq!(env.l.status(&p.id), None);
}

#[tokio::test]
async fn headless_flag_and_runinfo() {
    let env = setup(Fake::default(), Duration::ZERO);
    let p = profile(&env.store, named("a"));
    let info = env.l.launch(&p.id, headless()).await.unwrap();
    assert!(env.fake.calls.lock().unwrap()[0].1.contains(&"--headless=new".to_string()));
    assert!(info.headless);
    env.l.stop(&p.id).await;
    let again = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert!(!env.fake.calls.lock().unwrap()[1].1.contains(&"--headless=new".to_string()));
    assert!(!again.headless);
}

#[tokio::test]
async fn force_headless_overrides_headful_request() {
    let env = build_with(Fake::default(), Duration::ZERO, Duration::from_millis(500), Arc::new(Store::open_in_memory().unwrap()), Arc::new(Eng), |c| c.force_headless = true);
    let p = profile(&env.store, named("a"));
    let info = env.l.launch(&p.id, LaunchOptions { headless: false }).await.unwrap();
    assert!(env.fake.calls.lock().unwrap()[0].1.contains(&"--headless=new".to_string()));
    assert!(info.headless);
}

#[tokio::test]
async fn force_headless_is_not_window_watched() {
    // Trang đếm 0 cửa sổ: nếu bị theo dõi thì hồ sơ sẽ bị dừng.
    let env = build_with(pages(&[Some(1), Some(0)]), Duration::from_millis(5), Duration::from_millis(500), Arc::new(Store::open_in_memory().unwrap()), Arc::new(Eng), |c| c.force_headless = true);
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    tick(150).await;
    assert!(env.fake.ports.lock().unwrap().is_empty());
    assert!(env.l.status(&p.id).is_some());
}

#[tokio::test]
async fn no_sandbox_only_when_root_on_linux() {
    let env = setup(Fake::default(), Duration::ZERO);
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let has = env.fake.calls.lock().unwrap()[0].1.contains(&"--no-sandbox".to_string());
    #[cfg(target_os = "linux")]
    assert_eq!(has, unsafe { libc::geteuid() } == 0);
    #[cfg(not(target_os = "linux"))]
    assert!(!has);
}

#[tokio::test]
async fn load_extension_flag() {
    let env = setup(Fake::default(), Duration::ZERO);
    let a = profile(&env.store, named("a"));
    let b = profile(&env.store, named("b"));
    env.fake.exts.lock().unwrap().insert(a.id.clone(), vec!["/data/extensions/e1".into(), "/data/extensions/e2".into()]);
    env.l.launch(&a.id, LaunchOptions::default()).await.unwrap();
    env.l.launch(&b.id, LaunchOptions::default()).await.unwrap();
    let calls = env.fake.calls.lock().unwrap();
    assert!(calls[0].1.contains(&"--load-extension=/data/extensions/e1,/data/extensions/e2".to_string()));
    assert!(!calls[1].1.iter().any(|x| x.starts_with("--load-extension")));
}

#[tokio::test]
async fn extension_path_with_comma_rejected_before_spawn() {
    let env = setup(Fake::default(), Duration::ZERO);
    let p = profile(&env.store, named("a"));
    env.fake.exts.lock().unwrap().insert(p.id.clone(), vec!["/data/a,b/e1".into()]);
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Đường dẫn extension chứa dấu phẩy nên nhân không nạp được");
    assert!(env.fake.calls.lock().unwrap().is_empty());
    assert!(!env.l.is_active(&p.id));
}

#[tokio::test]
async fn extension_dirs_error_fails_launch_without_leftover_state() {
    let env = setup(Fake { ext_err: Some("Thiếu file của extension".into()), ..Default::default() }, Duration::ZERO);
    let p = profile(&env.store, named("a"));
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Thiếu file của extension");
    assert!(env.fake.calls.lock().unwrap().is_empty());
    assert!(!env.l.is_active(&p.id));
}

// ---- Launcher: màn hình giả ----

#[tokio::test]
async fn screen_flags_and_keeper() {
    let env = setup(Fake::default(), Duration::ZERO);
    let plain = profile(&env.store, named("a"));
    env.l.launch(&plain.id, LaunchOptions::default()).await.unwrap();
    assert!(!env.fake.calls.lock().unwrap()[0].1.iter().any(|a| a.contains("site-isolation")));
    assert!(env.fake.kept.lock().unwrap().is_empty());

    let p = profile(&env.store, NewProfile { name: "b".into(), screen_width: Some(1366), screen_height: Some(768), screen_scale: Some(1.0), ..Default::default() });
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    {
        let args = env.fake.calls.lock().unwrap()[1].1.clone();
        assert!(args.contains(&"--disable-site-isolation-trials".to_string()));
        assert!(args.contains(&"--disable-features=IsolateOrigins,site-per-process".to_string()));
        assert!(args.contains(&"--window-size=1280,688".to_string()));
    }
    assert_eq!(
        *env.fake.kept.lock().unwrap(),
        vec![("ws://127.0.0.1:9333/devtools/browser/abc".to_string(), PageSpec { screen: Some(ScreenSpec { width: 1366, height: 768, scale: 1.0 }), script: None })]
    );
    env.l.stop(&p.id).await;
    assert_eq!(count(&env.fake.keepers_closed), 1);
}

#[tokio::test]
async fn screen_keeper_failure_does_not_run() {
    let env = setup(Fake { keep_fails: true, ..Default::default() }, Duration::ZERO);
    let p = profile(&env.store, NewProfile { name: "b".into(), screen_width: Some(1920), screen_height: Some(1080), ..Default::default() });
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Không đặt được màn hình giả: hỏng");
    assert_eq!(count(&env.fake.terminated), 1);
    assert!(!env.l.is_active(&p.id));
}

// ---- Launcher: WebRTC hiện IP proxy ----

#[tokio::test]
async fn webrtc_lookup_via_right_proxy_with_decrypted_password() {
    let env = setup(Fake::default(), Duration::ZERO);
    *env.fake.exit_ip.lock().unwrap() = Some("198.51.100.9".into());
    let x = new_proxy(&env.store, ProxyProtocol::Socks5, "9.9.9.9", 1080, Some("u"), Some("enc:secret"));
    let p = profile(&env.store, proxied("a", &x.id));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert_eq!(
        *env.fake.lookups.lock().unwrap(),
        vec![Upstream { protocol: ProxyProtocol::Socks5, host: "9.9.9.9".into(), port: 1080, username: Some("u".into()), password: Some("secret".into()) }]
    );
    {
        let kept = env.fake.kept.lock().unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].1.screen, None);
        assert!(kept[0].1.script.as_deref().unwrap().contains("const IP = \"198.51.100.9\";"));
    }
    env.l.stop(&p.id).await;
    assert_eq!(count(&env.fake.keepers_closed), 1);
}

#[tokio::test]
async fn webrtc_falls_back_to_last_check_ip() {
    let env = setup(Fake::default(), Duration::ZERO);
    let x = http_proxy(&env.store);
    env.store
        .lock()
        .save_proxy_check(&x.id, &ProxyCheckRecord { ok: true, ip: Some("192.0.2.44".into()), country: Some("US".into()), timezone: Some("America/New_York".into()), error: None })
        .unwrap();
    let p = profile(&env.store, proxied("a", &x.id));
    // lookup_exit_ip trả None (tra lỗi/hết giờ).
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert!(env.fake.kept.lock().unwrap()[0].1.script.as_deref().unwrap().contains("\"192.0.2.44\""));
}

#[tokio::test]
async fn webrtc_ignores_garbage_ip() {
    let env = setup(Fake::default(), Duration::ZERO);
    *env.fake.exit_ip.lock().unwrap() = Some("\"; alert(1); \"".into());
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert!(env.fake.kept.lock().unwrap().is_empty());
    assert!(env.l.is_active(&p.id));
}

#[tokio::test]
async fn no_ip_still_launches_without_spoof() {
    let env = setup(Fake::default(), Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert!(env.fake.kept.lock().unwrap().is_empty());
}

#[tokio::test]
async fn no_proxy_no_lookup_no_spoof() {
    let env = setup(Fake::default(), Duration::ZERO);
    *env.fake.exit_ip.lock().unwrap() = Some("1.1.1.1".into());
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert_eq!(env.fake.lookups.lock().unwrap().len(), 0);
    assert!(env.fake.kept.lock().unwrap().is_empty());
}

#[tokio::test]
async fn screen_and_proxy_in_one_keeper() {
    let env = setup(Fake::default(), Duration::ZERO);
    *env.fake.exit_ip.lock().unwrap() = Some("2001:db8::1".into());
    let x = http_proxy(&env.store);
    let p = profile(&env.store, NewProfile { name: "a".into(), proxy_id: Some(x.id.clone()), screen_width: Some(1920), screen_height: Some(1080), ..Default::default() });
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let kept = env.fake.kept.lock().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].1.screen, Some(ScreenSpec { width: 1920, height: 1080, scale: 1.0 }));
    assert!(kept[0].1.script.as_deref().unwrap().contains("\"2001:db8::1\""));
}

#[tokio::test]
async fn webrtc_keeper_failure_does_not_run() {
    let env = setup(Fake { keep_fails: true, ..Default::default() }, Duration::ZERO);
    *env.fake.exit_ip.lock().unwrap() = Some("1.2.3.4".into());
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert_eq!(err.message, "Không đặt được WebRTC giả: hỏng");
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(count(&env.fake.bridges_closed), 1);
}

// ---- Fix round 1 ----

#[tokio::test]
async fn dropped_launch_future_does_not_orphan_engine() {
    let env = setup(Fake { delay_cdp: Some(Duration::from_millis(150)), ..Default::default() }, Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let r = tokio::time::timeout(Duration::from_millis(40), env.l.launch(&p.id, LaunchOptions::default())).await;
    assert!(r.is_err());
    tick(500).await;
    // Hoặc đã đăng ký, hoặc đã rollback hoàn toàn; không bao giờ spawn rồi không theo dõi.
    if env.l.status(&p.id).is_some() {
        env.l.stop(&p.id).await;
        assert_eq!(count(&env.fake.terminated), 1);
    } else {
        assert_eq!(count(&env.fake.terminated), 1);
    }
    assert_eq!(count(&env.fake.bridges_closed), 1);
    assert!(!env.l.is_active(&p.id));
    assert_eq!(env.l.status(&p.id), None);
}

#[tokio::test]
async fn dropped_stop_future_still_kills_after_kill_after() {
    let env = build(Fake { close_hangs: true, ..Default::default() }, Duration::ZERO, Duration::from_millis(30), Arc::new(Store::open_in_memory().unwrap()), Arc::new(Eng));
    let p = profile(&env.store, named("a"));
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    let r = tokio::time::timeout(Duration::from_millis(1), env.l.stop(&p.id)).await;
    assert!(r.is_err());
    tick(200).await;
    assert_eq!(count(&env.fake.killed), 1);
    assert_eq!(env.l.status(&p.id), None);
}

#[tokio::test]
async fn internal_errors_map_to_core_internal() {
    let env = setup(Fake::default(), Duration::ZERO);
    let err = env.l.launch("khong-co", LaunchOptions::default()).await.unwrap_err();
    assert!(!err.internal);
    assert!(matches!(bf_core::error::CoreError::from(err), bf_core::error::CoreError::User(m) if m == "Không tìm thấy hồ sơ"));
    let e = LaunchError::internal("x");
    assert!(matches!(bf_core::error::CoreError::from(e), bf_core::error::CoreError::Internal(_)));
}

#[tokio::test]
async fn panic_in_cleanup_still_removes_entry_and_emits_change() {
    let env = setup(Fake { bridge_panics: true, ..Default::default() }, Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, proxied("a", &x.id));
    let mut rx = env.l.subscribe();
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    env.l.stop(&p.id).await;
    assert_eq!(env.l.status(&p.id), None);
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    assert_eq!(n, 2);
}

#[tokio::test]
async fn panic_after_spawn_still_terminates_engine_and_closes_bridge() {
    let env = setup(Fake { keep_panics: true, ..Default::default() }, Duration::ZERO);
    let x = http_proxy(&env.store);
    let p = profile(&env.store, NewProfile { name: "a".into(), proxy_id: Some(x.id.clone()), screen_width: Some(1920), screen_height: Some(1080), ..Default::default() });
    let err = env.l.launch(&p.id, LaunchOptions::default()).await.unwrap_err();
    assert!(err.internal);
    tick(100).await;
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(count(&env.fake.bridges_closed), 1);
    assert_eq!(env.l.status(&p.id), None);
    assert!(!env.l.is_active(&p.id));
}

#[tokio::test]
async fn keeper_death_stops_profile_but_explicit_stop_does_not_need_it() {
    let (dead_tx, dead_rx) = tokio::sync::watch::channel(false);
    let env = setup(Fake { keeper_dead: Mutex::new(Some(dead_rx)), ..Default::default() }, Duration::ZERO);
    let p = profile(&env.store, NewProfile { name: "a".into(), screen_width: Some(1920), screen_height: Some(1080), ..Default::default() });
    let mut rx = env.l.subscribe();
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    assert!(env.l.status(&p.id).is_some());
    dead_tx.send_replace(true);
    tick(150).await;
    assert_eq!(env.l.status(&p.id), None);
    assert_eq!(count(&env.fake.terminated), 1);
    assert_eq!(count(&env.fake.keepers_closed), 1);
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    assert_eq!(n, 2, "launch + stop đều phát sự kiện");
}

#[tokio::test]
async fn cleanup_stale_waits_for_process_exit_before_removing_locks() {
    let env = setup(Fake { polls_after_kill: Mutex::new(Some(3)), ..Default::default() }, Duration::ZERO);
    let dir = env.dir.path().join("old");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(".bf-run.json"), r#"{"pid":777}"#).unwrap();
    std::fs::write(dir.join("SingletonLock"), "").unwrap();
    *env.fake.cmd.lock().unwrap() = Some(format!("/engine/chrome --user-data-dir={}", dir.display()));
    env.l.cleanup_stale().await;
    assert_eq!(*env.fake.polls_after_kill.lock().unwrap(), Some(0), "đã hỏi lại đến khi nhân thoát");
    assert!(!dir.join("SingletonLock").exists());
}

#[tokio::test]
async fn stale_keeper_death_does_not_stop_new_run() {
    let (dead_tx, dead_rx) = tokio::sync::watch::channel(false);
    let env = setup(Fake { keeper_dead: Mutex::new(Some(dead_rx)), ..Default::default() }, Duration::ZERO);
    let p = profile(&env.store, NewProfile { name: "a".into(), screen_width: Some(1920), screen_height: Some(1080), ..Default::default() });
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    env.l.stop(&p.id).await;
    assert_eq!(env.l.status(&p.id), None);
    // Lần chạy mới dùng keeper mới (cờ chết riêng).
    let (_dead_tx2, dead_rx2) = tokio::sync::watch::channel(false);
    *env.fake.keeper_dead.lock().unwrap() = Some(dead_rx2);
    env.l.launch(&p.id, LaunchOptions::default()).await.unwrap();
    dead_tx.send_replace(true);
    tick(200).await;
    assert!(env.l.status(&p.id).is_some(), "keeper cũ báo chết muộn không được dừng lần chạy mới");
}

#[tokio::test]
async fn cleanup_stale_runs_dirs_in_parallel() {
    let env = setup(Fake { polls_after_kill: Mutex::new(Some(12)), ..Default::default() }, Duration::ZERO);
    let mut cmd = String::from("/engine/chrome");
    for n in ["a", "b", "c"] {
        let dir = env.dir.path().join(n);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(".bf-run.json"), r#"{"pid":777}"#).unwrap();
        std::fs::write(dir.join("SingletonLock"), "").unwrap();
        cmd.push_str(&format!(" --user-data-dir={}", dir.display()));
    }
    *env.fake.cmd.lock().unwrap() = Some(cmd);
    let t = std::time::Instant::now();
    env.l.cleanup_stale().await;
    assert!(t.elapsed() < Duration::from_millis(900), "{:?}", t.elapsed());
    for n in ["a", "b", "c"] {
        assert!(!env.dir.path().join(n).join("SingletonLock").exists());
    }
}
