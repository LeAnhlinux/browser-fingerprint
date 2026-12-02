mod support;
use bf_api::serve::{serve, TestSecrets};
use bf_core::secrets::SecretBox;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use support::*;

fn env_on(k: &str) -> Option<String> {
    (k == "BF_TEST_SECRETS").then(|| "1".to_string())
}

// 'từ chối chạy nếu không có BF_TEST_SECRETS=1'
#[tokio::test]
async fn refuses_without_test_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let r = serve(dir.path(), 0, &|_| None).await;
    assert_eq!(r.err().unwrap(), "bf-serve chỉ dùng cho test: cần BF_TEST_SECRETS=1");
}

// 'từ chối chạy trên thư mục dữ liệu thật của app'
#[tokio::test]
async fn refuses_real_data_dir() {
    let r = serve(&bf_api::token::default_data_dir(), 0, &env_on).await;
    assert_eq!(r.err().unwrap(), "bf-serve không được chạy trên thư mục dữ liệu thật của app");
}

// 'dựng API trên thư mục tạm, tạo token 600, trả lời /v1/info'
#[tokio::test]
async fn serves_info_with_0600_token() {
    let dir = tempfile::tempdir().unwrap();
    let h = serve(dir.path(), 0, &env_on).await.unwrap();
    let file = dir.path().join("api-token");
    let token = std::fs::read_to_string(&file).unwrap().trim().to_string();
    assert_eq!(token.len(), 64);
    assert!(token.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let r = http(h.port, "GET", "/v1/info", Req { token: Some(Some(token)), ..Default::default() }).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json["apiVersion"], json!(1));
    h.close().await;
}

// 'mã hoá test có tiền tố t1: và giải được'
#[test]
fn test_secrets_roundtrip() {
    use base64::Engine;
    let s = TestSecrets;
    assert_eq!(s.encrypt("p@ss").unwrap(), format!("t1:{}", base64::engine::general_purpose::STANDARD.encode("p@ss")));
    assert_eq!(s.decrypt(&s.encrypt("xin chào").unwrap()).unwrap(), "xin chào");
    assert!(s.decrypt("v10abc").unwrap_err().to_string().contains("Không giải mã được"));
}

#[cfg(unix)]
#[tokio::test]
async fn real_binary_ready_info_and_sigterm() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bf-serve"))
        .args(["--data-dir", dir.path().to_str().unwrap(), "--port", "0"])
        .env("BF_TEST_SECRETS", "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port: u16 = line.trim().strip_prefix("READY ").expect(&line).parse().unwrap();
    let file = dir.path().join("api-token");
    let raw = std::fs::read_to_string(&file).unwrap();
    assert_eq!(raw.len(), 65);
    assert!(raw.ends_with('\n'));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let r = http(port, "GET", "/v1/info", Req { token: Some(Some(raw.trim().to_string())), ..Default::default() }).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json["apiVersion"], json!(1));
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("bf-serve không thoát sau SIGTERM");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(status.code(), Some(0));
}
