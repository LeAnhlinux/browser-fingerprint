// Chạy: BF_TEST_ENGINES_DIR=$PWD/../packages/core/.engines cargo test -p bf-core --test engine_real -- --ignored --test-threads=1
#[path = "support/mod.rs"]
mod support;
use async_trait::async_trait;
use bf_core::cdp::CdpSession;
use bf_core::engine::{engine_release_for, EngineManager, SystemExtractor};
use bf_core::fingerprint::{fingerprint_args, host_platform};
use bf_core::fingerprint_probe::{probe_fingerprint, ProbeResult};
use bf_core::launcher::process::pid_command;
use bf_core::launcher::{DefaultHooks, LaunchHooks, LaunchOptions, Launcher, LauncherConfig, RunInfo};
use bf_core::proxy::Upstream;
use bf_core::secrets::SecretBox;
use bf_core::store::{NewProfile, NewProxyRow, Store};
use bf_core::types::{Profile, ProxyProtocol};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn engine() -> Option<Arc<EngineManager>> {
    let dir = std::env::var("BF_TEST_ENGINES_DIR").ok()?;
    let os = host_platform().as_str();
    let m = EngineManager::new(PathBuf::from(dir), engine_release_for(os), Arc::new(SystemExtractor));
    m.executable_path()?;
    Some(Arc::new(m))
}

macro_rules! need_engine {
    () => {
        match engine() {
            Some(e) => e,
            None => {
                eprintln!("bỏ qua: chưa đặt BF_TEST_ENGINES_DIR hoặc chưa có nhân");
                return;
            }
        }
    };
}

const PROXY_IP: &str = "203.0.113.50";

struct Plain;
impl SecretBox for Plain {
    fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
        Ok(format!("enc:{p}"))
    }
    fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
        Ok(c.trim_start_matches("enc:").to_string())
    }
}

/// DefaultHooks, chỉ khác là tra IP ra ngoài trả giá trị cố định (không ra Internet).
struct FixedIp(Option<String>);
#[async_trait]
impl LaunchHooks for FixedIp {
    async fn lookup_exit_ip(&self, _up: &Upstream) -> Option<String> {
        self.0.clone()
    }
}

struct Rig {
    store: Arc<Store>,
    launcher: Arc<Launcher>,
    dir: tempfile::TempDir,
}

fn rig_with(eng: Arc<EngineManager>, hooks: Arc<dyn LaunchHooks>, watch: Duration) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let mut cfg = LauncherConfig::new(dir.path().join("profiles"));
    cfg.window_watch = watch;
    let launcher = Launcher::new(store.clone(), eng, Arc::new(Plain), cfg, hooks);
    Rig { store, launcher, dir }
}

fn rig(eng: Arc<EngineManager>, ip: Option<&str>) -> Rig {
    rig_with(eng, Arc::new(FixedIp(ip.map(Into::into))), Duration::ZERO)
}

fn proxied_profile(r: &Rig, proxy_port: u16, np: NewProfile) -> Profile {
    let enc = Plain.encrypt("p@ss").unwrap();
    let g = r.store.lock();
    let proxy = g
        .create_proxy(NewProxyRow { protocol: ProxyProtocol::Http, host: "127.0.0.1".into(), port: proxy_port as i64, username: Some("user".into()), password_encrypted: Some(enc) })
        .unwrap();
    g.create_profile(NewProfile { proxy_id: Some(proxy.id), ..np }).unwrap()
}

async fn launch(r: &Rig, id: &str, headless: bool) -> RunInfo {
    r.launcher.launch(id, LaunchOptions { headless }).await.unwrap_or_else(|e| panic!("launch: {e}"))
}

async fn wait_for<F: FnMut() -> bool>(mut f: F, secs: u64) -> bool {
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    while tokio::time::Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    f()
}

async fn eval(page: &CdpSession, expr: &str) -> Value {
    let r = page.call("Runtime.evaluate", json!({ "expression": expr, "returnByValue": true, "awaitPromise": true })).await.unwrap();
    assert!(r.get("exceptionDetails").is_none(), "lỗi script: {r}");
    r["result"]["value"].clone()
}

async fn open_page(run: &RunInfo, target_id: &str) -> CdpSession {
    CdpSession::open(&format!("ws://127.0.0.1:{}/devtools/page/{target_id}", run.cdp_port), Duration::from_secs(10)).await.unwrap()
}

