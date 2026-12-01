use crate::error::{CoreError, Result};
use base64::Engine;
use std::path::Path;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};

fn dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>> {
    let mut inp = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: các con trỏ hợp lệ trong suốt lời gọi; bộ nhớ đầu ra được giải phóng bằng LocalFree.
    let ok = unsafe {
        if protect {
            CryptProtectData(&mut inp, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out)
        } else {
            CryptUnprotectData(&mut inp, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out)
        }
    };
    if ok == 0 {
        return Err(CoreError::Internal("DPAPI thất bại".into()));
    }
    // SAFETY: out.pbData trỏ tới out.cbData byte do Windows cấp.
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Ok(v)
}

/// Khoá AES-256 trong Local State → os_crypt.encrypted_key ("DPAPI" + blob, base64).
/// Chưa có thì tạo khi `create` là true, giữ nguyên các mục khác trong Local State.
pub fn local_state_key(data_dir: &Path, create: bool) -> Result<[u8; 32]> {
    let path = data_dir.join("Local State");
    let state = super::read_local_state(&path)?;
    if let Some(enc) = state.pointer("/os_crypt/encrypted_key").and_then(|v| v.as_str()) {
        let raw = base64::engine::general_purpose::STANDARD.decode(enc).map_err(|_| CoreError::Internal("khoá hỏng".into()))?;
        let blob = raw.strip_prefix(b"DPAPI").ok_or_else(|| CoreError::Internal("khoá hỏng".into()))?;
        let key = dpapi(blob, false)?;
        return key.try_into().map_err(|_| CoreError::Internal("khoá sai độ dài".into()));
    }
    if !create {
        return Err(CoreError::user("Chưa có khoá mã hoá trong Local State"));
    }
    let key: [u8; 32] = rand::random();
    let mut stored = b"DPAPI".to_vec();
    stored.extend(dpapi(&key, true)?);
    let merged = super::merge_encrypted_key(state, &stored)?;
    super::write_atomic(&path, &serde_json::to_vec(&merged)?)?;
    Ok(key)
}
