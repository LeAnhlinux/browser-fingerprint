//! Dịch từ packages/core/src/cookie-parse.ts.
use crate::error::{CoreError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub const MAX_COOKIES: usize = 10_000;
fn too_many() -> CoreError {
    CoreError::user(format!("Quá nhiều cookie (tối đa {MAX_COOKIES})"))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieParam {
    pub name: String,
    pub value: String,
    /// Có dấu chấm đầu: áp dụng cho cả tên miền con. Không có: chỉ đúng host đó.
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
    /// Giây kể từ epoch. None: cookie phiên.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CookieFormat {
    Json,
    Netscape,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CookieRowError {
    pub index: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CookieParseResult {
    pub format: CookieFormat,
    pub cookies: Vec<CookieParam>,
    pub errors: Vec<CookieRowError>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// Giữ nguyên số mà nhân trả để JSON xuất ra giống bản Node.
    #[serde(default)]
    pub expires: Value,
    #[serde(default)]
    pub http_only: bool,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub same_site: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedCookie {
    pub domain: String,
    pub name: String,
    pub value: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: &'static str,
    pub host_only: bool,
    pub session: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiration_date: Option<Value>,
}

/// Lỗi của riêng một cookie: thành một dòng trong `errors`.
struct Reject(&'static str);

struct RawCookie {
    name: Value,
    value: Value,
    domain: Value,
    path: Value,
    secure: bool,
    http_only: bool,
    same_site: Value,
    expires: Value,
    host_only: Option<bool>,
    session: bool,
}

pub fn cookie_key(name: &str, domain: &str, path: &str) -> String {
    format!("{name}\n{domain}\n{path}")
}

fn is_control(c: char) -> bool {
    c <= '\u{1f}' || c == '\u{7f}'
}
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}
/// Giống \s của JS ở mức cần dùng: khoảng trắng Unicode và BOM.
fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}
fn host_ok(h: &str) -> bool {
    // ^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$
    let b = h.as_bytes();
    let edge = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !b.is_empty() && edge(b[0]) && edge(b[b.len() - 1]) && b.iter().all(|&c| edge(c) || c == b'.' || c == b'_' || c == b'-')
}
fn ipv4_like(h: &str) -> bool {
    // ^\d{1,3}(\.\d{1,3}){3}$
    let parts: Vec<&str> = h.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit()))
}

fn same_site_of(v: &Value) -> Option<String> {
    let s = v.as_str().map(str::to_lowercase).unwrap_or_default();
    match s.as_str() {
        "strict" => Some("Strict".into()),
        "lax" => Some("Lax".into()),
        "none" | "no_restriction" => Some("None".into()),
        _ => None,
    }
}

fn expires_of(raw: &RawCookie, now_sec: f64) -> std::result::Result<Option<i64>, Reject> {
    if raw.session || matches!(&raw.expires, Value::Null) || raw.expires.as_str() == Some("") {
        return Ok(None);
    }
    let bad = Reject("Hạn cookie không hợp lệ");
    let mut e = match &raw.expires {
        // Number("  ") của JS là 0.
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse::<f64>().map_err(|_| bad)? }
        }
        Value::Number(n) => n.as_f64().ok_or(Reject("Hạn cookie không hợp lệ"))?,
        _ => return Err(Reject("Hạn cookie không hợp lệ")),
    };
    if !e.is_finite() {
        return Err(Reject("Hạn cookie không hợp lệ"));
    }
    if e > 1e11 {
        e /= 1000.0; // một số công cụ ghi mili giây
    }
    if e <= 0.0 {
        return Ok(None);
    }
    if e <= now_sec {
        return Err(Reject("Cookie đã hết hạn"));
    }
    Ok(Some(e.floor() as i64))
}