async fn browser(run: &RunInfo) -> CdpSession {
    CdpSession::open(&run.cdp_url, Duration::from_secs(10)).await.unwrap()
}

async fn first_page(b: &CdpSession) -> String {
    for _ in 0..50 {
        let t = b.call("Target.getTargets", json!({})).await.unwrap();
        if let Some(id) = t["targetInfos"].as_array().unwrap().iter().find(|t| t["type"] == "page").and_then(|t| t["targetId"].as_str()) {
            return id.to_string();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("không có tab nào");
}

async fn navigate(page: &CdpSession, url: &str) {
    page.call("Page.navigate", json!({ "url": url })).await.unwrap();
    for _ in 0..50 {
        let v = eval(page, "location.href + '|' + document.readyState").await;
        let v = v.as_str().unwrap_or("");
        if v.starts_with(url) && v.ends_with("complete") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("không điều hướng được tới {url}");
}

fn lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // chỉ chọn tuyến, không gửi gì
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

async fn lan_target(ip: std::net::IpAddr, body: &'static str) -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::AsyncWriteExt;
    let l = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let h = heads.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let h = h.clone();
            tokio::spawn(async move {
                if let Some((head, _)) = support::read_head(&mut s).await {
                    h.lock().unwrap().push(head);
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
        }
    });
    (port, heads)
}

fn profile_args(r: &Rig, np: NewProfile) -> (Profile, Vec<String>) {
    let p = r.store.lock().create_profile(np).unwrap();
    let a = fingerprint_args(&p);
    (p, a)
}

// 1
#[tokio::test]
#[ignore]
async fn probe_reads_gpu_cpu_ram_and_regenerate_changes() {
    let eng = need_engine!();
    let exe = eng.executable_path().unwrap();
    let r = rig(eng, None);
    let plat = host_platform();
    let np = NewProfile { name: "do".into(), platform: Some(plat), timezone: Some("Asia/Tokyo".into()), lang: Some("ja-JP".into()), accept_lang: Some("ja-JP,ja".into()), ..Default::default() };
    let (p, args) = profile_args(&r, np);
    let a: ProbeResult = probe_fingerprint(&exe, &args, Duration::from_secs(30)).await.unwrap();
    assert!(!a.user_agent.contains("Headless"), "{}", a.user_agent);
    assert!(a.cores.unwrap_or(0) > 0);
    assert!([8.0, 16.0, 32.0].contains(&a.memory.unwrap()), "{:?}", a.memory);
    assert!(a.gpu_renderer.as_deref().unwrap_or("").contains("ANGLE"), "{:?}", a.gpu_renderer);
    assert_eq!(a.timezone, "Asia/Tokyo");
    assert_eq!(a.languages[0], "ja-JP");
    let mut seen = std::collections::HashSet::new();
    seen.insert(format!("{:?}|{:?}", a.gpu_renderer, a.cores));
    for seed in [11_i64, 222_222, 33_333_333] {
        r.store.lock().set_seed(&p.id, seed).unwrap();
        let p2 = r.store.lock().get_profile(&p.id).unwrap().unwrap();
        let b = probe_fingerprint(&exe, &fingerprint_args(&p2), Duration::from_secs(30)).await.unwrap();
        seen.insert(format!("{:?}|{:?}", b.gpu_renderer, b.cores));
    }
    assert!(seen.len() > 1, "mọi seed ra cùng một bộ: {seen:?}");
    eprintln!("probe: {a:?}; bộ khác nhau: {}", seen.len());
}

// 2
#[tokio::test]
#[ignore]
async fn proxy_profile_routes_through_authenticated_proxy() {
    let eng = need_engine!();
    let (proxy_port, seen) = support::http_proxy("user", "p@ss").await;
    // Nhân bỏ qua proxy với đích loopback, nên trang đích phải nghe trên địa chỉ máy không phải loopback
    // (vẫn là mạng cục bộ, không ra Internet; không gửi gói nào để dò địa chỉ).
    let Some(lan) = lan_ip() else {
        eprintln!("bỏ qua: máy không có địa chỉ mạng không phải loopback");
        return;
    };
    let (target_port, heads) = lan_target(lan, "ok").await;
    let r = rig(eng, Some(PROXY_IP));
    let p = proxied_profile(&r, proxy_port, NewProfile { name: "proxy".into(), ..Default::default() });
    let run = launch(&r, &p.id, true).await;
    let b = browser(&run).await;
    let page = open_page(&run, &first_page(&b).await).await;
    let url = format!("http://{lan}:{target_port}/");
    navigate(&page, &url).await;
    let body = eval(&page, "document.body.innerText").await;
    assert_eq!(body, "ok");
    tokio::time::sleep(Duration::from_millis(500)).await; // chờ favicon (nếu có)
    let pages = heads.lock().unwrap().iter().filter(|h| h.starts_with("GET / ")).count();
    assert_eq!(pages, 1, "trang đích phải nhận đúng 1 request trang: {:?}", heads.lock().unwrap());
    assert!(seen.load(Ordering::SeqCst) >= 1, "proxy giả không thấy request nào");
    page.close();
    b.close();
    r.launcher.stop(&p.id).await;
    assert!(r.launcher.status(&p.id).is_none());
}

const WEBRTC_PROBE: &str = r#"(async () => {
  const pc = new RTCPeerConnection({ iceServers: [{ urls: 'stun:127.0.0.1:9' }] });
  pc.createDataChannel('x');
  const cands = [];
  const done = new Promise((res) => {
    pc.onicecandidate = (e) => { if (e.candidate) cands.push(e.candidate.candidate); else res(); };
  });
  await pc.setLocalDescription(await pc.createOffer());
  await Promise.race([done, new Promise((r) => setTimeout(r, 8000))]);
  const ctor = String(RTCPeerConnection);
  pc.close();
  return { cands, ctor };
})()"#;

fn check_webrtc(v: &Value, ip: &str, where_: &str) {
    let cands: Vec<&str> = v["cands"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(cands.iter().any(|c| c.contains(".local ") && c.contains("typ host")), "{where_}: thiếu ứng viên .local: {cands:?}");
    assert!(cands.iter().any(|c| c.contains("typ srflx") && c.contains(&format!(" {ip} "))), "{where_}: thiếu srflx {ip}: {cands:?}");
    assert_eq!(v["ctor"], "function RTCPeerConnection() { [native code] }", "{where_}");
}

// 3
#[tokio::test]
#[ignore]
async fn webrtc_shows_proxy_ip_in_every_tab_kind() {
    let eng = need_engine!();
    let (proxy_port, _seen) = support::http_proxy("user", "p@ss").await;
    let (target_port, _hits) = support::target_server("<iframe src=\"about:blank\"></iframe>").await;
    let r = rig(eng, Some(PROXY_IP));
    let p = proxied_profile(&r, proxy_port, NewProfile { name: "webrtc".into(), ..Default::default() });
    let run = launch(&r, &p.id, true).await;
    let b = browser(&run).await;
    let url = format!("http://127.0.0.1:{target_port}/");

    // 1. tab đầu sau khi điều hướng
    let first = open_page(&run, &first_page(&b).await).await;
    navigate(&first, &url).await;
    check_webrtc(&eval(&first, WEBRTC_PROBE).await, PROXY_IP, "tab đầu");
    // 4. iframe about:blank (cùng tab đầu)
    let ifr = format!("(async () => {{ const f = document.querySelector('iframe'); return await f.contentWindow.eval({:?}); }})()", WEBRTC_PROBE);
    check_webrtc(&eval(&first, &ifr).await, PROXY_IP, "iframe about:blank");
    first.close();
    // 2. tab mới từ about:blank, 3. tab từ chrome://newtab/
    for (label, start) in [("tab about:blank", "about:blank"), ("tab chrome://newtab/", "chrome://newtab/")] {
        let t = b.call("Target.createTarget", json!({ "url": start })).await.unwrap();
        let page = open_page(&run, t["targetId"].as_str().unwrap()).await;
        if start == "about:blank" {
            navigate(&page, &url).await;
        } else {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        check_webrtc(&eval(&page, WEBRTC_PROBE).await, PROXY_IP, label);
        page.close();
    }
    b.close();
    r.launcher.stop(&p.id).await;
}

// 4
#[tokio::test]
#[ignore]
async fn no_exit_ip_means_no_candidates() {
    let eng = need_engine!();
    let (proxy_port, _s) = support::http_proxy("user", "p@ss").await;
    let (target_port, _h) = support::target_server("ok").await;
    let r = rig(eng, None);
    let p = proxied_profile(&r, proxy_port, NewProfile { name: "noip".into(), ..Default::default() });
    assert!(r.store.lock().get_proxy(p.proxy_id.as_ref().unwrap()).unwrap().unwrap().last_ip.is_none());
    let run = launch(&r, &p.id, true).await;
    let b = browser(&run).await;
    let page = open_page(&run, &first_page(&b).await).await;
    navigate(&page, &format!("http://127.0.0.1:{target_port}/")).await;
    let v = eval(&page, WEBRTC_PROBE).await;
    let cands = v["cands"].as_array().unwrap();
    assert!(cands.is_empty(), "không được có ứng viên nào: {cands:?}");
    assert!(r.launcher.status(&p.id).is_some());
    page.close();
    b.close();
    r.launcher.stop(&p.id).await;
}

// 5
#[tokio::test]
#[ignore]
async fn screen_spoof_applies_before_first_script() {
    let eng = need_engine!();
    let r = rig(eng, None);
    let p = r.store.lock().create_profile(NewProfile { name: "man".into(), screen_width: Some(1366), screen_height: Some(768), screen_scale: Some(2.0), ..Default::default() }).unwrap();
    let page_html: &'static str = "<!doctype html><html><head><script>document.title = screen.width + 'x' + screen.height;</script></head><body>x</body></html>";
    let (port, _h) = support::target_server(page_html).await;
    let url = format!("http://127.0.0.1:{port}/");
    let run = launch(&r, &p.id, true).await;
    let b = browser(&run).await;
    let first = first_page(&b).await;
    let second = b.call("Target.createTarget", json!({ "url": "about:blank" })).await.unwrap()["targetId"].as_str().unwrap().to_string();
    for id in [first, second] {
        let page = open_page(&run, &id).await;
        navigate(&page, &url).await;
        assert_eq!(eval(&page, "document.title").await, "1366x768");
        page.close();
    }
    b.close();
    r.launcher.stop(&p.id).await;
}

// 6
#[tokio::test]
#[ignore]
async fn closing_all_windows_stops_profile() {
    if std::env::var("BF_TEST_HEADFUL").ok().as_deref() != Some("1") {
        eprintln!("bỏ qua: cần màn hình, đặt BF_TEST_HEADFUL=1");
        return;
    }
    let eng = need_engine!();
    let r = rig_with(eng, Arc::new(DefaultHooks), Duration::from_millis(300));
    let p = r.store.lock().create_profile(NewProfile { name: "cua-so".into(), ..Default::default() }).unwrap();
    let run = launch(&r, &p.id, false).await;
    let b = browser(&run).await;
    let _ = first_page(&b).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(r.launcher.status(&p.id).is_some());
    let t = b.call("Target.getTargets", json!({})).await.unwrap();
    for t in t["targetInfos"].as_array().unwrap().iter().filter(|t| t["type"] == "page") {
        let _ = b.call("Target.closeTarget", json!({ "targetId": t["targetId"] })).await;
    }
    b.close();
    let l = r.launcher.clone();
    let id = p.id.clone();
    let stopped = wait_for(|| l.status(&id).is_none(), 5).await;
    if !stopped {
        r.launcher.stop(&p.id).await;
    }
    assert!(stopped, "hồ sơ vẫn chạy sau khi đóng mọi tab");
}

// 7
#[tokio::test]
#[ignore]
async fn stale_cleanup_kills_orphan() {
    let eng = need_engine!();
    let a = rig_with(eng.clone(), Arc::new(DefaultHooks), Duration::ZERO);
    let p = a.store.lock().create_profile(NewProfile { name: "mo-coi".into(), ..Default::default() }).unwrap();
    let run = launch(&a, &p.id, true).await;
    assert!(pid_command(run.pid).await.is_some());
    // Launcher B trên cùng profiles_dir (store khác, như một tiến trình mới sau khi ứng dụng bị tắt đột ngột).
    let b_store = Arc::new(Store::open_in_memory().unwrap());
    let mut cfg = LauncherConfig::new(a.dir.path().join("profiles"));
    cfg.window_watch = Duration::ZERO;
    let b = Launcher::new(b_store, eng, Arc::new(Plain), cfg, Arc::new(DefaultHooks));
    b.cleanup_stale().await;
    let pid = run.pid;
    let mut gone = false;
    for _ in 0..50 {
        if pid_command(pid).await.is_none() {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Dọn nốt phần của A (nhân đã bị diệt nên stop chỉ chờ dọn trạng thái).
    a.launcher.stop(&p.id).await;
    assert!(gone, "tiến trình mồ côi {pid} vẫn còn");
}
