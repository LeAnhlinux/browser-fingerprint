//! Đọc và kiểm đầu vào JSON như core.ts. Vắng trường (undefined) khác với null.
use super::BAD_ARGS;
use crate::error::{CoreError, Result};
use crate::locale::canonical_timezone;
use crate::store::{NewProfile, ProfilePatch};
use crate::types::Platform;
use serde_json::{Map, Value};

pub(crate) const MAX_NAME: usize = 200;
const MAX_NOTES: usize = 5000;

pub(crate) fn user(m: impl Into<String>) -> CoreError {
    CoreError::user(m)
}
/// Độ dài theo đơn vị UTF-16, như `.length` của JS.
pub(crate) fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}
pub(crate) fn has_control(s: &str) -> bool {
    s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
}
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}
/// Number.isInteger: nhận cả 3.0.
pub(crate) fn as_int(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    let f = v.as_f64()?;
    (f.fract() == 0.0 && f.abs() < 9.0e15).then_some(f as i64)
}
/// Truthiness của JS.
#[allow(dead_code)] // dùng ở Task 6-11
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}
pub(crate) fn object(v: &Value) -> Result<&Map<String, Value>> {
    v.as_object().ok_or_else(|| user(BAD_ARGS))
}

/// refValue: vắng → None; null hoặc "" → Some(None); chuỗi → Some(Some); kiểu khác → lỗi, không bao giờ ép thành null.
pub(crate) fn ref_value(v: Option<&Value>) -> Result<Option<Option<String>>> {
    match v {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some((!s.is_empty()).then(|| s.clone()))),
        Some(_) => Err(user(BAD_ARGS)),
    }
}

pub(crate) fn clean_name(v: Option<&Value>) -> Result<String> {
    let n = js_trim(v.and_then(Value::as_str).unwrap_or(""));
    if n.is_empty() {
        return Err(user("Tên hồ sơ không được để trống"));
    }
    if js_len(n) > MAX_NAME {
        return Err(user(format!("Tên hồ sơ tối đa {MAX_NAME} ký tự")));
    }
    if has_control(n) {
        return Err(user("Tên hồ sơ chứa ký tự không hợp lệ"));
    }
    Ok(n.to_string())
}

/// ^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$
fn lang_tag(s: &str) -> bool {
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or("");
    (2..=3).contains(&first.len())
        && first.bytes().all(|c| c.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_alphanumeric()))
}

pub(crate) fn check_lang(v: &Value) -> Result<String> {
    match v.as_str() {
        Some(s) if js_len(s) <= 35 && lang_tag(s) => Ok(s.to_string()),
        _ => Err(user("Ngôn ngữ không hợp lệ")),
    }
}

pub(crate) fn check_accept_lang(v: &Value) -> Result<String> {
    let tags: Vec<&str> = v.as_str().map(|s| s.split(',').map(js_trim).collect()).unwrap_or_default();
    if tags.is_empty() || tags.len() > 10 || !tags.iter().all(|t| js_len(t) <= 35 && lang_tag(t)) {
        return Err(user("Accept-Language không hợp lệ"));
    }
    Ok(tags.join(","))
}

/// ^\d{1,3}(\.\d{1,5}){0,3}$
fn platform_version_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() <= 4
        && parts.iter().enumerate().all(|(i, p)| {
            let max = if i == 0 { 3 } else { 5 };
            (1..=max).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit())
        })
}

/// ^[A-Za-z][A-Za-z0-9 ]{0,29}$
fn brand_ok(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=30).contains(&b.len()) && b[0].is_ascii_alphabetic() && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b' ')
}

/// Các trường hồ sơ đã kiểm. `None`: vắng. Với trường cho phép null: `Some(None)` là null.
#[derive(Debug, Default, Clone)]
pub(crate) struct ProfileFields {
    pub name: Option<Value>,
    pub group_id: Option<Option<String>>,
    pub proxy_id: Option<Option<String>>,
    pub timezone: Option<String>,
    pub lang: Option<String>,
    pub accept_lang: Option<String>,
    pub platform: Option<Platform>,
    pub platform_version: Option<Option<String>>,
    pub brand: Option<String>,
    pub hardware_concurrency: Option<Option<i64>>,
    pub screen_width: Option<Option<i64>>,
    pub screen_height: Option<Option<i64>>,
    pub screen_scale: Option<Option<f64>>,
    pub notes: Option<String>,
}

