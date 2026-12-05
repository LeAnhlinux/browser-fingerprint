//! Lớp Core: dịch từ packages/core/src/core.ts. Giữ đúng tên và ngữ nghĩa các hàm công khai.
mod bulk;
mod capmonster;
mod cookies;
mod extensions;
pub(crate) mod input;
mod proxies;
mod run;

pub use bulk::{LocaleApplyResult, LocaleSkip};
pub use capmonster::CapMonsterStatus;
pub use cookies::{CookieExport, CookieImportResult};
pub use extensions::ExtensionUpdate;
pub use proxies::{ProxyImportResult, ProxyView};

use crate::capmonster::CapMonster;
use crate::cdp::{CdpError, CdpSession};
use crate::engine::EngineManager;
use crate::error::{CoreError, Result};
use crate::fingerprint::{fingerprint_key, host_platform};
use crate::fingerprint_probe::{probe_fingerprint, ProbeResult};
use crate::launcher::{DefaultHooks, EngineInfo, LaunchHooks, LaunchOptions, Launcher, LauncherConfig, RunInfo};
use crate::proxy::check::{check_proxy, CheckOptions, ProxyCheckResult};
use crate::proxy::Upstream;
use crate::secrets::SecretBox;
use crate::store::{ProfileFilter, StoreGuard, StoredSnapshot, Store};
use crate::types::{Extension, FingerprintSnapshot, Group, Platform, Profile};
use async_trait::async_trait;
use futures_util::future::{BoxFuture, Shared as FutShared};
use input::{object, user};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

pub const BAD_ARGS: &str = "Tham số không hợp lệ";
const MAX_EXTENSIONS_PER_OWNER: usize = 100;

pub(crate) type SharedFut<T> = FutShared<BoxFuture<'static, Result<T>>>;

#[async_trait]
pub trait CdpCalls: Send + Sync {
    async fn call(&self, method: &str, params: Value) -> std::result::Result<Value, CdpError>;
    fn close(&self);
}

#[async_trait]
impl CdpCalls for CdpSession {
    async fn call(&self, method: &str, params: Value) -> std::result::Result<Value, CdpError> {
        CdpSession::call(self, method, params).await
    }
    fn close(&self) {
        CdpSession::close(self)
    }
}

/// Những chỗ test thay được (như các tuỳ chọn proxyCheck, cdpConnect, probe, capmonsterDownload của CoreOptions bản Node).
#[async_trait]
pub trait CoreHooks: Send + Sync {
    async fn proxy_check(&self, up: &Upstream, opts: &CheckOptions) -> ProxyCheckResult {
        check_proxy(up, opts).await
    }
    async fn cdp_connect(&self, cdp_url: &str) -> std::result::Result<Box<dyn CdpCalls>, CdpError> {
        Ok(Box::new(CdpSession::open(cdp_url, Duration::from_secs(10)).await?))
    }
    async fn probe(&self, exe: &Path, args: &[String]) -> std::result::Result<ProbeResult, String> {
        probe_fingerprint(exe, args, Duration::from_secs(20)).await
    }
    async fn capmonster_download(&self, dest: &Path) -> Result<()> {
        crate::capmonster::download_capmonster_zip(dest).await
    }
}

pub struct DefaultCoreHooks;
#[async_trait]
impl CoreHooks for DefaultCoreHooks {}

pub struct CoreOptions {
    pub data_dir: PathBuf,
    pub secrets: Arc<dyn SecretBox>,
    pub engines_dir: Option<PathBuf>,
    /// Thay thông tin nhân (test). None: dùng EngineManager thật.
    pub engine: Option<Arc<dyn EngineInfo>>,
    pub launch_hooks: Option<Arc<dyn LaunchHooks>>,
    /// `profiles_dir` luôn bị đặt lại thành `<data_dir>/profiles`.
    pub launcher_config: Option<LauncherConfig>,
    pub hooks: Option<Arc<dyn CoreHooks>>,
    pub lookup_url: Option<String>,
    pub capmonster_base_url: Option<String>,
    pub capmonster_poll_ms: Option<u64>,
    /// true: mọi hồ sơ chạy --headless=new (server Linux).
    pub force_headless: bool,
}

