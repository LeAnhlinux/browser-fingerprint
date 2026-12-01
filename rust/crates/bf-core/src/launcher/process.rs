//! Task 5 uses `terminate` for normal stop/failure cleanup (SIGTERM on Unix, like Node's
//! `child.kill()`) and `kill` (SIGKILL) only after the `kill_after` timer.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;

/// CREATE_NO_WINDOW: không bật cửa sổ console cho lệnh phụ.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const CDP_FILE: &str = "DevToolsActivePort";

pub struct SpawnedChild {
    pub pid: u32,
    /// SIGTERM on Unix (only while the child is still running); forced kill on Windows.
    pub terminate: Arc<dyn Fn() + Send + Sync>,
    /// SIGKILL.
    pub kill: Arc<dyn Fn() + Send + Sync>,
    /// None: đang chạy. Some(code): đã thoát (code None khi bị tín hiệu diệt).
    pub exit: watch::Receiver<Option<Option<i32>>>,
}

pub fn spawn_engine(exe: &Path, args: &[String]) -> std::io::Result<SpawnedChild> {
    let mut child = Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(false).spawn()?;
    let pid = child.id().unwrap_or(0);
    let (exit_tx, exit_rx) = watch::channel(None);
    let (kill_tx, mut kill_rx) = mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                status = child.wait() => {
                    let _ = exit_tx.send(Some(status.ok().and_then(|s| s.code())));
                    return;
                }
                Some(()) = kill_rx.recv() => { let _ = child.start_kill(); }
            }
        }
    });
    let term_rx = exit_rx.clone();
    let term_kill = kill_tx.clone();
    let terminate: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        if term_rx.borrow().is_some() {
            return;
        }
        // pid 0 (không đọc được pid) mà gửi `kill 0` thì tín hiệu rơi vào cả nhóm tiến trình của ta.
        if cfg!(windows) || pid == 0 {
            let _ = term_kill.send(());
        } else {
            kill_pid(pid);
        }
    });
    Ok(SpawnedChild { pid, terminate, kill: Arc::new(move || { let _ = kill_tx.send(()); }), exit: exit_rx })
}

pub async fn pid_command(pid: u32) -> Option<String> {
    let out = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", &format!("(Get-CimInstance Win32_Process -Filter \"ProcessId={pid}\").CommandLine")]);
        #[cfg(windows)]
        c.creation_flags(CREATE_NO_WINDOW);
        c.output().await.ok()?
    } else {
        Command::new("ps").args(["-p", &pid.to_string(), "-o", "command="]).output().await.ok()?
    };
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

pub fn kill_pid(pid: u32) {
    // `kill 0` gửi tín hiệu cho cả nhóm tiến trình của chính ta.
    if pid == 0 {
        return;
    }
    let _ = if cfg!(windows) {
        let mut c = std::process::Command::new("taskkill");
        c.args(["/PID", &pid.to_string(), "/F"]).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        c.creation_flags(CREATE_NO_WINDOW);
        c.status()
    } else {
        std::process::Command::new("kill").arg(pid.to_string()).stdout(Stdio::null()).stderr(Stdio::null()).status()
    };
}

/// Giống `--user-data-dir="?DIR"?(\s|$)` của bản Node: khớp đúng thư mục, không khớp tiền tố.
pub fn command_uses_dir(cmd: &str, dir: &Path) -> bool {
    let d = dir.to_string_lossy();
    for prefix in [format!("--user-data-dir={d}"), format!("--user-data-dir=\"{d}")] {
        let mut from = 0;
        while let Some(i) = cmd[from..].find(&prefix) {
            let after = &cmd[from + i + prefix.len()..];
            let after = after.strip_prefix('"').unwrap_or(after);
            if after.is_empty() || after.starts_with(char::is_whitespace) {
                return true;
            }
            from += i + 1;
        }
    }
    false
}