/// Theo đúng thứ tự kiểm của Node: normalizeRefs → normalizeLocaleFields → normalizeProfileFields. Tên kiểm sau, ở nơi gọi.
pub(crate) fn profile_fields(o: &Map<String, Value>) -> Result<ProfileFields> {
    let g = |k: &str| o.get(k);
    let mut f = ProfileFields { proxy_id: ref_value(g("proxyId"))?, group_id: ref_value(g("groupId"))?, ..Default::default() };
    if let Some(v) = g("timezone") {
        f.timezone = Some(v.as_str().and_then(canonical_timezone).ok_or_else(|| user("Múi giờ không hợp lệ"))?);
    }
    if let Some(v) = g("lang") {
        f.lang = Some(check_lang(v)?);
    }
    if let Some(v) = g("acceptLang") {
        f.accept_lang = Some(check_accept_lang(v)?);
    }
    let (sw, sh) = (g("screenWidth"), g("screenHeight"));
    if sw.is_none() != sh.is_none() || sw.is_some_and(Value::is_null) != sh.is_some_and(Value::is_null) {
        return Err(user("Cần nhập cả chiều rộng và chiều cao màn hình"));
    }
    if let (Some(w), Some(h)) = (sw, sh) {
        if w.is_null() {
            (f.screen_width, f.screen_height) = (Some(None), Some(None));
        } else {
            let dim = |v: &Value, min: i64, max: i64| as_int(v).filter(|n| (min..=max).contains(n));
            match (dim(w, 320, 7680), dim(h, 240, 4320)) {
                (Some(a), Some(b)) => (f.screen_width, f.screen_height) = (Some(Some(a)), Some(Some(b))),
                _ => return Err(user("Màn hình phải rộng 320–7680 và cao 240–4320 điểm")),
            }
        }
    }
    if let Some(v) = g("screenScale") {
        f.screen_scale = Some(if v.is_null() {
            None
        } else {
            let s = v.as_f64().filter(|s| (0.5..=4.0).contains(s) && (s * 100.0).round() == s * 100.0);
            Some(s.ok_or_else(|| user("Tỉ lệ điểm ảnh phải từ 0.5 đến 4"))?)
        });
    }
    if let Some(v) = g("platform") {
        f.platform = Some(v.as_str().and_then(Platform::parse).ok_or_else(|| user("Hệ điều hành không hợp lệ"))?);
    }
    if let Some(v) = g("platformVersion") {
        f.platform_version = Some(match v {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::String(s) if platform_version_ok(s) => Some(s.clone()),
            _ => return Err(user("Phiên bản hệ điều hành không hợp lệ")),
        });
    }
    if let Some(v) = g("brand") {
        f.brand = Some(v.as_str().filter(|s| brand_ok(s)).map(String::from).ok_or_else(|| user("Tên trình duyệt không hợp lệ"))?);
    }
    if let Some(v) = g("hardwareConcurrency") {
        f.hardware_concurrency = Some(if v.is_null() {
            None
        } else {
            Some(as_int(v).filter(|n| (1..=128).contains(n)).ok_or_else(|| user("Số nhân CPU phải là số nguyên từ 1 đến 128"))?)
        });
    }
    if let Some(v) = g("notes") {
        let s = v.as_str().ok_or_else(|| user("Ghi chú không hợp lệ"))?;
        if js_len(s) > MAX_NOTES {
            return Err(user(format!("Ghi chú tối đa {MAX_NOTES} ký tự")));
        }
        f.notes = Some(s.to_string());
    }
    f.name = g("name").cloned();
    Ok(f)
}

impl ProfileFields {
    pub(crate) fn into_new(self, name: String) -> NewProfile {
        NewProfile {
            name,
            group_id: self.group_id.flatten(),
            notes: self.notes,
            platform: self.platform,
            platform_version: self.platform_version.flatten(),
            brand: self.brand,
            hardware_concurrency: self.hardware_concurrency.flatten(),
            screen_width: self.screen_width.flatten(),
            screen_height: self.screen_height.flatten(),
            screen_scale: self.screen_scale.flatten(),
            lang: self.lang,
            accept_lang: self.accept_lang,
            timezone: self.timezone,
            proxy_id: self.proxy_id.flatten(),
        }
    }

    pub(crate) fn into_patch(self, name: Option<String>) -> ProfilePatch {
        ProfilePatch {
            name,
            group_id: self.group_id,
            notes: self.notes,
            platform: self.platform,
            platform_version: self.platform_version,
            brand: self.brand,
            hardware_concurrency: self.hardware_concurrency,
            screen_width: self.screen_width,
            screen_height: self.screen_height,
            screen_scale: self.screen_scale,
            lang: self.lang,
            accept_lang: self.accept_lang,
            timezone: self.timezone,
            proxy_id: self.proxy_id,
        }
    }
}
