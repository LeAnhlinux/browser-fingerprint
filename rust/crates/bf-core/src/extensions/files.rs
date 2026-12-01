//! Dịch từ packages/core/src/extension-files.ts.
use super::crx::parse_crx;
use crate::error::{CoreError, Result};
use base64::Engine;
use serde_json::{Map, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionMeta {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy)]
pub struct ExtensionLimits {
    pub max_archive_bytes: u64,
    pub max_total_bytes: u64,
    pub max_files: usize,
}

pub const DEFAULT_EXTENSION_LIMITS: ExtensionLimits =
    ExtensionLimits { max_archive_bytes: 200 * 1024 * 1024, max_total_bytes: 500 * 1024 * 1024, max_files: 20_000 };

const TOO_BIG: &str = "Extension quá lớn";
const UNSAFE: &str = "File nén chứa đường dẫn không an toàn";
const BAD_ARCHIVE: &str = "File không phải .crx hoặc .zip hợp lệ";
const NOT_FOUND: &str = "Không tìm thấy file hoặc thư mục extension";
// _metadata: nhân từ chối nạp extension đã giải nén có thư mục này. .git: không thuộc extension.
const SKIP_AT_ROOT: [&str; 3] = ["_metadata", ".git", "__MACOSX"];

fn user(m: &str) -> CoreError {
    CoreError::user(m)
}
fn io(e: std::io::Error) -> CoreError {
    CoreError::Internal(e.to_string())
}

/// Tách tên mục trong zip thành các đoạn an toàn; None nếu có thể thoát khỏi thư mục đích.
fn safe_segments(name: &str) -> Option<Vec<String>> {
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') || name.contains('\0') {
        return None;
    }
    let parts: Vec<String> = normalized.split('/').filter(|s| !s.is_empty() && *s != ".").map(String::from).collect();
    if parts.is_empty() || parts.iter().any(|s| s == ".." || s.contains(':')) {
        return None;
    }
    Some(parts)
}

fn extract_zip(zip: &[u8], dest: &Path, limits: &ExtensionLimits) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|_| user(BAD_ARCHIVE))?;
    let (mut count, mut total) = (0usize, 0u64);
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|_| user(BAD_ARCHIVE))?;
        let name = f.name().to_string();
        if name.ends_with('/') {
            continue;
        }
        count += 1;
        total = total.saturating_add(f.size());
        if count > limits.max_files || total > limits.max_total_bytes {
            return Err(user(TOO_BIG));
        }
        let size = f.size();
        let mut data = Vec::with_capacity(size.min(1 << 20) as usize);
        // Đọc tới cuối mục để zip kiểm CRC; không tin kích thước khai báo.
        (&mut f).take(size + 1).read_to_end(&mut data).map_err(|_| user(BAD_ARCHIVE))?;
        if data.len() as u64 > size {
            return Err(user(BAD_ARCHIVE));
        }
        // Tên trùng: mục sau thắng, như object của fflate.
        files.retain(|(n, _)| *n != name);
        files.push((name, data));
    }
    let mut entries: Vec<(Vec<String>, Vec<u8>)> =
        files.into_iter().map(|(n, d)| safe_segments(&n).map(|s| (s, d)).ok_or_else(|| user(UNSAFE))).collect::<Result<_>>()?;
    entries.retain(|(s, _)| s[0] != "__MACOSX");
    // File zip tải từ GitHub thường bọc mọi thứ trong một thư mục gốc.
    let at_root = |list: &[(Vec<String>, Vec<u8>)]| list.iter().any(|(s, _)| s.len() == 1 && s[0] == "manifest.json");
    let first: std::collections::HashSet<&String> = entries.iter().map(|(s, _)| &s[0]).collect();
    if !at_root(&entries) && first.len() == 1 {
        let inner: Vec<(Vec<String>, Vec<u8>)> =
            entries.iter().filter(|(s, _)| s.len() > 1).map(|(s, d)| (s[1..].to_vec(), d.clone())).collect();
        if at_root(&inner) {
            entries = inner;
        }
    }
    let root = std::path::absolute(dest).map_err(io)?;
    for (segs, data) in entries {
        if SKIP_AT_ROOT.contains(&segs[0].as_str()) {
            continue;
        }
        let target: PathBuf = segs.iter().fold(root.clone(), |p, s| p.join(s));
        if !target.starts_with(&root) || target == root {
            return Err(user(UNSAFE));
        }
        fs::create_dir_all(target.parent().unwrap_or(&root)).map_err(io)?;
        fs::write(&target, data).map_err(io)?;
    }
    Ok(())
}

struct CopyState {
    count: usize,
    total: u64,
}

fn copy_dir(src: &Path, dest: &Path, limits: &ExtensionLimits, st: &mut CopyState, top: bool) -> Result<()> {
    fs::create_dir_all(dest).map_err(io)?;
    for entry in fs::read_dir(src).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name();
        if top && SKIP_AT_ROOT.iter().any(|s| name == *s) {
            continue;
        }
        // file_type() không đi theo symlink: symlink và file đặc biệt bị bỏ qua.
        let ft = entry.file_type().map_err(io)?;
        let (from, to) = (entry.path(), dest.join(&name));
        if ft.is_dir() {
            copy_dir(&from, &to, limits, st, false)?;
        } else if ft.is_file() {
            st.count += 1;
            st.total += fs::symlink_metadata(&from).map_err(io)?.len();
            if st.count > limits.max_files || st.total > limits.max_total_bytes {
                return Err(user(TOO_BIG));
            }
            fs::copy(&from, &to).map_err(io)?;
        }
    }
    Ok(())
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