impl CoreOptions {
    pub fn new(data_dir: PathBuf, secrets: Arc<dyn SecretBox>) -> Self {
        CoreOptions {
            data_dir,
            secrets,
            engines_dir: None,
            engine: None,
            launch_hooks: None,
            launcher_config: None,
            hooks: None,
            lookup_url: None,
            capmonster_base_url: None,
            capmonster_poll_ms: None,
            force_headless: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    #[serde(flatten)]
    pub profile: Profile,
    pub run: Option<RunInfo>,
    pub extension_ids: Vec<String>,
    /// Kết quả đo gần nhất, chỉ có khi vẫn khớp tham số hiện tại của hồ sơ.
    pub fingerprint: Option<FingerprintSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreInfo {
    pub engine_installed: bool,
    pub engine_version: String,
    pub host_platform: Platform,
}

/// Phần trạng thái mà cả Core và hook mở hồ sơ (`CoreLaunchHooks`) đều cần.
pub(crate) struct Shared {
    pub(crate) store: Arc<Store>,
    pub(crate) secrets: Arc<dyn SecretBox>,
    pub(crate) extensions_dir: PathBuf,
    /// Extension đang được thay file: hồ sơ dùng chúng chưa được mở.
    pub(crate) extensions_busy: Mutex<HashSet<String>>,
    /// Lần cài hoặc cập nhật extension CapMonster đang chạy.
    pub(crate) capmonster_installing: Mutex<Option<SharedFut<Extension>>>,
}

pub struct Core {
    pub(crate) shared: Arc<Shared>,
    pub(crate) store: Arc<Store>,
    pub(crate) engine: Arc<dyn EngineInfo>,
    engine_manager: Arc<EngineManager>,
    pub(crate) launcher: Arc<Launcher>,
    pub(crate) hooks: Arc<dyn CoreHooks>,
    events: broadcast::Sender<String>,
    pub(crate) profiles_dir: PathBuf,
    pub(crate) lookup_url: Option<String>,
    pub(crate) capmonster: CapMonster,
    pub(crate) cookie_busy: Mutex<HashSet<String>>,
    pub(crate) measuring: Mutex<HashMap<String, SharedFut<FingerprintSnapshot>>>,
    pub(crate) capmonster_solving: AtomicUsize,
}

fn internal(e: std::io::Error) -> CoreError {
    CoreError::Internal(e.to_string())
}

/// `dir/id` khi `id` là đúng một tên thư mục bình thường (không rỗng, không "..", không có dấu phân cách).
pub(crate) fn plain_child(dir: &Path, id: &str) -> Option<PathBuf> {
    let mut comps = Path::new(id).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) if !id.contains(['/', '\\']) => Some(dir.join(id)),
        _ => None,
    }
}

impl Core {
    pub fn new(opts: CoreOptions) -> Result<Arc<Core>> {
        std::fs::create_dir_all(&opts.data_dir).map_err(internal)?;
        let profiles_dir = opts.data_dir.join("profiles");
        std::fs::create_dir_all(&profiles_dir).map_err(internal)?;
        let extensions_dir = opts.data_dir.join("extensions");
        std::fs::create_dir_all(&extensions_dir).map_err(internal)?;
        let store = Arc::new(Store::open(&opts.data_dir.join("db.sqlite"))?);
        let engine_manager = Arc::new(EngineManager::for_host(opts.engines_dir.clone().unwrap_or_else(|| opts.data_dir.join("engines"))));
        let engine: Arc<dyn EngineInfo> = match opts.engine {
            Some(e) => e,
            None => engine_manager.clone(),
        };
        let hooks: Arc<dyn CoreHooks> = opts.hooks.unwrap_or_else(|| Arc::new(DefaultCoreHooks));
        let shared = Arc::new(Shared {
            store: store.clone(),
            secrets: opts.secrets.clone(),
            extensions_dir,
            extensions_busy: Mutex::new(HashSet::new()),
            capmonster_installing: Mutex::new(None),
        });
        let (events, _) = broadcast::channel(256);
        let launch_hooks = Arc::new(run::CoreLaunchHooks {
            inner: opts.launch_hooks.unwrap_or_else(|| Arc::new(DefaultHooks)),
            shared: shared.clone(),
            hooks: hooks.clone(),
            lookup_url: opts.lookup_url.clone(),
        });
        let mut cfg = opts.launcher_config.unwrap_or_else(|| LauncherConfig::new(profiles_dir.clone()));
        cfg.profiles_dir = profiles_dir.clone();
        cfg.force_headless = cfg.force_headless || opts.force_headless;
        let launcher = Launcher::with_events(store.clone(), engine.clone(), opts.secrets, cfg, launch_hooks, events.clone());
        let mut capmonster = CapMonster::new(opts.capmonster_base_url);
        if let Some(ms) = opts.capmonster_poll_ms {
            capmonster = capmonster.with_poll(ms);
        }
        Ok(Arc::new(Core {
            shared,
            store,
            engine,
            engine_manager,
            launcher,
            hooks,
            events,
            profiles_dir,
            lookup_url: opts.lookup_url,
            capmonster,
            cookie_busy: Mutex::new(HashSet::new()),
            measuring: Mutex::new(HashMap::new()),
            capmonster_solving: AtomicUsize::new(0),
        }))
    }

