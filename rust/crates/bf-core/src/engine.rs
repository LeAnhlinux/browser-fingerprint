// rust/crates/bf-core/src/engine.rs
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub use crate::engine_extract::SystemExtractor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Dmg,
    Zip,
    TarXz,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineRelease {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub archive: ArchiveKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineError(pub String);

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for EngineError {}

const BASE: &str = "https://github.com/adryfish/fingerprint-chromium/releases/download";
const MARKER: &str = "executable.txt";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

const VERSION_CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Chạy `<chrome> --version` để chắc nhân chạy được (Linux hay thiếu thư viện hệ thống).
async fn check_engine_runs(exe: &Path, timeout: Duration) -> Result<(), String> {
    let fail = |tail: String| format!("Nhân trình duyệt không chạy được: {tail} — thiếu thư viện hệ thống? Chạy lại install.sh");
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--version").stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = match tokio::time::timeout(timeout, cmd.output()).await {
        Err(_) => return Err(fail("quá thời gian chờ".into())),
        Ok(Err(e)) => return Err(fail(e.to_string())),
        Ok(Ok(o)) => o,
    };
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(5)..].join(" | ");
    Err(fail(if tail.is_empty() { format!("mã thoát {}", out.status) } else { tail }))
}

/// Y hệt ENGINE_MANIFEST của bản Node.
pub fn engine_release_for(os: &str) -> Option<EngineRelease> {
    match os {
        "macos" => Some(EngineRelease {
            version: "148.0.7778.215".into(),
            url: format!("{BASE}/148.0.7778.215/ungoogled-chromium_148.0.7778.215-1.1_macos.dmg"),
            sha256: "b72f091e2e1a7583eed389c4b8e3534ed355e568af8c8bbf8fc30a25e23ca679".into(),
            archive: ArchiveKind::Dmg,
        }),
        "windows" => Some(EngineRelease {
            version: "150.0.7871.186".into(),
            url: format!("{BASE}/150.0.7871.186/ungoogled-chromium_150.0.7871.186-1.1_windows_x64.zip"),
            sha256: "4d549c326e51ebbabf562fd365eb5380d9d4a81200da2c60f075c688d9a77e03".into(),
            archive: ArchiveKind::Zip,
        }),
        "linux" => Some(EngineRelease {
            version: "150.0.7871.186".into(),
            url: format!("{BASE}/150.0.7871.186/ungoogled-chromium-150.0.7871.186-1-x86_64_linux.tar.xz"),
            sha256: "48eff860053efd9ad498d51370f0a1f59f983df39c02a72ad2a8682cdead4055".into(),
            archive: ArchiveKind::TarXz,
        }),
        _ => None,
    }
}

pub trait Extractor: Send + Sync {
    fn extract(&self, archive: &Path, dest: &Path, kind: ArchiveKind) -> Result<PathBuf, String>;
}

pub struct EngineManager {
    engines_dir: PathBuf,
    release: Option<EngineRelease>,
    os: &'static str,
    extractor: Arc<dyn Extractor>,
    stall_timeout: Duration,
}

impl EngineManager {
    pub fn new(engines_dir: PathBuf, release: Option<EngineRelease>, extractor: Arc<dyn Extractor>) -> Self {
        EngineManager { engines_dir, release, os: crate::fingerprint::host_platform().as_str(), extractor, stall_timeout: STALL_TIMEOUT }
    }

    /// Chỉnh thời hạn chờ giữa hai khối dữ liệu (dùng cho test).
    #[cfg(test)]
    pub(crate) fn with_stall_timeout(mut self, d: Duration) -> Self {
        self.stall_timeout = d;
        self
    }

    pub fn for_host(engines_dir: PathBuf) -> Self {
        let os = crate::fingerprint::host_platform().as_str();
        Self::new(engines_dir, engine_release_for(os), Arc::new(SystemExtractor))
    }

    pub fn release(&self) -> Result<&EngineRelease, EngineError> {
        self.release.as_ref().ok_or_else(|| EngineError(format!("Chưa hỗ trợ hệ điều hành {}", self.os)))
    }

    pub fn executable_path(&self) -> Option<PathBuf> {
        let dir = self.engines_dir.join(&self.release().ok()?.version);
        let raw = std::fs::read_to_string(dir.join(MARKER)).ok()?;
        let rel = raw.trim();
        // Marker chỉ được trỏ vào trong thư mục nhân: không rỗng, không tuyệt đối, không có "..".
        let rel_path = Path::new(rel);
        if rel.is_empty()
            || rel_path.has_root()
            || rel_path.is_absolute()
            || rel_path.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
            || rel.split(['/', '\\']).any(|p| p == "..")
        {
            return None;
        }
        let exe = dir.join(rel);
        exe.exists().then_some(exe)
    }

