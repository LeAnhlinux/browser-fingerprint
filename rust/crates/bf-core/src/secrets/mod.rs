use crate::error::{CoreError, Result};
use aes_gcm::aead::{Aead, KeyInit};
use base64::Engine;
use std::path::Path;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;

pub trait SecretBox: Send + Sync {
    fn encrypt(&self, plain: &str) -> Result<String>;
    fn decrypt(&self, cipher: &str) -> Result<String>;
}

const PREFIX: &[u8] = b"v10";
const BAD: &str = "Không giải mã được";
type CbcEnc = cbc::Encryptor<aes::Aes128>;
type CbcDec = cbc::Decryptor<aes::Aes128>;

enum Key {
    Cbc([u8; 16]),
    Gcm([u8; 32]),
}

/// Chuẩn os_crypt của Chromium mà safeStorage của Electron dùng, tiền tố "v10".
pub struct OsCrypt {
    key: Key,
}

impl OsCrypt {
    /// macOS: khoá = PBKDF2-HMAC-SHA1(mật khẩu Keychain, "saltysalt", 1003 vòng, 16 byte).
    pub fn from_password(pw: &[u8]) -> OsCrypt {
        let mut k = [0u8; 16];
        pbkdf2::pbkdf2_hmac::<sha1::Sha1>(pw, b"saltysalt", 1003, &mut k);
        OsCrypt { key: Key::Cbc(k) }
    }

    /// Windows: khoá AES-256 lấy từ Local State (đã giải DPAPI).
    pub fn from_aes256_key(key: [u8; 32]) -> OsCrypt {
        OsCrypt { key: Key::Gcm(key) }
    }

    /// Khoá của app theo đúng cách Electron lưu. `create`: tạo khoá mới nếu máy chưa có.
    #[allow(unused_variables)]
    pub fn for_app(app_name: &str, data_dir: &Path, create: bool) -> Result<OsCrypt> {
        #[cfg(target_os = "macos")]
        {
            let pw = macos::keychain_password(&format!("{app_name} Safe Storage"), &format!("{app_name} Key"), create)?;
            Ok(OsCrypt::from_password(&pw))
        }
        #[cfg(windows)]
        {
            Ok(OsCrypt::from_aes256_key(windows::local_state_key(data_dir, create)?))
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            Err(CoreError::Internal("chưa hỗ trợ mã hoá trên hệ điều hành này".into()))
        }
    }
}

fn bad() -> CoreError {
    CoreError::user(BAD)
}

impl SecretBox for OsCrypt {
    fn encrypt(&self, plain: &str) -> Result<String> {
        let mut out = PREFIX.to_vec();
        match &self.key {
            Key::Cbc(k) => {
                use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
                out.extend(CbcEnc::new(k.into(), &[b' '; 16].into()).encrypt_padded_vec_mut::<Pkcs7>(plain.as_bytes()));
            }
            Key::Gcm(k) => {
                let nonce: [u8; 12] = rand::random();
                let ct = aes_gcm::Aes256Gcm::new(k.into())
                    .encrypt(&nonce.into(), plain.as_bytes())
                    .map_err(|_| CoreError::Internal("mã hoá thất bại".into()))?;
                out.extend_from_slice(&nonce);
                out.extend(ct);
            }
        }
        Ok(base64::engine::general_purpose::STANDARD.encode(out))
    }

    fn decrypt(&self, cipher: &str) -> Result<String> {
        let raw = base64::engine::general_purpose::STANDARD.decode(cipher).map_err(|_| bad())?;
        let body = raw.strip_prefix(PREFIX).ok_or_else(bad)?;
        let plain = match &self.key {
            Key::Cbc(k) => {
                use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
                CbcDec::new(k.into(), &[b' '; 16].into()).decrypt_padded_vec_mut::<Pkcs7>(body).map_err(|_| bad())?
            }
            Key::Gcm(k) => {
                if body.len() < 12 + 16 {
                    return Err(bad());
                }
                let (nonce, ct) = body.split_at(12);
                aes_gcm::Aes256Gcm::new(k.into()).decrypt(nonce.into(), ct).map_err(|_| bad())?
            }
        };
        String::from_utf8(plain).map_err(|_| bad())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbc_roundtrip_and_v10_prefix() {
        let c = OsCrypt::from_password(b"mat-khau-keychain");
        let enc = c.encrypt("Mật khẩu proxy: p@ss:1").unwrap();
        let raw = base64::engine::general_purpose::STANDARD.decode(&enc).unwrap();
        assert_eq!(&raw[..3], b"v10");
        assert_eq!((raw.len() - 3) % 16, 0);
        assert_eq!(c.decrypt(&enc).unwrap(), "Mật khẩu proxy: p@ss:1");
    }

    #[test]
    fn cbc_is_deterministic_like_chromium() {
        // Chromium dùng IV cố định trên macOS: cùng khoá cùng chữ thì cùng bản mã.
        let c = OsCrypt::from_password(b"x");
        assert_eq!(c.encrypt("abc").unwrap(), c.encrypt("abc").unwrap());
    }

    #[test]
    fn gcm_roundtrip_layout() {
        let c = OsCrypt::from_aes256_key([7u8; 32]);
        let enc = c.encrypt("xin chào").unwrap();
        let raw = base64::engine::general_purpose::STANDARD.decode(&enc).unwrap();
        assert_eq!(&raw[..3], b"v10");
        assert_eq!(raw.len(), 3 + 12 + "xin chào".len() + 16);
        assert_eq!(c.decrypt(&enc).unwrap(), "xin chào");
        assert_ne!(c.encrypt("xin chào").unwrap(), enc, "nonce ngẫu nhiên");
    }

    #[test]
    fn rejects_garbage_with_vietnamese_message() {
        let c = OsCrypt::from_password(b"x");
        for bad in ["", "không-phải-base64", "dDE6YWJj", "djEwAAAA"] {
            assert_eq!(c.decrypt(bad).unwrap_err().to_string(), "Không giải mã được");
        }
        let other = OsCrypt::from_password(b"y").encrypt("abc").unwrap();
        assert!(c.decrypt(&other).is_err());
    }
}
