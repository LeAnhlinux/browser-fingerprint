//! Khoá AES-256 lưu trong file (Linux server: không có Keychain/DPAPI).
use crate::error::{CoreError, Result};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

fn internal(m: impl Into<String>) -> CoreError {
    CoreError::Internal(m.into())
}

pub fn load_or_create(path: &Path, create: bool) -> Result<[u8; 32]> {
    match std::fs::metadata(path) {
        Ok(meta) => {
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(internal(format!("{} phải có quyền 0600", path.display())));
            }
            let bytes = std::fs::read(path).map_err(|e| internal(e.to_string()))?;
            bytes.try_into().map_err(|_| internal("secret.key sai độ dài (cần 32 byte)"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Err(CoreError::user("Chưa có khoá mã hoá (secret.key)"));
            }
            let key: [u8; 32] = rand::random();
            let dir = path.parent().ok_or_else(|| internal("đường dẫn khoá không hợp lệ"))?;
            std::fs::create_dir_all(dir).map_err(|e| internal(e.to_string()))?;
            let tmp = dir.join(format!(".secret.key.{}.tmp", std::process::id()));
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(|e| internal(e.to_string()))?;
            f.write_all(&key).and_then(|_| f.sync_all()).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                internal(e.to_string())
            })?;
            // hard_link thất bại nếu file đích đã có: không bao giờ ghi đè khoá của tiến trình khác.
            let linked = std::fs::hard_link(&tmp, path);
            let _ = std::fs::remove_file(&tmp);
            match linked {
                Ok(()) => Ok(key),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => load_or_create(path, false),
                Err(e) => Err(internal(e.to_string())),
            }
        }
        Err(e) => Err(internal(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn creates_0600_and_reads_back_same_key() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("secret.key");
        let k1 = load_or_create(&p, true).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&p).unwrap().len(), 32);
        assert_eq!(load_or_create(&p, true).unwrap(), k1);
        assert_eq!(load_or_create(&p, false).unwrap(), k1);
    }

    #[test]
    fn missing_without_create_errors_and_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("secret.key");
        assert!(load_or_create(&p, false).is_err());
        assert!(!p.exists());
    }

    #[test]
    fn wrong_length_is_rejected_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("secret.key");
        std::fs::write(&p, b"short").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        let e = load_or_create(&p, true).unwrap_err().to_string();
        assert!(e.contains("độ dài"), "{e}");
        assert_eq!(std::fs::read(&p).unwrap(), b"short");
    }

    #[test]
    fn loose_permissions_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("secret.key");
        std::fs::write(&p, [1u8; 32]).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = load_or_create(&p, true).unwrap_err().to_string();
        assert!(e.contains("0600"), "{e}");
    }

    #[test]
    fn roundtrip_with_oscrypt() {
        let d = tempfile::tempdir().unwrap();
        let c = crate::secrets::OsCrypt::from_aes256_key(load_or_create(&d.path().join("secret.key"), true).unwrap());
        use crate::secrets::SecretBox;
        assert_eq!(c.decrypt(&c.encrypt("p@ss").unwrap()).unwrap(), "p@ss");
    }
}