    pub async fn install(&self, mut on_progress: impl FnMut(u64, u64)) -> Result<PathBuf, EngineError> {
        let rel = self.release()?.clone();
        tokio::fs::create_dir_all(&self.engines_dir).await.map_err(|e| EngineError(format!("Cài nhân thất bại: {e}")))?;
        let tmp = self.engines_dir.join(format!("{}.download", rel.version));
        let dest = self.engines_dir.join(&rel.version);
        let result = self.download_and_extract(&rel, &tmp, &dest, &mut on_progress).await;
        if result.is_err() {
            let _ = tokio::fs::remove_dir_all(&dest).await;
        }
        let _ = tokio::fs::remove_file(&tmp).await;
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        result
    }

    async fn download_and_extract(&self, rel: &EngineRelease, tmp: &Path, dest: &Path, on_progress: &mut impl FnMut(u64, u64)) -> Result<PathBuf, EngineError> {
        let wrap = |e: String| EngineError(format!("Cài nhân thất bại: {e}"));
        let client = reqwest::Client::builder().no_proxy().connect_timeout(CONNECT_TIMEOUT).build().map_err(|e| wrap(e.to_string()))?;
        let res = tokio::time::timeout(self.stall_timeout, client.get(&rel.url).send())
            .await
            .map_err(|_| wrap("kết nối bị treo, không nhận thêm dữ liệu".into()))?
            .map_err(|e| wrap(e.to_string()))?;
        if !res.status().is_success() {
            return Err(EngineError(format!("Tải nhân thất bại (HTTP {})", res.status().as_u16())));
        }
        let total = res.content_length().unwrap_or(0);
        let mut file = tokio::fs::File::create(tmp).await.map_err(|e| wrap(e.to_string()))?;
        let mut hash = Sha256::new();
        let mut received = 0u64;
        let mut stream = res.bytes_stream();
        loop {
            let next = tokio::time::timeout(self.stall_timeout, stream.next())
                .await
                .map_err(|_| wrap("kết nối bị treo, không nhận thêm dữ liệu".into()))?;
            let Some(chunk) = next else { break };
            let chunk = chunk.map_err(|e| wrap(e.to_string()))?;
            hash.update(&chunk);
            received += chunk.len() as u64;
            on_progress(received, total);
            file.write_all(&chunk).await.map_err(|e| wrap(e.to_string()))?;
        }
        file.flush().await.map_err(|e| wrap(e.to_string()))?;
        drop(file);
        if hex::encode(hash.finalize()) != rel.sha256 {
            return Err(EngineError("SHA-256 của nhân không khớp, đã huỷ file tải".into()));
        }
        let _ = tokio::fs::remove_dir_all(dest).await;
        tokio::fs::create_dir_all(dest).await.map_err(|e| wrap(e.to_string()))?;
        let (extractor, tmp2, dest2, kind) = (self.extractor.clone(), tmp.to_path_buf(), dest.to_path_buf(), rel.archive);
        let exe = tokio::task::spawn_blocking(move || extractor.extract(&tmp2, &dest2, kind))
            .await
            .map_err(|e| wrap(e.to_string()))?
            .map_err(wrap)?;
        if rel.archive == ArchiveKind::TarXz {
            check_engine_runs(&exe, VERSION_CHECK_TIMEOUT).await.map_err(EngineError)?;
        }
        let relative = exe.strip_prefix(dest).map_err(|_| wrap("file chạy nằm ngoài thư mục nhân".into()))?;
        tokio::fs::write(dest.join(MARKER), relative.to_string_lossy().as_bytes()).await.map_err(|e| wrap(e.to_string()))?;
        Ok(exe)
    }
}

