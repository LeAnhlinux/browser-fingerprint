#![cfg(not(all(target_os = "linux", feature = "server")))]
//! Bản không có `server` hoặc không phải Linux: `bf server ...` báo lỗi và thoát mã 2.
#[test]
fn server_command_unavailable() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_bf")).args(["server", "run"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("chỉ có trong bản Browser Fingerprint Server cho Linux"));
}
