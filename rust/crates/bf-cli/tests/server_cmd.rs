#![cfg(all(target_os = "linux", feature = "server"))]
//! Chạy file `bf` thật: set-password, run, kiểm /ui/session, quyền file, SIGTERM.
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn get(port: u16, path: &str) -> Option<(u16, String)> {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = String::new();
    s.read_to_string(&mut buf).ok()?;
    let code = buf.split(' ').nth(1)?.parse().ok()?;
    Some((code, buf))
}

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn server_run_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = tmp.path().join("server.toml");
    let data = tmp.path().join("data");
    std::fs::write(&cfg, format!("data_dir = \"{}\"\nport = {port}\n", data.display())).unwrap();
    let bf = env!("CARGO_BIN_EXE_bf");

    let mut sp = Command::new(bf).args(["server", "set-password", "--config"]).arg(&cfg).stdin(Stdio::piped()).spawn().unwrap();
    sp.stdin.take().unwrap().write_all(b"mat-khau-dai-du-12\n").unwrap();
    assert_eq!(sp.wait().unwrap().code(), Some(0));
    assert!(data.join("web-password").exists());

    let mut child = Command::new(bf).args(["server", "run", "--config"]).arg(&cfg).stderr(Stdio::piped()).spawn().unwrap();
    let start = Instant::now();
    let body = loop {
        if let Some((200, b)) = get(port, "/ui/session") {
            break b;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let mut err = String::new();
            let _ = child.stderr.take().unwrap().read_to_string(&mut err);
            panic!("server không lên trong 10 giây; stderr: {err}");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(body.contains("\"passwordSet\":true"), "{body}");
    assert_eq!(mode(&data.join("secret.key")), 0o600);
    assert_eq!(mode(&data.join("api-token")), 0o600);

    let pid = child.id().to_string();
    assert!(Command::new("kill").args(["-TERM", &pid]).status().unwrap().success());
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let mut err = String::new();
            let _ = child.stderr.take().unwrap().read_to_string(&mut err);
            panic!("server không thoát sau SIGTERM; stderr: {err}");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    assert_eq!(status.code(), Some(0), "stderr: {err}");
}

#[test]
fn server_token_prints_path_and_value() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("server.toml");
    std::fs::write(&cfg, format!("data_dir = \"{}\"\n", tmp.path().display())).unwrap();
    let bf = env!("CARGO_BIN_EXE_bf");
    let token_file = tmp.path().join("api-token");
    // Token không hợp lệ: không in gì ra stdout, báo lỗi ở stderr, mã 1.
    std::fs::write(&token_file, "abc123\n").unwrap();
    let out = Command::new(bf).args(["server", "token", "--show", "--config"]).arg(&cfg).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("Lỗi: "), "{}", String::from_utf8_lossy(&out.stderr));
    // Token hợp lệ (64 ký tự hex, 0600).
    let token = "ab".repeat(32);
    std::fs::write(&token_file, format!("{token}\n")).unwrap();
    std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let out = Command::new(bf).args(["server", "token", "--config"]).arg(&cfg).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).trim().ends_with("api-token"));
    let out = Command::new(bf).args(["server", "token", "--show", "--config"]).arg(&cfg).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), token);
}
