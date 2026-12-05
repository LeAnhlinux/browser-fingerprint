//! Cấu hình `bf server`: file TOML, biến môi trường BF_DATA_DIR / BF_API_PORT ghi đè.
use crate::token::{DEFAULT_PORT, SERVER_DATA_DIR};
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const DEFAULT_CONFIG: &str = "/etc/browser-fingerprint/server.toml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub port: u16,
    pub public_host: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Raw {
    data_dir: Option<String>,
    port: Option<u16>,
    public_host: Option<String>,
}

fn valid_host(h: &str) -> bool {
    !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
}

impl ServerConfig {
    /// `path`: None dùng DEFAULT_CONFIG. File không tồn tại thì dùng giá trị mặc định.
    pub fn load(path: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> Result<ServerConfig, String> {
        let path = path.unwrap_or(Path::new(DEFAULT_CONFIG));
        let raw: Raw = match std::fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("Cấu hình {} sai: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Raw::default(),
            Err(e) => return Err(format!("Không đọc được {}: {e}", path.display())),
        };
        let non_empty = |k: &str| env(k).filter(|v| !v.is_empty());
        let data_dir = PathBuf::from(non_empty("BF_DATA_DIR").or(raw.data_dir).unwrap_or_else(|| SERVER_DATA_DIR.into()));
        if !data_dir.is_absolute() {
            return Err("data_dir phải là đường dẫn tuyệt đối".into());
        }
        let port = match non_empty("BF_API_PORT") {
            Some(p) => p.parse::<u16>().map_err(|_| "BF_API_PORT không hợp lệ".to_string())?,
            None => raw.port.unwrap_or(DEFAULT_PORT),
        };
        if port == 0 {
            return Err("port phải khác 0".into());
        }
        let public_host = match raw.public_host.map(|h| h.trim().to_lowercase()) {
            None => None,
            Some(h) if h.is_empty() => None,
            Some(h) if valid_host(&h) => Some(h),
            Some(_) => return Err("public_host chỉ gồm tên miền và cổng, ví dụ bf.example.com:9443".into()),
        };
        Ok(ServerConfig { data_dir, port, public_host })
    }
}

// Đường dẫn trong test là kiểu Unix; `bf server` chỉ chạy trên Linux.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn defaults_without_file() {
        let d = tempfile::tempdir().unwrap();
        let c = ServerConfig::load(Some(&d.path().join("missing.toml")), &no_env).unwrap();
        assert_eq!(c.data_dir, std::path::PathBuf::from(SERVER_DATA_DIR));
        assert_eq!(c.port, 47800);
        assert_eq!(c.public_host, None);
    }

    #[test]
    fn reads_file_and_env_overrides() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s.toml");
        std::fs::write(&f, "data_dir = \"/srv/bf\"\nport = 48000\npublic_host = \"BF.Example.com:9443\"\n").unwrap();
        let c = ServerConfig::load(Some(&f), &no_env).unwrap();
        assert_eq!((c.data_dir.to_str().unwrap(), c.port, c.public_host.as_deref()), ("/srv/bf", 48000, Some("bf.example.com:9443")));
        let env = |k: &str| match k {
            "BF_DATA_DIR" => Some("/x".to_string()),
            "BF_API_PORT" => Some("49000".to_string()),
            _ => None,
        };
        let c = ServerConfig::load(Some(&f), &env).unwrap();
        assert_eq!((c.data_dir.to_str().unwrap(), c.port), ("/x", 49000));
    }

    #[test]
    fn rejects_bad_values() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s.toml");
        for bad in ["port = 0", "port = \"x\"", "data_dir = \"rel/dir\"", "public_host = \"https://a.com\"", "public_host = \"a.com/x\"", "unknown = 1"] {
            std::fs::write(&f, bad).unwrap();
            assert!(ServerConfig::load(Some(&f), &no_env).is_err(), "{bad}");
        }
        std::fs::write(&f, "public_host = \"\"").unwrap();
        assert_eq!(ServerConfig::load(Some(&f), &no_env).unwrap().public_host, None);
    }
}