/// Bỏ ký tự điều khiển, cắt khoảng trắng hai đầu, giữ tối đa `max` ký tự.
fn clean(text: &str, max: usize) -> String {
    let no_ctrl: String = text.chars().filter(|&c| !(c <= '\u{1f}' || c == '\u{7f}')).collect();
    no_ctrl.trim().chars().take(max).collect()
}

fn localized_name(dest: &Path, manifest: &Map<String, Value>) -> String {
    let raw = manifest.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    let msg = raw.strip_prefix("__MSG_").and_then(|r| r.strip_suffix("__")).filter(|m| !m.is_empty());
    let locale = manifest.get("default_locale").and_then(Value::as_str);
    let (Some(msg), Some(locale)) = (msg, locale) else { return raw };
    if locale.is_empty() || !locale.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return raw;
    }
    let Ok(bytes) = fs::read(dest.join("_locales").join(locale).join("messages.json")) else { return raw };
    let Ok(Value::Object(messages)) = serde_json::from_str::<Value>(strip_bom(&String::from_utf8_lossy(&bytes))) else { return raw };
    let lower = msg.to_lowercase();
    let entry = messages.iter().find(|(k, _)| k.to_lowercase() == lower).map(|(_, v)| v);
    match entry.and_then(|e| e.get("message")).and_then(Value::as_str) {
        Some(m) if !m.trim().is_empty() => m.to_string(),
        _ => raw,
    }
}

fn read_meta(dest: &Path, public_key: Option<&[u8]>) -> Result<ExtensionMeta> {
    let path = dest.join("manifest.json");
    let bytes = fs::read(&path).map_err(|_| user("Không tìm thấy manifest.json trong extension"))?;
    let mut manifest = match serde_json::from_str::<Value>(strip_bom(&String::from_utf8_lossy(&bytes))) {
        Ok(Value::Object(m)) => m,
        _ => return Err(user("manifest.json không hợp lệ")),
    };
    let field_ok = |k: &str| manifest.get(k).and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
    if !field_ok("name") || !field_ok("version") {
        return Err(user("manifest.json thiếu tên hoặc phiên bản"));
    }
    // Giữ ID gốc của extension bằng khoá công khai lấy từ file .crx.
    if let Some(key) = public_key {
        if !manifest.get("key").is_some_and(Value::is_string) {
            manifest.insert("key".into(), Value::String(base64::engine::general_purpose::STANDARD.encode(key)));
            fs::write(&path, serde_json::to_string_pretty(&manifest)?).map_err(io)?;
        }
    }
    let name = clean(&localized_name(dest, &manifest), 200);
    Ok(ExtensionMeta {
        name: if name.is_empty() { "Extension".into() } else { name },
        version: clean(manifest["version"].as_str().unwrap_or_default(), 50),
    })
}

pub fn install_extension_files(source: &Path, dest: &Path, limits: &ExtensionLimits) -> Result<ExtensionMeta> {
    let info = fs::metadata(source).map_err(|_| user(NOT_FOUND))?;
    let mut public_key = None;
    if info.is_dir() {
        let (s, d) = (std::path::absolute(source).map_err(io)?, std::path::absolute(dest).map_err(io)?);
        if d.starts_with(&s) {
            return Err(user("Không thể thêm thư mục đang chứa dữ liệu của ứng dụng"));
        }
        copy_dir(source, dest, limits, &mut CopyState { count: 0, total: 0 }, true)?;
    } else if info.is_file() {
        if info.len() > limits.max_archive_bytes {
            return Err(user(TOO_BIG));
        }
        let buf = fs::read(source).map_err(io)?;
        let parts = parse_crx(&buf)?;
        public_key = parts.public_key.clone();
        fs::create_dir_all(dest).map_err(io)?;
        extract_zip(parts.zip, dest, limits)?;
    } else {
        return Err(user(NOT_FOUND));
    }
    read_meta(dest, public_key.as_deref())
}

fn read_manifest(dir: &Path) -> Result<Map<String, Value>> {
    let bytes = fs::read(dir.join("manifest.json")).map_err(io)?;
    match serde_json::from_str::<Value>(strip_bom(&String::from_utf8_lossy(&bytes))) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(user("manifest.json không hợp lệ")),
    }
}

fn key_of(m: &Map<String, Value>) -> Option<String> {
    m.get("key").and_then(Value::as_str).filter(|k| !k.is_empty()).map(String::from)
}

/// Khoá công khai trong manifest (quyết định ID), hoặc None khi ID tính theo đường dẫn thư mục.
pub fn read_manifest_key(dir: &Path) -> Result<Option<String>> {
    Ok(key_of(&read_manifest(dir)?))
}

/// Đặt hoặc bỏ khoá trong manifest để giữ đúng ID cũ khi thay file.
pub fn set_manifest_key(dir: &Path, key: Option<&str>) -> Result<()> {
    let mut m = read_manifest(dir)?;
    if key_of(&m).as_deref() == key {
        return Ok(());
    }
    match key {
        None => {
            m.shift_remove("key");
        }
        Some(k) => {
            m.insert("key".into(), Value::String(k.into()));
        }
    }
    fs::write(dir.join("manifest.json"), serde_json::to_string_pretty(&m)?).map_err(io)
}