    #[doc(hidden)]
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Phát mã hồ sơ mỗi khi có thay đổi ("" khi thay đổi không thuộc riêng hồ sơ nào).
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.events.subscribe()
    }

    pub(crate) fn emit(&self, id: &str) {
        let _ = self.events.send(id.to_string());
    }

    pub async fn init(&self) {
        self.launcher.cleanup_stale().await;
    }

    /// Dừng mọi hồ sơ. Database đóng khi Core bị huỷ.
    pub async fn shutdown(&self) {
        self.launcher.stop_all().await;
    }

    fn engine_version(&self) -> Result<String> {
        self.engine.version().map_err(CoreError::User)
    }

    pub fn info(&self) -> Result<CoreInfo> {
        Ok(CoreInfo { engine_installed: self.engine.executable_path().is_some(), engine_version: self.engine_version()?, host_platform: host_platform() })
    }

    pub async fn install_engine(&self, on_progress: impl FnMut(u64, u64)) -> Result<()> {
        self.engine_manager.install(on_progress).await?;
        Ok(())
    }

    fn view(&self, p: Profile, links: &BTreeMap<String, Vec<String>>, snaps: &BTreeMap<String, StoredSnapshot>, version: &str) -> ProfileView {
        let fingerprint = snaps.get(&p.id).filter(|s| s.key == fingerprint_key(&p, version)).map(|s| s.snapshot.clone());
        ProfileView { run: self.launcher.status(&p.id), extension_ids: links.get(&p.id).cloned().unwrap_or_default(), fingerprint, profile: p }
    }

    pub fn list_profiles(&self, filter: &ProfileFilter) -> Result<Vec<ProfileView>> {
        let version = self.engine_version()?;
        let (list, links, snaps) = {
            let g = self.store.lock();
            (g.list_profiles(filter)?, g.profile_extension_links()?, g.get_fingerprint_snapshots()?)
        };
        Ok(list.into_iter().map(|p| self.view(p, &links, &snaps, &version)).collect())
    }

    pub fn get_profile(&self, id: &str) -> Result<ProfileView> {
        let version = self.engine_version()?;
        let (p, links, snaps) = {
            let g = self.store.lock();
            let p = g.get_profile(id)?.ok_or_else(|| user("Không tìm thấy hồ sơ"))?;
            (p, g.profile_extension_links()?, g.get_fingerprint_snapshots()?)
        };
        Ok(self.view(p, &links, &snaps, &version))
    }

    pub(crate) fn check_profile_refs(&self, g: &StoreGuard, proxy: Option<&Option<String>>, group: Option<&Option<String>>) -> Result<()> {
        if let Some(Some(id)) = proxy {
            if g.get_proxy(id)?.is_none() {
                return Err(user("Không tìm thấy proxy"));
            }
        }
        if let Some(Some(id)) = group {
            if !g.list_groups()?.iter().any(|x| &x.id == id) {
                return Err(user("Không tìm thấy nhóm"));
            }
        }
        Ok(())
    }

