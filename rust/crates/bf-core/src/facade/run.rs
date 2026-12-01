//! Hook mở hồ sơ của Core, đo vân tay (Task 8).
use super::{CoreHooks, Shared};
use crate::launcher::process::SpawnedChild;
use crate::launcher::{BridgeHandle, KeeperHandle, LaunchError, LaunchHooks};
use crate::page_keeper::PageSpec;
use crate::proxy::check::CheckOptions;
use crate::proxy::Upstream;
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct CoreLaunchHooks {
    pub(crate) inner: Arc<dyn LaunchHooks>,
    #[allow(dead_code)]
    pub(crate) shared: Arc<Shared>,
    pub(crate) hooks: Arc<dyn CoreHooks>,
    pub(crate) lookup_url: Option<String>,
}

#[async_trait]
impl LaunchHooks for CoreLaunchHooks {
    async fn extension_dirs(&self, profile_id: &str) -> Result<Vec<PathBuf>, LaunchError> {
        self.inner.extension_dirs(profile_id).await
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