pub async fn wait_for_cdp_file(dir: &Path, timeout: Duration) -> Result<(u16, String), String> {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if let Ok(raw) = tokio::fs::read_to_string(dir.join(CDP_FILE)).await {
            let mut it = raw.split('\n');
            let port = it.next().and_then(|p| p.trim().parse::<u16>().ok()).unwrap_or(0);
            let path = it.next().map(str::trim).unwrap_or("");
            if port > 0 && !path.is_empty() {
                return Ok((port, path.to_string()));
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("Nhân không mở cổng CDP kịp thời gian".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[cfg(unix)]
    struct KillOnDrop(u32);
    #[cfg(unix)]
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            kill_pid(self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn kill_pid_zero_is_a_noop_and_we_survive() {
        kill_pid(0);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn command_uses_dir_exact_not_prefix() {
        let d = Path::new("/data/profiles/abc");
        assert!(command_uses_dir("/x/Chromium --user-data-dir=/data/profiles/abc --fingerprint=1", d));
        assert!(command_uses_dir("/x/Chromium --user-data-dir=\"/data/profiles/abc\"", d));
        assert!(command_uses_dir("/x/Chromium --user-data-dir=/data/profiles/abc", d));
        assert!(!command_uses_dir("/x/Chromium --user-data-dir=/data/profiles/abcd --x", d));
        assert!(!command_uses_dir("/x/Chromium --user-data-dir=/data/profiles/ab", d));
        assert!(!command_uses_dir("/usr/bin/vim notes.txt", d));
        let special = Path::new("/d/a.b+c(1)");
        assert!(command_uses_dir("c --user-data-dir=/d/a.b+c(1) x", special));
        assert!(!command_uses_dir("c --user-data-dir=/d/aXb+c(1) x", special));
        assert!(command_uses_dir("c --user-data-dir=\"/x/abc\"", Path::new("/x/abc")));
        assert!(!command_uses_dir("c --user-data-dir=/x/abc\"junk", Path::new("/x/abc")));
        assert!(command_uses_dir("c --user-data-dir=/x/abc\" y", Path::new("/x/abc")));
    }

    #[tokio::test]
    async fn wait_for_cdp_file_reads_port_and_path_or_times_out() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().to_path_buf();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            std::fs::write(p.join("DevToolsActivePort"), "9333\n/devtools/browser/abc\n").unwrap();
        });
        assert_eq!(wait_for_cdp_file(d.path(), std::time::Duration::from_secs(2)).await.unwrap(), (9333, "/devtools/browser/abc".to_string()));
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(wait_for_cdp_file(empty.path(), std::time::Duration::from_millis(250)).await.unwrap_err(), "Nhân không mở cổng CDP kịp thời gian");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawn_reports_exit_and_kill_works_and_pid_command_sees_args() {
        let c = spawn_engine(Path::new("/bin/sh"), &["-c".into(), "exit 3".into()]).unwrap();
        let mut exit = c.exit.clone();
        let code = tokio::time::timeout(std::time::Duration::from_secs(5), async { loop { if let Some(c) = *exit.borrow() { break c; } exit.changed().await.unwrap(); } }).await.unwrap();
        assert_eq!(code, Some(3));
        let long = spawn_engine(Path::new("/bin/sleep"), &["30".into()]).unwrap();
        let cmd = pid_command(long.pid).await.unwrap();
        assert!(cmd.contains("sleep 30"), "{cmd}");
        let _guard = KillOnDrop(long.pid);
        (long.terminate)();
        let mut e2 = long.exit.clone();
        let code = tokio::time::timeout(std::time::Duration::from_secs(5), async { loop { if let Some(c) = *e2.borrow() { break c; } e2.changed().await.unwrap(); } }).await.unwrap();
        assert_eq!(code, None);
        let k = spawn_engine(Path::new("/bin/sleep"), &["30".into()]).unwrap();
        let _g2 = KillOnDrop(k.pid);
        (k.kill)();
        let mut e3 = k.exit.clone();
        let code = tokio::time::timeout(std::time::Duration::from_secs(5), async { loop { if let Some(c) = *e3.borrow() { break c; } e3.changed().await.unwrap(); } }).await.unwrap();
        assert_eq!(code, None);
        assert!(pid_command(999_999).await.is_none());
        assert!(spawn_engine(Path::new("/khong/co/file"), &[]).is_err());
    }
}
