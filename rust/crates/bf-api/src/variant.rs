//! Bản chính và bản beta của app: tên, cổng, thư mục dữ liệu, và việc chép dữ liệu bản chính sang beta ở lần chạy đầu.
use crate::token::{app_data_dir, token_path};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Main,
    Beta,
}

impl Variant {
    pub fn from_identifier(id: &str) -> Variant {
        if id.ends_with(".beta") {
            Variant::Beta
        } else {
            Variant::Main
        }
    }

    pub fn app_name(self) -> &'static str {
        match self {
            Variant::Main => "Browser Fingerprint",
            Variant::Beta => "Browser Fingerprint Beta",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Variant::Main => 47800,
            Variant::Beta => 47801,
        }
    }

    pub fn data_dir(self) -> PathBuf {
        app_data_dir(self.app_name())
    }
}

/// Bản của app mà file chạy `exe` thuộc về: nằm trong "Browser Fingerprint Beta.app/Contents/MacOS" thì là beta.
pub fn variant_for_exe(exe: &Path) -> Variant {
    let comps: Vec<_> = exe.components().map(|c| c.as_os_str()).collect();
    let beta = comps.windows(3).any(|w| w[0] == "Browser Fingerprint Beta.app" && w[1] == "Contents" && w[2] == "MacOS");
    if beta {
        Variant::Beta
    } else {
        Variant::Main
    }
}

/// Cổng và file token cho `bf` và `bf mcp`: biến môi trường thắng, không thì theo bản app chứa file chạy `exe`.
pub fn resolve_conn(exe: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> Result<(u16, PathBuf), String> {
    let variant = exe.map(variant_for_exe).unwrap_or(Variant::Main);
    let port = match env("BF_API_PORT").filter(|v| !v.is_empty()) {
        None => variant.default_port(),
        Some(raw) => raw.parse::<u16>().ok().filter(|p| *p >= 1).ok_or("BF_API_PORT không hợp lệ")?,
    };
    Ok((port, default_token_file(exe, env)))
}

/// File token: BF_API_TOKEN_FILE nếu có, không thì token trong thư mục dữ liệu của bản chứa file chạy `exe`.
pub fn default_token_file(exe: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    env("BF_API_TOKEN_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| token_path(&exe.map(variant_for_exe).unwrap_or(Variant::Main).data_dir()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyReport {
    pub files: u64,
    pub bytes: u64,
    pub engines_linked: bool,
}

/// Bản chính có đang lắng nghe trên cổng này không (thử kết nối TCP tới 127.0.0.1 trong 500 ms).
pub async fn main_app_running(port: u16) -> bool {
    matches!(
        tokio::time::timeout(Duration::from_millis(500), tokio::net::TcpStream::connect(("127.0.0.1", port))).await,
        Ok(Ok(_))
    )
}

struct Ctx<'a> {
    src_root: &'a Path,
    files: u64,
    bytes: u64,
    all_linked: bool,
}

fn err(ctx: &Ctx, path: &Path, e: &std::io::Error) -> String {
    let rel = path.strip_prefix(ctx.src_root).unwrap_or(path);
    format!("Không chép được {} ({:?})", rel.display(), e.kind())
}

/// Chép (hoặc liên kết cứng) đệ quy. Không đi theo symlink; không ghi vào nguồn.
fn copy_tree(ctx: &mut Ctx, from: &Path, to: &Path, link: bool) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| err(ctx, from, &e))?;
    let rd = fs::read_dir(from).map_err(|e| err(ctx, from, &e))?;
    for entry in rd {
        let entry = entry.map_err(|e| err(ctx, from, &e))?;
        let (sp, dp) = (entry.path(), to.join(entry.file_name()));
        let ft = entry.file_type().map_err(|e| err(ctx, &sp, &e))?;
        if ft.is_symlink() {
            continue;
        } else if ft.is_dir() {
            copy_tree(ctx, &sp, &dp, link)?;
        } else if ft.is_file() {
            copy_file(ctx, &sp, &dp, link)?;
        }
    }
    Ok(())
}

fn copy_file(ctx: &mut Ctx, from: &Path, to: &Path, link: bool) -> Result<(), String> {
    // Lần chạy lại sau lỗi: bỏ file dở dang ở đích (có thể chỉ đọc) trước khi ghi.
    if fs::symlink_metadata(to).is_ok() {
        fs::remove_file(to).map_err(|e| err(ctx, from, &e))?;
    }
    if link && fs::hard_link(from, to).is_ok() {
        let len = fs::metadata(to).map_err(|e| err(ctx, from, &e))?.len();
        ctx.files += 1;
        ctx.bytes += len;
        return Ok(());
    }
    if link {
        ctx.all_linked = false;
    }
    let n = fs::copy(from, to).map_err(|e| err(ctx, from, &e))?;
    ctx.files += 1;
    ctx.bytes += n;
    Ok(())
}