// cuối rust/crates/bf-core/src/engine.rs
#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PAYLOAD: &[u8] = b"fake-archive-bytes";

    struct FakeExtract;
    impl Extractor for FakeExtract {
        fn extract(&self, _a: &Path, dest: &Path, _k: ArchiveKind) -> Result<PathBuf, String> {
            std::fs::create_dir_all(dest.join("bin")).map_err(|e| e.to_string())?;
            let exe = dest.join("bin").join("chrome");
            std::fs::write(&exe, b"").map_err(|e| e.to_string())?;
            Ok(exe)
        }
    }

    fn sha() -> String { hex::encode(Sha256::digest(PAYLOAD)) }
    fn rel(url: String, sha256: String) -> EngineRelease { EngineRelease { version: "1.2.3".into(), url, sha256, archive: ArchiveKind::Dmg } }
    fn listing(d: &Path) -> Vec<String> { let mut v: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect(); v.sort(); v }
    async fn serve(status: u16, body: &'static [u8]) -> MockServer {
        let s = MockServer::start().await;
        Mock::given(any()).respond_with(ResponseTemplate::new(status).set_body_bytes(body)).mount(&s).await;
        s
    }

    #[cfg(unix)]
    fn script(d: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = d.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn version_check_reports_stderr_tail_on_failure() {
        let d = tempfile::tempdir().unwrap();
        let bad = script(d.path(), "bad", "#!/bin/sh\necho 'chrome: error while loading shared libraries: libnss3.so' >&2\nexit 127\n");
        let e = check_engine_runs(&bad, Duration::from_secs(5)).await.unwrap_err();
        assert!(e.starts_with("Nhân trình duyệt không chạy được: ") && e.contains("libnss3.so") && e.ends_with("Chạy lại install.sh"), "{e}");
        let ok = script(d.path(), "ok", "#!/bin/sh\necho Chromium 1\n");
        check_engine_runs(&ok, Duration::from_secs(5)).await.unwrap();
        let slow = script(d.path(), "slow", "#!/bin/sh\nsleep 30\n");
        assert!(check_engine_runs(&slow, Duration::from_millis(200)).await.unwrap_err().contains("quá thời gian"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn install_fails_and_cleans_when_engine_does_not_run() {
        struct BadChrome;
        impl Extractor for BadChrome {
            fn extract(&self, _a: &Path, dest: &Path, _k: ArchiveKind) -> Result<PathBuf, String> {
                Ok(script(dest, "chrome", "#!/bin/sh\necho 'thieu lib' >&2\nexit 127\n"))
            }
        }
        let server = serve(200, PAYLOAD).await;
        let d = tempfile::tempdir().unwrap();
        let mut r = rel(format!("{}/e.tar.xz", server.uri()), sha());
        r.archive = ArchiveKind::TarXz;
        let m = EngineManager::new(d.path().into(), Some(r), Arc::new(BadChrome));
        let e = m.install(|_, _| {}).await.unwrap_err();
        assert!(e.0.contains("Nhân trình duyệt không chạy được") && e.0.contains("thieu lib"), "{}", e.0);
        assert_eq!(m.executable_path(), None);
        assert!(!d.path().join("1.2.3").exists());
    }

    #[test]
    fn not_installed_returns_none_and_release_works() {
        let d = tempfile::tempdir().unwrap();
        let m = EngineManager::new(d.path().into(), Some(rel("http://x/e.dmg".into(), sha())), Arc::new(FakeExtract));
        assert_eq!(m.executable_path(), None);
        assert_eq!(m.release().unwrap().version, "1.2.3");
    }

    #[test]
    fn unsupported_os_errors() {
        let d = tempfile::tempdir().unwrap();
        let m = EngineManager::new(d.path().into(), None, Arc::new(FakeExtract));
        assert!(m.release().is_err());
        assert!(engine_release_for("freebsd").is_none());
        let l = engine_release_for("linux").unwrap();
        assert_eq!(l.version, "150.0.7871.186");
        assert_eq!(l.archive, ArchiveKind::TarXz);
        assert_eq!(l.sha256, "48eff860053efd9ad498d51370f0a1f59f983df39c02a72ad2a8682cdead4055");
        assert!(l.url.ends_with("/150.0.7871.186/ungoogled-chromium-150.0.7871.186-1-x86_64_linux.tar.xz"));
        assert_eq!(engine_release_for("macos").unwrap().version, "148.0.7778.215");
        assert_eq!(engine_release_for("windows").unwrap().sha256, "4d549c326e51ebbabf562fd365eb5380d9d4a81200da2c60f075c688d9a77e03");
    }

    #[tokio::test]
    async fn install_success_reports_progress_and_cleans_download() {
        let d = tempfile::tempdir().unwrap();
        let s = serve(200, PAYLOAD).await;
        let m = EngineManager::new(d.path().into(), Some(rel(format!("{}/e.dmg", s.uri()), sha())), Arc::new(FakeExtract));
        let mut last = 0;
        let exe = m.install(|r, _t| last = r).await.unwrap();
        assert_eq!(exe, d.path().join("1.2.3").join("bin").join("chrome"));
        assert_eq!(m.executable_path(), Some(exe));
        assert_eq!(last, PAYLOAD.len() as u64);
        assert_eq!(listing(d.path()), ["1.2.3"]);
    }

    #[tokio::test]
    async fn wrong_sha_rejected_and_nothing_left() {
        let d = tempfile::tempdir().unwrap();
        let s = serve(200, PAYLOAD).await;
        let m = EngineManager::new(d.path().into(), Some(rel(format!("{}/e.dmg", s.uri()), "00".repeat(32))), Arc::new(FakeExtract));
        let e = m.install(|_, _| {}).await.unwrap_err();
        assert_eq!(e.to_string(), "SHA-256 của nhân không khớp, đã huỷ file tải");
        assert_eq!(m.executable_path(), None);
        assert!(listing(d.path()).is_empty());
    }

    #[tokio::test]
    async fn http_error_reported() {
        let d = tempfile::tempdir().unwrap();
        let s = serve(404, b"no").await;
        let m = EngineManager::new(d.path().into(), Some(rel(format!("{}/e.dmg", s.uri()), sha())), Arc::new(FakeExtract));
        assert_eq!(m.install(|_, _| {}).await.unwrap_err().to_string(), "Tải nhân thất bại (HTTP 404)");
        assert!(!d.path().join("1.2.3").exists());
    }

    #[test]
    fn marker_must_stay_inside_engine_dir() {
        let d = tempfile::tempdir().unwrap();
        let m = EngineManager::new(d.path().into(), Some(rel("http://x/e.dmg".into(), sha())), Arc::new(FakeExtract));
        let v = d.path().join("1.2.3");
        std::fs::create_dir_all(v.join("bin")).unwrap();
        std::fs::write(v.join("bin").join("chrome"), b"").unwrap();
        for bad in ["/bin/sh", "../x", "bin/../../x", "..\\x", "", "  \n"] {
            std::fs::write(v.join(MARKER), bad).unwrap();
            assert_eq!(m.executable_path(), None, "{bad:?}");
        }
        std::fs::write(v.join(MARKER), "bin/chrome\n").unwrap();
        assert_eq!(m.executable_path(), Some(v.join("bin/chrome")));
    }

    #[tokio::test]
    async fn stalled_download_fails_fast_and_leaves_nothing() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let (mut c, _) = l.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = tokio::io::AsyncReadExt::read(&mut c, &mut buf).await;
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nfake").await;
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        let d = tempfile::tempdir().unwrap();
        let m = EngineManager::new(d.path().into(), Some(rel(format!("http://127.0.0.1:{port}/e.dmg"), sha())), Arc::new(FakeExtract))
            .with_stall_timeout(Duration::from_millis(300));
        let t = std::time::Instant::now();
        let e = m.install(|_, _| {}).await.unwrap_err();
        assert!(e.to_string().starts_with("Cài nhân thất bại: "), "{e}");
        assert!(t.elapsed() < Duration::from_secs(2));
        assert!(listing(d.path()).is_empty());
    }

    #[tokio::test]
    async fn install_header_wait_times_out() {
        let s = MockServer::start().await;
        Mock::given(any()).respond_with(ResponseTemplate::new(200).set_body_bytes(PAYLOAD).set_delay(Duration::from_millis(800))).mount(&s).await;
        let d = tempfile::tempdir().unwrap();
        let m = EngineManager::new(d.path().into(), Some(rel(format!("{}/e.dmg", s.uri()), sha())), Arc::new(FakeExtract))
            .with_stall_timeout(Duration::from_millis(200));
        let t = std::time::Instant::now();
        let e = m.install(|_, _| {}).await.unwrap_err();
        assert!(t.elapsed() < Duration::from_millis(600), "{:?}", t.elapsed());
        let msg = e.to_string();
        assert!(msg.contains("Cài nhân thất bại:") && msg.contains("kết nối bị treo"), "{msg}");
        assert!(listing(d.path()).is_empty());
    }

    #[tokio::test]
    async fn broken_stream_errors_and_leaves_nothing() {
        // Máy chủ khai Content-Length lớn hơn thực tế rồi đóng kết nối giữa chừng.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let (mut c, _) = l.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = tokio::io::AsyncReadExt::read(&mut c, &mut buf).await;
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nfake").await;
        });
        let d = tempfile::tempdir().unwrap();
        let m = EngineManager::new(d.path().into(), Some(rel(format!("http://127.0.0.1:{port}/e.dmg"), sha())), Arc::new(FakeExtract));
        assert!(m.install(|_, _| {}).await.is_err());
        assert!(listing(d.path()).is_empty());
    }

    #[tokio::test]
    async fn cannot_write_download_errors_and_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("1.2.3.download")).unwrap();
        let s = serve(200, PAYLOAD).await;
        let m = EngineManager::new(d.path().into(), Some(rel(format!("{}/e.dmg", s.uri()), sha())), Arc::new(FakeExtract));
        let e = m.install(|_, _| {}).await.unwrap_err();
        assert!(e.to_string().starts_with("Cài nhân thất bại: "), "{e}");
        assert!(listing(d.path()).is_empty());
    }
}