    pub(crate) fn check_extension_ids(&self, g: &StoreGuard, v: &Value) -> Result<Vec<String>> {
        let bad = || user("Danh sách extension không hợp lệ");
        let list = v.as_array().ok_or_else(bad)?;
        let ids: Vec<&str> = list.iter().map(Value::as_str).collect::<Option<_>>().ok_or_else(bad)?;
        if ids.len() > MAX_EXTENSIONS_PER_OWNER {
            return Err(user(format!("Tối đa {MAX_EXTENSIONS_PER_OWNER} extension")));
        }
        let mut unique: Vec<String> = Vec::new();
        for id in ids {
            if !unique.iter().any(|x| x == id) {
                unique.push(id.to_string());
            }
        }
        for id in &unique {
            if g.get_extension(id)?.is_none() {
                return Err(user("Không tìm thấy extension"));
            }
        }
        Ok(unique)
    }

    pub fn create_profile(&self, input: &Value) -> Result<Profile> {
        let o = object(input)?;
        let created = {
            let g = self.store.lock();
            let exts = o.get("extensionIds").map(|v| self.check_extension_ids(&g, v)).transpose()?;
            let f = input::profile_fields(o)?;
            let name = input::clean_name(f.name.as_ref())?;
            self.check_profile_refs(&g, f.proxy_id.as_ref(), f.group_id.as_ref())?;
            g.transaction(|t| {
                let p = t.create_profile(f.into_new(name))?;
                if let Some(e) = &exts {
                    t.set_profile_extensions(&p.id, e)?;
                }
                Ok(p)
            })?
        };
        self.emit(&created.id);
        Ok(created)
    }

    pub fn update_profile(&self, id: &str, patch: &Value) -> Result<Profile> {
        let updated = {
            let g = self.store.lock();
            if g.get_profile(id)?.is_none() {
                return Err(user("Không tìm thấy hồ sơ"));
            }
            let o = object(patch)?;
            let exts = o.get("extensionIds").map(|v| self.check_extension_ids(&g, v)).transpose()?;
            let mut f = input::profile_fields(o)?;
            let name = f.name.take().map(|v| input::clean_name(Some(&v))).transpose()?;
            self.check_profile_refs(&g, f.proxy_id.as_ref(), f.group_id.as_ref())?;
            g.transaction(|t| {
                if let Some(e) = &exts {
                    t.set_profile_extensions(id, e)?;
                }
                t.update_profile(id, f.into_patch(name))
            })?
        };
        self.emit(id);
        Ok(updated)
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        if self.store.lock().get_profile(id)?.is_none() {
            return Err(user("Không tìm thấy hồ sơ"));
        }
        if self.launcher.is_active(id) {
            return Err(user("Hãy dừng hồ sơ trước khi xoá"));
        }
        let dir = plain_child(&self.profiles_dir, id).ok_or_else(|| user("Mã hồ sơ không hợp lệ"))?;
        self.store.lock().delete_profile(id)?;
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(internal(e)),
        }
        self.emit(id);
        Ok(())
    }

    pub fn list_groups(&self) -> Result<Vec<Group>> {
        self.store.lock().list_groups()
    }

    pub fn create_group(&self, name: &str) -> Result<Group> {
        let g = self.store.lock().create_group(name)?;
        self.emit("");
        Ok(g)
    }

    pub fn rename_group(&self, id: &str, name: &str) -> Result<()> {
        self.store.lock().rename_group(id, name)?;
        self.emit("");
        Ok(())
    }

    pub fn delete_group(&self, id: &str) -> Result<()> {
        self.store.lock().delete_group(id)?;
        self.emit("");
        Ok(())
    }

    /// `opts`: vắng, hoặc object có `headless` vắng hay kiểu bool.
    pub async fn launch(&self, id: &str, opts: Option<&Value>) -> Result<RunInfo> {
        let headless = match opts {
            None => false,
            Some(Value::Object(o)) => match o.get("headless") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(user(BAD_ARGS)),
            },
            Some(_) => return Err(user(BAD_ARGS)),
        };
        Ok(self.launcher.launch(id, LaunchOptions { headless }).await?)
    }

    pub async fn stop(&self, id: &str) {
        self.launcher.stop(id).await
    }
}
