//! Hook mở hồ sơ của Core, đo vân tay (Task 8).
use super::{Core, CoreHooks, Shared, SharedFut};
use crate::capmonster::{apply_capmonster_key, is_capmonster_extension};
use crate::error::{CoreError, Result as CoreResult};
use crate::fingerprint::{fingerprint_args, fingerprint_key, random_seed};
use crate::types::{FingerprintSnapshot, Profile};
use futures_util::FutureExt;
use crate::launcher::process::SpawnedChild;
use crate::launcher::{BridgeHandle, KeeperHandle, LaunchError, LaunchHooks};
use crate::page_keeper::PageSpec;
use crate::proxy::check::CheckOptions;
use crate::proxy::Upstream;
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const CAPMONSTER_KEY_SETTING: &str = "capmonster.key";

impl Shared {
    /// Key đã lưu (đã giải mã) và cờ "có lưu mà không giải mã được".
    pub(crate) fn read_capmonster_key(&self) -> CoreResult<(Option<String>, bool)> {
        let stored = self.store.lock().get_setting(CAPMONSTER_KEY_SETTING)?;
        let Some(stored) = stored else { return Ok((None, false)) };
        Ok(match self.secrets.decrypt(&stored) {
            Ok(k) => (Some(k), false),
            Err(_) => (None, true),
        })
    }

    pub(crate) fn capmonster_busy(&self) -> bool {
        self.capmonster_installing.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}

fn li(e: impl ToString) -> LaunchError {
    LaunchError::internal(e.to_string())
}

pub(crate) struct CoreLaunchHooks {
    pub(crate) inner: Arc<dyn LaunchHooks>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) hooks: Arc<dyn CoreHooks>,
    pub(crate) lookup_url: Option<String>,
}

#[async_trait]
impl LaunchHooks for CoreLaunchHooks {
    async fn extension_dirs(&self, profile_id: &str) -> Result<Vec<PathBuf>, LaunchError> {
        let s = &self.shared;
        let exts = s.store.lock().extensions_for_profile(profile_id).map_err(li)?;
        let mut dirs = Vec::new();
        let mut key: Option<String> = None;
        for e in exts {
            // Luôn tính đường dẫn từ mã extension, không tin cột path trong DB.
            let dir = s.extensions_dir.join(&e.id);
            if s.extensions_busy.lock().unwrap_or_else(|x| x.into_inner()).contains(&e.id) {
                return Err(LaunchError::user(format!("Đang cập nhật extension \"{}\". Hãy mở lại hồ sơ sau giây lát.", e.name)));
            }
            let capmonster = is_capmonster_extension(&dir, &e.name);
            if capmonster && s.capmonster_busy() {
                return Err(LaunchError::user("Đang cài hoặc cập nhật extension CapMonster. Hãy mở lại hồ sơ sau giây lát."));
            }
            if !dir.join("manifest.json").exists() {
                return Err(LaunchError::user(format!("Thiếu file của extension \"{}\". Hãy xoá rồi thêm lại extension này.", e.name)));
            }
            if capmonster {
                // Key không giải mã được (ví dụ keychain đổi) thì vẫn mở hồ sơ, chỉ không nạp key.
                if key.is_none() {
                    key = Some(s.read_capmonster_key().map_err(li)?.0.unwrap_or_default());
                }
                apply_capmonster_key(&dir, key.as_deref().unwrap_or(""))
                    .map_err(|_| LaunchError::user(format!("Không ghi được API key vào extension \"{}\"", e.name)))?;
            }
            dirs.push(dir);
        }
        Ok(dirs)
    }
    fn spawn(&self, exe: &Path, args: &[String]) -> std::io::Result<SpawnedChild> {
        self.inner.spawn(exe, args)
    }
    async fn open_bridge(&self, up: Upstream) -> std::io::Result<Box<dyn BridgeHandle>> {
        self.inner.open_bridge(up).await
    }
    async fn check_reachable(&self, host: &str, port: u16) -> std::io::Result<()> {
        self.inner.check_reachable(host, port).await
    }
    async fn close_browser(&self, cdp_url: &str) -> Result<(), String> {
        self.inner.close_browser(cdp_url).await
    }
    async fn pid_command(&self, pid: u32) -> Option<String> {
        self.inner.pid_command(pid).await
    }
    fn kill_pid(&self, pid: u32) {
        self.inner.kill_pid(pid)
    }
    async fn count_pages(&self, cdp_port: u16) -> Option<usize> {
        self.inner.count_pages(cdp_port).await
    }
    async fn keep_pages(&self, cdp_url: &str, spec: PageSpec) -> Result<Box<dyn KeeperHandle>, String> {
        self.inner.keep_pages(cdp_url, spec).await
    }
    /// Tra IP proxy lúc mở hồ sơ bằng cùng bộ kiểm tra với nút "Kiểm tra", hạn 5 giây.
    async fn lookup_exit_ip(&self, up: &Upstream) -> Option<String> {
        let r = self.hooks.proxy_check(up, &CheckOptions { lookup_url: self.lookup_url.clone(), timeout: Duration::from_secs(5) }).await;
        if r.ok {
            r.ip
        } else {
            None
        }
    }
}

