use bf_api::token::*;
use std::path::Path;

fn is_token(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

// 'cổng mặc định và đường dẫn file token'
#[test]
fn default_port_and_token_path() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(DEFAULT_PORT, 47800);
    assert_eq!(token_path(dir.path()), dir.path().join("api-token"));
}

// 'thư mục dữ liệu mặc định theo hệ điều hành'
#[test]
fn default_dir_per_os() {
    let none = |_: &str| None;
    let home = Path::new("/home/u");
    assert_eq!(default_data_dir_for("macos", &none, home), Path::new("/home/u/Library/Application Support/Browser Fingerprint"));
    let appdata = |k: &str| (k == "APPDATA").then(|| "C:\\Users\\u\\AppData\\Roaming".to_string());
    assert_eq!(default_data_dir_for("windows", &appdata, home), Path::new("C:\\Users\\u\\AppData\\Roaming").join("Browser Fingerprint"));
    assert_eq!(default_data_dir_for("windows", &none, home), home.join("AppData").join("Roaming").join("Browser Fingerprint"));
    let xdg = |k: &str| (k == "XDG_CONFIG_HOME").then(|| "/x".to_string());
    assert_eq!(default_data_dir_for("linux", &xdg, home), Path::new("/x/Browser Fingerprint"));
    assert_eq!(default_data_dir_for("linux", &none, home), Path::new("/home/u/.config/Browser Fingerprint"));
}

// 'sinh token 64 ký tự hex, ghi file quyền 0600, và giữ nguyên ở lần gọi sau'
#[test]
fn creates_token_with_0600_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let f = token_path(dir.path());
    let first = load_or_create_token(&f).unwrap();
    assert!(is_token(&first));
    assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), first);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(load_or_create_token(&f).unwrap(), first);
    assert_eq!(read_token(&f).unwrap(), first);
}

// 'hai thư mục khác nhau cho hai token khác nhau'
#[test]
fn different_dirs_different_tokens() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    assert_ne!(load_or_create_token(&token_path(a.path())).unwrap(), load_or_create_token(&token_path(b.path())).unwrap());
}

// 'file token hỏng thì thay bằng token mới; file quyền lỏng thì siết lại'
#[test]
fn corrupt_replaced_loose_tightened() {
    let dir = tempfile::tempdir().unwrap();
    let f = token_path(dir.path());
    std::fs::write(&f, "không phải token").unwrap();
    let fresh = load_or_create_token(&f).unwrap();
    assert!(is_token(&fresh));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert_eq!(load_or_create_token(&f).unwrap(), fresh);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

// 'file hỏng quyền lỏng được thay bằng token mới quyền 0600, không để lại file tạm'
#[test]
fn loose_corrupt_replaced_no_temp_left() {
    let dir = tempfile::tempdir().unwrap();
    let f = token_path(dir.path());
    std::fs::write(&f, "không phải token").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let fresh = load_or_create_token(&f).unwrap();
    assert!(is_token(&fresh));
    assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), fresh);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["api-token".to_string()]);
}

// 'readToken báo lỗi rõ khi thiếu hoặc sai dạng, không tự tạo file'
#[test]
fn read_token_errors_without_creating() {
    let dir = tempfile::tempdir().unwrap();
    let f = token_path(dir.path());
    assert!(read_token(&f).unwrap_err().contains("Không đọc được token của API"));
    assert!(!f.exists());
    std::fs::write(&f, "abc").unwrap();
    assert!(read_token(&f).unwrap_err().contains("Không đọc được token của API"));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "abc");
}

// 'thông báo lỗi của readToken nêu đường dẫn file nhưng không nêu nội dung file'
#[test]
fn read_token_error_names_path_not_content() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("api-token");
    std::fs::write(&f, "NOI-DUNG-BI-MAT").unwrap();
    let e = read_token(&f).unwrap_err();
    assert_eq!(e, format!("Không đọc được token của API tại {}. Hãy mở app Browser Fingerprint ít nhất một lần.", f.display()));
    assert!(e.contains(&f.display().to_string()));
    assert!(!e.contains("NOI-DUNG-BI-MAT"));
}

#[cfg(unix)]
#[test]
fn mcp_files_dir_is_lexically_normalized() {
    let env = |k: &str| (k == "BF_MCP_FILE_DIR").then(|| "/a/b/../c/./d/".to_string());
    assert_eq!(mcp_files_dir(&env).unwrap(), Path::new("/a/c/d"));
    let env = |k: &str| (k == "BF_MCP_FILE_DIR").then(|| "/../x//y".to_string());
    assert_eq!(mcp_files_dir(&env).unwrap(), Path::new("/x/y"));
    let env = |k: &str| (k == "BF_API_TOKEN_FILE").then(|| "/data/sub/../api-token".to_string());
    assert_eq!(mcp_files_dir(&env).unwrap(), Path::new("/data/mcp-files"));
    let env = |k: &str| (k == "BF_MCP_FILE_DIR").then(|| "rel/x".to_string());
    assert!(mcp_files_dir(&env).is_err());
}

#[cfg(windows)]
#[test]
fn mcp_files_dir_is_lexically_normalized_windows() {
    let env = |k: &str| (k == "BF_MCP_FILE_DIR").then(|| r"C:\a\b\..\c\.\d\".to_string());
    assert_eq!(mcp_files_dir(&env).unwrap(), Path::new(r"C:\a\c\d"));
    let env = |k: &str| (k == "BF_API_TOKEN_FILE").then(|| r"C:\data\sub\..\api-token".to_string());
    assert_eq!(mcp_files_dir(&env).unwrap(), Path::new(r"C:\data\mcp-files"));
    let env = |k: &str| (k == "BF_MCP_FILE_DIR").then(|| r"rel\x".to_string());
    assert!(mcp_files_dir(&env).is_err());
}