/// Chép dữ liệu bản chính sang beta. `db.sqlite` được chép CUỐI CÙNG nên sự có mặt của nó đánh dấu một lần chép trọn vẹn;
/// nếu lỗi giữa chừng thì chạy lại được (file dở dang ở đích bị ghi đè).
pub fn copy_from_main(main: &Path, beta: &Path) -> Result<CopyReport, String> {
    if fs::symlink_metadata(beta.join("db.sqlite")).is_ok() {
        return Err("Thư mục của bản beta đã có dữ liệu; không chép đè".into());
    }
    let is_file = |p: &Path| fs::symlink_metadata(p).map(|m| m.is_file()).unwrap_or(false);
    let is_dir = |p: &Path| fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false);
    let mut ctx = Ctx { src_root: main, files: 0, bytes: 0, all_linked: true };
    fs::create_dir_all(beta).map_err(|e| format!("Không tạo được thư mục của bản beta ({:?})", e.kind()))?;
    for name in ["profiles", "extensions"] {
        let sp = main.join(name);
        if is_dir(&sp) {
            copy_tree(&mut ctx, &sp, &beta.join(name), false)?;
        }
    }
    let mut engines_linked = false;
    let engines = main.join("engines");
    if is_dir(&engines) {
        copy_tree(&mut ctx, &engines, &beta.join("engines"), true)?;
        engines_linked = ctx.all_linked;
    }
    for name in ["api-token", "Local State", "db.sqlite-wal", "db.sqlite-shm"] {
        let sp = main.join(name);
        if is_file(&sp) {
            copy_file(&mut ctx, &sp, &beta.join(name), false)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let t = beta.join("api-token");
        if t.exists() {
            fs::set_permissions(&t, fs::Permissions::from_mode(0o600)).map_err(|e| format!("Không đặt được quyền cho api-token ({:?})", e.kind()))?;
        }
    }
    let db = main.join("db.sqlite");
    if is_file(&db) {
        // Chép vào tệp tạm rồi đổi tên: db chép dở không bao giờ để lại db.sqlite.
        let tmp = beta.join("db.sqlite.tmp");
        let _ = fs::remove_file(&tmp);
        let r = copy_file(&mut ctx, &db, &tmp, false).and_then(|_| {
            fs::rename(&tmp, beta.join("db.sqlite")).map_err(|e| format!("Không hoàn tất chép db.sqlite ({:?})", e.kind()))
        });
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        r?;
    }
    Ok(CopyReport { files: ctx.files, bytes: ctx.bytes, engines_linked })
}

#[cfg(test)]
mod exe_detect_tests {
    use super::*;

    const MAIN_EXE: &str = "/Applications/Browser Fingerprint.app/Contents/MacOS/bf";
    const BETA_EXE: &str = "/Volumes/x/Browser Fingerprint Beta.app/Contents/MacOS/bf";

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn main_app_path_uses_main_defaults() {
        let (port, file) = resolve_conn(Some(Path::new(MAIN_EXE)), &no_env).unwrap();
        assert_eq!(port, 47800);
        assert_eq!(file, token_path(&Variant::Main.data_dir()));
    }

    #[test]
    fn beta_app_path_uses_beta_defaults() {
        let (port, file) = resolve_conn(Some(Path::new(BETA_EXE)), &no_env).unwrap();
        assert_eq!(port, 47801);
        assert_eq!(file, token_path(&app_data_dir("Browser Fingerprint Beta")));
    }

    #[test]
    fn env_overrides_beat_detection() {
        let env = |k: &str| match k {
            "BF_API_PORT" => Some("5555".to_string()),
            "BF_API_TOKEN_FILE" => Some("/tmp/t/api-token".to_string()),
            _ => None,
        };
        let (port, file) = resolve_conn(Some(Path::new(BETA_EXE)), &env).unwrap();
        assert_eq!(port, 5555);
        assert_eq!(file, PathBuf::from("/tmp/t/api-token"));
    }

    #[test]
    fn invalid_port_is_an_error_and_empty_env_counts_as_unset() {
        let bad = |k: &str| (k == "BF_API_PORT").then(|| "abc".to_string());
        assert!(resolve_conn(Some(Path::new(BETA_EXE)), &bad).is_err());
        let empty = |_: &str| Some(String::new());
        assert_eq!(resolve_conn(Some(Path::new(BETA_EXE)), &empty).unwrap().0, 47801);
    }

    #[test]
    fn unrelated_or_missing_path_is_main() {
        for p in ["/usr/local/bin/bf", "/x/Browser Fingerprint Beta.app/bf", "/x/Browser Fingerprint Beta.app/Contents/Resources/bf", "/x/Not Browser Fingerprint Beta.app/Contents/MacOS/bf"] {
            assert_eq!(variant_for_exe(Path::new(p)), Variant::Main, "{p}");
        }
        assert_eq!(resolve_conn(None, &no_env).unwrap().0, 47800);
    }
}