struct ClearMeasuring(Arc<Core>, String);
impl Drop for ClearMeasuring {
    fn drop(&mut self) {
        self.0.measuring.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

impl Core {
    /// Đổi seed: GPU, số nhân, RAM, nhiễu canvas/âm thanh… đổi theo. Có hiệu lực từ lần khởi động sau.
    pub fn regenerate_fingerprint(&self, id: &str) -> CoreResult<Profile> {
        let p = {
            let g = self.store.lock();
            if g.get_profile(id)?.is_none() {
                return Err(CoreError::user("Không tìm thấy hồ sơ"));
            }
            g.set_seed(id, random_seed())?;
            g.get_profile(id)?.ok_or_else(|| CoreError::user("Không tìm thấy hồ sơ"))?
        };
        self.emit(id);
        Ok(p)
    }

    /// Đo những gì trang web thấy từ hồ sơ. Không đụng dữ liệu hồ sơ; hai lần gọi cùng lúc dùng chung một lần đo.
    pub async fn measure_fingerprint(self: &Arc<Self>, id: &str) -> CoreResult<FingerprintSnapshot> {
        let fut: SharedFut<FingerprintSnapshot> = {
            let mut m = self.measuring.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(f) = m.get(id) {
                f.clone()
            } else {
                let this = self.clone();
                let key = id.to_string();
                let f = async move {
                    // Guard dọn mục kể cả khi lần đo bị panic.
                    let _clear = ClearMeasuring(this.clone(), key.clone());
                    this.do_measure(&key).await
                }
                .boxed()
                .shared();
                m.insert(id.to_string(), f.clone());
                f
            }
        };
        // Chạy trong task riêng: người gọi bị huỷ thì lần đo vẫn xong và mục `measuring` vẫn được dọn.
        tokio::spawn(fut).await.map_err(|e| CoreError::Internal(e.to_string()))?
    }

    async fn do_measure(&self, id: &str) -> CoreResult<FingerprintSnapshot> {
        let profile = self.store.lock().get_profile(id)?.ok_or_else(|| CoreError::user("Không tìm thấy hồ sơ"))?;
        let exe = self.engine.executable_path().ok_or_else(|| CoreError::user("Chưa cài nhân trình duyệt"))?;
        let engine_version = self.engine.version().map_err(CoreError::User)?;
        let key = fingerprint_key(&profile, &engine_version);
        let r = self.hooks.probe(&exe, &fingerprint_args(&profile)).await.map_err(CoreError::User)?;
        let snapshot = FingerprintSnapshot {
            measured_at: crate::store::now_ms(),
            engine_version: engine_version.clone(),
            user_agent: r.user_agent,
            platform: r.platform,
            cores: r.cores,
            memory: r.memory,
            gpu_vendor: r.gpu_vendor,
            gpu_renderer: r.gpu_renderer,
            languages: r.languages,
            timezone: r.timezone,
        };
        // Hồ sơ có thể đã bị sửa hoặc xoá trong lúc đo: chỉ lưu khi tham số vẫn như lúc bắt đầu.
        let saved = {
            let g = self.store.lock();
            match g.get_profile(id)? {
                Some(now) if fingerprint_key(&now, &engine_version) == key => {
                    g.save_fingerprint_snapshot(id, &key, &snapshot)?;
                    true
                }
                _ => false,
            }
        };
        if saved {
            self.emit(id);
        }
        Ok(snapshot)
    }

    #[doc(hidden)]
    pub fn mark_extension_busy_for_test(&self, id: &str, busy: bool) {
        let mut b = self.shared.extensions_busy.lock().unwrap_or_else(|e| e.into_inner());
        if busy {
            b.insert(id.to_string());
        } else {
            b.remove(id);
        }
    }
}