fn build(raw: RawCookie, now_sec: f64) -> std::result::Result<CookieParam, Reject> {
    let name = match &raw.name {
        Value::String(s) if !s.is_empty() && !s.chars().any(is_control) && !s.chars().any(|c| c == ';' || c == '=' || is_js_space(c)) => s.clone(),
        _ => return Err(Reject("Tên cookie không hợp lệ")),
    };
    let value = match &raw.value {
        Value::Number(n) => n.to_string(),
        Value::String(s) if !s.chars().any(is_control) && !s.contains(';') => s.clone(),
        _ => return Err(Reject("Giá trị cookie không hợp lệ")),
    };
    if js_len(&name) + js_len(&value) > 4096 {
        return Err(Reject("Cookie quá dài (tối đa 4096 ký tự)"));
    }
    let Value::String(domain) = &raw.domain else { return Err(Reject("Tên miền không hợp lệ")) };
    let lowered = domain.trim_matches(is_js_space).to_lowercase();
    let host = lowered.strip_prefix('.').unwrap_or(&lowered).to_string();
    if host.len() > 253 || !host_ok(&host) {
        return Err(Reject("Tên miền không hợp lệ"));
    }
    let host_only = ipv4_like(&host) || raw.host_only.unwrap_or(!lowered.starts_with('.'));
    let path = match &raw.path {
        Value::Null => "/".to_string(),
        Value::String(s) if s.is_empty() => "/".to_string(),
        Value::String(s) if s.starts_with('/') && js_len(s) <= 1024 && !s.chars().any(is_control) && !s.contains(';') => s.clone(),
        _ => return Err(Reject("Đường dẫn cookie không hợp lệ")),
    };
    let prefix = name.to_lowercase();
    if prefix.starts_with("__secure-") && !raw.secure {
        return Err(Reject("Cookie __Secure- phải có cờ Secure"));
    }
    if prefix.starts_with("__host-") && (!raw.secure || path != "/" || !host_only) {
        return Err(Reject("Cookie __Host- phải có Secure, đường dẫn / và không áp dụng cho tên miền con"));
    }
    let expires = expires_of(&raw, now_sec)?;
    let mut same_site = same_site_of(&raw.same_site);
    // Nhân nhận SameSite=None thiếu Secure nhưng không lưu cookie; bỏ thuộc tính để cookie vẫn vào được.
    if same_site.as_deref() == Some("None") && !raw.secure {
        same_site = None;
    }
    Ok(CookieParam {
        name,
        value,
        domain: if host_only { host } else { format!(".{host}") },
        path,
        secure: raw.secure,
        http_only: raw.http_only,
        same_site,
        expires,
    })
}

type Maker = Box<dyn FnOnce() -> std::result::Result<RawCookie, Reject>>;

fn collect(format: CookieFormat, items: Vec<(usize, Maker)>, now_sec: f64) -> Result<CookieParseResult> {
    // Mục sau trùng khoá thắng và giữ vị trí của nó (như Map.delete rồi Map.set).
    let mut slots: Vec<Option<CookieParam>> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut errors = Vec::new();
    for (index, make) in items {
        match make().and_then(|raw| build(raw, now_sec)) {
            Ok(c) => {
                let key = cookie_key(&c.name, &c.domain, &c.path);
                if let Some(old) = by_key.insert(key, slots.len()) {
                    slots[old] = None;
                }
                slots.push(Some(c));
            }
            Err(Reject(reason)) => errors.push(CookieRowError { index, reason: reason.to_string() }),
        }
    }
    if by_key.len() > MAX_COOKIES {
        return Err(too_many());
    }
    Ok(CookieParseResult { format, cookies: slots.into_iter().flatten().collect(), errors })
}

