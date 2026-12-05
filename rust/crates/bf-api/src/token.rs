//! Dịch từ packages/api/src/token.ts.
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 47800;
const APP_DIR_NAME: &str = "Browser Fingerprint";
const TOKEN_FILE: &str = "api-token";

fn valid(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Thư mục dữ liệu mặc định của app theo hệ điều hành (trùng app.getPath('userData') của bản Electron).
pub fn default_data_dir_for(os: &str, env: &dyn Fn(&str) -> Option<String>, home: &Path) -> PathBuf {
    data_dir_for(APP_DIR_NAME, os, env, home)
}

/// Như `default_data_dir_for` nhưng với tên thư mục của app (bản chính hoặc beta).
fn data_dir_for(app_name: &str, os: &str, env: &dyn Fn(&str) -> Option<String>, home: &Path) -> PathBuf {
    let non_empty = |k: &str| env(k).filter(|v| !v.is_empty());
    match os {
        "macos" => home.join("Library").join("Application Support").join(app_name),
        "windows" => non_empty("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming")).join(app_name),
        _ => non_empty("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join(app_name),
    }
}

fn home_dir() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from).unwrap_or_default()
}

/// Thư mục dữ liệu của app có tên `app_name`, cùng quy tắc với `default_data_dir`.
pub fn app_data_dir(app_name: &str) -> PathBuf {
    data_dir_for(app_name, std::env::consts::OS, &|k| std::env::var(k).ok(), &home_dir())
}

/// Thư mục dữ liệu của `bf server` trên Linux.
pub const SERVER_DATA_DIR: &str = "/var/lib/browser-fingerprint";

/// Trên Linux, thư mục của `bf server` được ưu tiên khi nó đã tồn tại; không thì dùng `fallback`.
fn linux_default_dir(exists: &dyn Fn(&Path) -> bool, fallback: PathBuf) -> PathBuf {
    if exists(Path::new(SERVER_DATA_DIR)) {
        PathBuf::from(SERVER_DATA_DIR)
    } else {
        fallback
    }
}

pub fn default_data_dir() -> PathBuf {
    let dir = app_data_dir(APP_DIR_NAME);
    if cfg!(target_os = "linux") {
        linux_default_dir(&|p| p.is_dir(), dir)
    } else {
        dir
    }
}

pub fn token_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOKEN_FILE)
}

/// Chuẩn hoá đường dẫn theo từ vựng (bỏ `.`, xử lý `..`), không chạm vào hệ thống file; giống `path.resolve` của Node cho đường dẫn tuyệt đối.
pub fn normalize_lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Thư mục duy nhất mà các tool file của MCP được đọc và ghi.
pub fn mcp_files_dir(env: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    if let Some(dir) = env("BF_MCP_FILE_DIR").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(&dir);
        if !p.is_absolute() {
            return Err("BF_MCP_FILE_DIR phải là đường dẫn tuyệt đối".into());
        }
        return Ok(normalize_lexical(&p));
    }
    let token_file = crate::variant::default_token_file(std::env::current_exe().ok().as_deref(), env);
    Ok(normalize_lexical(&token_file.parent().map(Path::to_path_buf).unwrap_or_default().join("mcp-files")))
}

fn read_valid(file: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(file).ok()?;
    let t = raw.trim();
    valid(t).then(|| t.to_string())
}

fn restrict(file: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
            let code = e.raw_os_error().map(|c| format!("os {c}")).unwrap_or_else(|| "lỗi không rõ".into());
            format!("Không đặt được quyền riêng tư cho file token tại {} ({code})", file.display())
        })?;
    }
    // Windows: bảo vệ dựa vào ACL riêng của thư mục dữ liệu.
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

/// Phía app: đọc token đang có, hoặc sinh mới. Token mới không bao giờ nằm trong file có quyền rộng hơn 0600.
pub fn load_or_create_token(file: &Path) -> Result<String, String> {
    if let Some(t) = read_valid(file) {
        restrict(file)?;
        return Ok(t);
    }
    let token = hex::encode(rand::random::<[u8; 32]>());
    let dir = file.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".api-token.{}.tmp", hex::encode(rand::random::<[u8; 6]>())));
    let write = || -> std::io::Result<()> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        o.open(&tmp)?.write_all(format!("{token}\n").as_bytes())?;
        std::fs::rename(&tmp, file)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Không ghi được file token tại {} ({})", file.display(), e.kind())
    })?;
    Ok(token)
}

/// Phía CLI và MCP: chỉ đọc. Không bao giờ tạo file, không bao giờ đưa nội dung file vào thông báo lỗi.
pub fn read_token(file: &Path) -> Result<String, String> {
    read_valid(file).ok_or_else(|| format!("Không đọc được token của API tại {}. Hãy mở app Browser Fingerprint ít nhất một lần.", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_server_dir_preferred_when_present() {
        let fallback = || PathBuf::from("/home/u/.config/Browser Fingerprint");
        assert_eq!(linux_default_dir(&|p| p == Path::new(SERVER_DATA_DIR), fallback()), PathBuf::from(SERVER_DATA_DIR));
        assert_eq!(linux_default_dir(&|_| false, fallback()), fallback());
    }
}
