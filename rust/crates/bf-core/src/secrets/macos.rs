use crate::error::{CoreError, Result};
use base64::Engine;
use security_framework::passwords::{get_generic_password, set_generic_password};

/// Mật khẩu os_crypt trong Keychain. Chưa có thì tạo khi `create` là true: 16 byte ngẫu nhiên dạng base64,
/// như Chromium/Electron, để bản Electron 1.x cũng đọc được.
pub fn keychain_password(service: &str, account: &str, create: bool) -> Result<Vec<u8>> {
    match get_generic_password(service, account) {
        Ok(pw) => Ok(pw),
        Err(e) if e.code() == -25300 /* errSecItemNotFound */ && create => {
            let bytes: [u8; 16] = rand::random();
            let pw = base64::engine::general_purpose::STANDARD.encode(bytes).into_bytes();
            set_generic_password(service, account, &pw).map_err(|e| CoreError::Internal(format!("không ghi được Keychain ({})", e.code())))?;
            Ok(pw)
        }
        Err(e) if e.code() == -25300 => Err(CoreError::user("Chưa có khoá mã hoá trong Keychain")),
        Err(e) => Err(CoreError::Internal(format!("không đọc được Keychain ({})", e.code()))),
    }
}