fn parse_json(text: &str, now_sec: f64) -> Result<CookieParseResult> {
    let data: Value = serde_json::from_str(text).map_err(|_| CoreError::user("JSON cookie không hợp lệ"))?;
    let list = match data {
        Value::Array(a) => a,
        Value::Object(mut o) => match o.remove("cookies") {
            Some(Value::Array(a)) => a,
            _ => return Err(CoreError::user("JSON cookie phải là một mảng cookie")),
        },
        _ => return Err(CoreError::user("JSON cookie phải là một mảng cookie")),
    };
    if list.len() > MAX_COOKIES {
        return Err(too_many());
    }
    let items = list
        .into_iter()
        .enumerate()
        .map(|(i, item)| {
            let make: Maker = Box::new(move || {
                let Value::Object(o) = item else { return Err(Reject("Mục không phải là một cookie")) };
                let get = |o: &Map<String, Value>, k: &str| o.get(k).cloned().unwrap_or(Value::Null);
                // expirationDate ?? expires: null hoặc vắng thì lấy trường sau.
                let expires = match o.get("expirationDate") {
                    Some(v) if !v.is_null() => v.clone(),
                    _ => get(&o, "expires"),
                };
                Ok(RawCookie {
                    name: get(&o, "name"),
                    value: get(&o, "value"),
                    domain: get(&o, "domain"),
                    path: get(&o, "path"),
                    secure: o.get("secure") == Some(&Value::Bool(true)),
                    http_only: o.get("httpOnly") == Some(&Value::Bool(true)),
                    same_site: get(&o, "sameSite"),
                    expires,
                    host_only: o.get("hostOnly").and_then(Value::as_bool),
                    session: o.get("session") == Some(&Value::Bool(true)),
                })
            });
            (i + 1, make)
        })
        .collect();
    collect(CookieFormat::Json, items, now_sec)
}

fn parse_netscape(text: &str, now_sec: f64) -> Result<CookieParseResult> {
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if lines.len() > MAX_COOKIES * 2 {
        return Err(too_many());
    }
    let mut items: Vec<(usize, Maker)> = Vec::new();
    for (i, raw_line) in lines.iter().enumerate() {
        let (line, http_only) = match raw_line.strip_prefix("#HttpOnly_") {
            Some(rest) => (rest.to_string(), true),
            None if raw_line.trim_matches(is_js_space).is_empty() || raw_line.starts_with('#') => continue,
            None => (raw_line.to_string(), false),
        };
        let make: Maker = Box::new(move || {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 7 {
                return Err(Reject("Sai định dạng: cần 7 cột cách nhau bằng tab"));
            }
            let domain = f[0].trim_matches(is_js_space).to_string();
            let subdomains = f[1].trim_matches(is_js_space).to_uppercase() == "TRUE" || domain.starts_with('.');
            Ok(RawCookie {
                name: Value::String(f[5].into()),
                value: Value::String(f[6].into()),
                secure: f[3].trim_matches(is_js_space).to_uppercase() == "TRUE",
                path: Value::String(f[2].into()),
                expires: Value::String(f[4].trim_matches(is_js_space).into()),
                domain: Value::String(domain),
                http_only,
                same_site: Value::Null,
                host_only: Some(!subdomains),
                session: false,
            })
        });
        items.push((i + 1, make));
    }
    collect(CookieFormat::Netscape, items, now_sec)
}

pub fn parse_cookies(text: &str, now_sec: f64) -> Result<CookieParseResult> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let trimmed = body.trim_matches(is_js_space);
    if trimmed.is_empty() {
        return Err(CoreError::user("Chưa có nội dung cookie"));
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        parse_json(trimmed, now_sec)
    } else {
        parse_netscape(body, now_sec)
    }
}

pub fn to_export_cookies(cookies: &[CdpCookie]) -> Vec<ExportedCookie> {
    cookies
        .iter()
        .map(|c| {
            let same_site = match c.same_site.as_deref().map(str::to_lowercase).as_deref() {
                Some("none") => "no_restriction",
                Some("lax") => "lax",
                Some("strict") => "strict",
                _ => "unspecified",
            };
            ExportedCookie {
                domain: c.domain.clone(),
                name: c.name.clone(),
                value: c.value.clone(),
                path: c.path.clone(),
                secure: c.secure,
                http_only: c.http_only,
                same_site,
                host_only: !c.domain.starts_with('.'),
                session: c.session,
                expiration_date: (!c.session).then(|| c.expires.clone()),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const NOW: f64 = 1_800_000_000.0;
    const FUTURE: i64 = 1_800_000_000 + 86_400;

    fn err_of<T: std::fmt::Debug>(r: Result<T>) -> String {
        r.unwrap_err().to_string()
    }

    // 'đọc mảng kiểu extension cookie và chuẩn hoá tên miền'
    #[test]
    fn json_extension_array_normalizes_domain() {
        let text = json!([
            { "domain": ".Example.com", "name": "sid", "value": "abc", "path": "/", "secure": true, "httpOnly": true,
              "sameSite": "no_restriction", "expirationDate": FUTURE as f64 + 0.5, "hostOnly": false },
            { "domain": "www.example.com", "name": "pref", "value": "x y", "hostOnly": true, "session": true }
        ]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.format, CookieFormat::Json);
        assert!(r.errors.is_empty());
        assert_eq!(serde_json::to_value(&r.cookies).unwrap(), json!([
            { "name": "sid", "value": "abc", "domain": ".example.com", "path": "/", "secure": true, "httpOnly": true, "sameSite": "None", "expires": FUTURE },
            { "name": "pref", "value": "x y", "domain": "www.example.com", "path": "/", "secure": false, "httpOnly": false }
        ]));
    }

    // 'nhận đối tượng có trường cookies, trường expires, và hạn tính bằng mili giây'
    #[test]
    fn json_object_with_cookies_field_and_millis() {
        let text = json!({ "cookies": [{ "domain": ".a.com", "name": "n", "value": 1, "expires": FUTURE * 1000, "sameSite": "Lax" }] }).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(serde_json::to_value(&r.cookies).unwrap(), json!([
            { "name": "n", "value": "1", "domain": ".a.com", "path": "/", "secure": false, "httpOnly": false, "sameSite": "Lax", "expires": FUTURE }
        ]));
    }

    // 'không có hostOnly thì suy từ dấu chấm đầu; địa chỉ IP luôn là host-only'
    #[test]
    fn host_only_inferred_and_ip_is_host_only() {
        let text = json!([
            { "domain": "a.com", "name": "h", "value": "1", "expirationDate": FUTURE },
            { "domain": ".a.com", "name": "d", "value": "1", "expirationDate": FUTURE },
            { "domain": ".10.0.0.1", "name": "ip", "value": "1", "hostOnly": false, "expirationDate": FUTURE }
        ]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.cookies.iter().map(|c| c.domain.as_str()).collect::<Vec<_>>(), vec!["a.com", ".a.com", "10.0.0.1"]);
    }

    // 'hạn bằng 0, âm hoặc thiếu là cookie phiên; session = true thắng hạn'
    #[test]
    fn zero_negative_missing_expiry_is_session() {
        let text = json!([
            { "domain": ".a.com", "name": "a", "value": "1", "expirationDate": 0 },
            { "domain": ".a.com", "name": "b", "value": "1", "expires": -1 },
            { "domain": ".a.com", "name": "c", "value": "1" },
            { "domain": ".a.com", "name": "d", "value": "1", "expirationDate": FUTURE, "session": true }
        ]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert!(r.errors.is_empty());
        assert_eq!(r.cookies.len(), 4);
        assert!(r.cookies.iter().all(|c| c.expires.is_none()));
    }

    // 'SameSite=None không có Secure thì bỏ SameSite để cookie không bị rơi im lặng'
    #[test]
    fn samesite_none_without_secure_dropped() {
        let text = json!([{ "domain": ".a.com", "name": "a", "value": "1", "sameSite": "None", "secure": false, "expirationDate": FUTURE }]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.cookies[0].same_site, None);
    }

    // 'báo lỗi theo số thứ tự mục, không lộ giá trị cookie'
    #[test]
    fn errors_by_index_without_leaking_values() {
        let secret = "GIA-TRI-BI-MAT";
        let text = json!([
            { "domain": ".a.com", "name": "ok", "value": "1", "expirationDate": FUTURE },
            { "domain": ".a.com", "name": "old", "value": secret, "expirationDate": NOW as i64 - 10 },
            { "domain": "bad domain", "name": "x", "value": secret },
            { "domain": ".a.com", "name": "", "value": secret },
            { "domain": ".a.com", "name": "v", "value": format!("{secret};x") },
            { "domain": ".a.com", "name": "p", "value": secret, "path": "khong-co-gach" },
            { "domain": ".a.com", "name": "__Secure-s", "value": secret, "secure": false },
            { "domain": ".a.com", "name": "__Host-h", "value": secret, "secure": true, "path": "/" },
            "không phải đối tượng",
            { "domain": ".a.com", "name": "e", "value": secret, "expirationDate": "abc" }
        ]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.cookies.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["ok"]);
        assert_eq!(r.errors.iter().map(|e| e.index).collect::<Vec<_>>(), vec![2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(r.errors[0].reason, "Cookie đã hết hạn");
        assert_eq!(r.errors[1].reason, "Tên miền không hợp lệ");
        assert!(!serde_json::to_string(&r.errors).unwrap().contains(secret));
    }

    // 'cookie __Host- hợp lệ được nhận'
    #[test]
    fn valid_host_prefix_cookie_accepted() {
        let text = json!([{ "domain": "a.com", "name": "__Host-h", "value": "1", "secure": true, "path": "/", "expirationDate": FUTURE }]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert!(r.errors.is_empty());
        assert_eq!(r.cookies[0].domain, "a.com");
    }

    // 'cookie trùng tên, tên miền, đường dẫn: mục sau thắng'
    #[test]
    fn duplicate_key_last_wins() {
        let text = json!([
            { "domain": ".a.com", "name": "k", "value": "cũ", "expirationDate": FUTURE },
            { "domain": ".a.com", "name": "k", "value": "mới", "expirationDate": FUTURE }
        ]).to_string();
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.cookies.len(), 1);
        assert_eq!(r.cookies[0].value, "mới");
    }

    // 'ném lỗi khi JSON hỏng, không phải mảng, rỗng hoặc quá nhiều cookie'
    #[test]
    fn errors_for_broken_json_non_array_empty_too_many() {
        assert_eq!(err_of(parse_cookies("[{", NOW)), "JSON cookie không hợp lệ");
        assert_eq!(err_of(parse_cookies("{\"a\":1}", NOW)), "JSON cookie phải là một mảng cookie");
        assert_eq!(err_of(parse_cookies("   ", NOW)), "Chưa có nội dung cookie");
        let many: Vec<Value> = (0..10_001).map(|i| json!({ "domain": ".a.com", "name": format!("n{i}"), "value": "1" })).collect();
        assert_eq!(err_of(parse_cookies(&Value::Array(many).to_string(), NOW)), "Quá nhiều cookie (tối đa 10000)");
    }

    // 'bỏ BOM ở đầu nội dung'
    #[test]
    fn strips_leading_bom() {
        let r = parse_cookies("\u{feff}[{\"domain\":\".a.com\",\"name\":\"a\",\"value\":\"1\"}]", NOW).unwrap();
        assert_eq!(r.cookies.len(), 1);
    }

    // 'đọc 7 cột cách nhau bằng tab, kể cả dòng #HttpOnly_ và giá trị rỗng'
    #[test]
    fn netscape_seven_columns_httponly_and_empty_value() {
        let text = [
            "# Netscape HTTP Cookie File".to_string(),
            String::new(),
            format!(".example.com\tTRUE\t/\tTRUE\t{FUTURE}\tsid\tabc"),
            format!("#HttpOnly_www.example.com\tFALSE\t/app\tFALSE\t{FUTURE}\ttok\txyz"),
            "example.org\tFALSE\t/\tFALSE\t0\tsess\t".to_string(),
        ].join("\n");
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.format, CookieFormat::Netscape);
        assert!(r.errors.is_empty());
        assert_eq!(serde_json::to_value(&r.cookies).unwrap(), json!([
            { "name": "sid", "value": "abc", "domain": ".example.com", "path": "/", "secure": true, "httpOnly": false, "expires": FUTURE },
            { "name": "tok", "value": "xyz", "domain": "www.example.com", "path": "/app", "secure": false, "httpOnly": true, "expires": FUTURE },
            { "name": "sess", "value": "", "domain": "example.org", "path": "/", "secure": false, "httpOnly": false }
        ]));
    }

    // 'cờ tên miền con TRUE thì thêm dấu chấm đầu; nhận xuống dòng kiểu Windows'
    #[test]
    fn netscape_subdomain_flag_and_crlf() {
        let r = parse_cookies(&format!("a.com\tTRUE\t/\tFALSE\t{FUTURE}\tn\tv\r\n"), NOW).unwrap();
        assert_eq!(r.cookies[0].domain, ".a.com");
        assert_eq!(r.cookies[0].value, "v");
    }

    // 'báo lỗi theo số dòng'
    #[test]
    fn netscape_errors_by_line_number() {
        let text = [
            format!(".a.com\tTRUE\t/\tFALSE\t{FUTURE}\tok\t1"),
            "dòng này không đủ cột".to_string(),
            format!(".a.com\tTRUE\t/\tFALSE\t{}\told\t1", NOW as i64 - 5),
        ].join("\n");
        let r = parse_cookies(&text, NOW).unwrap();
        assert_eq!(r.cookies.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["ok"]);
        assert_eq!(
            r.errors,
            vec![
                CookieRowError { index: 2, reason: "Sai định dạng: cần 7 cột cách nhau bằng tab".into() },
                CookieRowError { index: 3, reason: "Cookie đã hết hạn".into() },
            ]
        );
    }

    fn stored() -> Vec<CdpCookie> {
        serde_json::from_value(json!([
            { "name": "sid", "value": "abc", "domain": ".example.com", "path": "/", "expires": FUTURE as f64 + 0.25, "httpOnly": true, "secure": true, "session": false, "sameSite": "None" },
            { "name": "pref", "value": "1", "domain": "www.example.com", "path": "/", "expires": -1, "httpOnly": false, "secure": false, "session": true }
        ])).unwrap()
    }

    // 'xuất theo kiểu extension cookie'
    #[test]
    fn export_extension_style() {
        let out = serde_json::to_value(to_export_cookies(&stored())).unwrap();
        assert_eq!(out, json!([
            { "domain": ".example.com", "name": "sid", "value": "abc", "path": "/", "secure": true, "httpOnly": true, "sameSite": "no_restriction", "hostOnly": false, "session": false, "expirationDate": FUTURE as f64 + 0.25 },
            { "domain": "www.example.com", "name": "pref", "value": "1", "path": "/", "secure": false, "httpOnly": false, "sameSite": "unspecified", "hostOnly": true, "session": true }
        ]));
        // field order matches Node
        let s = serde_json::to_string(&to_export_cookies(&stored())[0]).unwrap();
        assert!(s.starts_with("{\"domain\":\".example.com\",\"name\":\"sid\",\"value\":\"abc\",\"path\":\"/\",\"secure\":true,\"httpOnly\":true,\"sameSite\":\"no_restriction\",\"hostOnly\":false,\"session\":false,\"expirationDate\":"));
    }

    // 'xuất rồi nhập lại cho đúng cookie ban đầu'
    #[test]
    fn export_then_import_roundtrip() {
        let st = stored();
        let text = serde_json::to_string(&to_export_cookies(&st)).unwrap();
        let r = parse_cookies(&text, NOW).unwrap();
        assert!(r.errors.is_empty());
        let keys: Vec<String> = r.cookies.iter().map(|c| cookie_key(&c.name, &c.domain, &c.path)).collect();
        let want: Vec<String> = st.iter().map(|c| cookie_key(&c.name, &c.domain, &c.path)).collect();
        assert_eq!(keys, want);
        assert_eq!(r.cookies[0].same_site.as_deref(), Some("None"));
        assert!(r.cookies[0].secure && r.cookies[0].http_only);
        assert_eq!(r.cookies[0].expires, Some(FUTURE));
        assert_eq!(r.cookies[1].expires, None);
    }
}
