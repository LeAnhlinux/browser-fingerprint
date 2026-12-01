//! Proxy của Core (core.ts: createProxy … checkProxies).
use super::input::{as_int, js_len, object, user};
use super::Core;
use crate::error::Result;
use crate::proxy::check::{CheckOptions, RATE_LIMITED};
use crate::proxy::parse::{parse_proxy_list, ProxyParseError};
use crate::proxy::Upstream;
use crate::store::{NewProxyRow, ProxyCheckRecord, ProxyRowPatch, ProfileFilter};
use crate::types::{CheckStatus, Proxy, ProxyProtocol};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

const MAX_IMPORT_CHARS: usize = 1_000_000;
const MAX_IMPORT_LINES: usize = 5000;
const MAX_CHECK_IDS: usize = 1000;
const CHECK_CONCURRENCY: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyView {
    pub id: String,
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: i64,
    pub username: Option<String>,
    pub last_checked_at: Option<i64>,
    pub last_status: Option<CheckStatus>,
    pub last_ip: Option<String>,
    pub last_country: Option<String>,
    pub last_timezone: Option<String>,
    pub last_error: Option<String>,
    pub has_password: bool,
}

impl From<Proxy> for ProxyView {
    fn from(x: Proxy) -> Self {
        ProxyView {
            has_password: x.password_encrypted.is_some(),
            id: x.id,
            protocol: x.protocol,
            host: x.host,
            port: x.port,
            username: x.username,
            last_checked_at: x.last_checked_at,
            last_status: x.last_status,
            last_ip: x.last_ip,
            last_country: x.last_country,
            last_timezone: x.last_timezone,
            last_error: x.last_error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProxyImportResult {
    pub created: Vec<ProxyView>,
    pub skipped: usize,
    pub errors: Vec<ProxyParseError>,
}

fn check_protocol(v: Option<&Value>) -> Result<ProxyProtocol> {
    v.and_then(Value::as_str).and_then(ProxyProtocol::parse).ok_or_else(|| user("Giao thức proxy không hợp lệ"))
}

/// Tên miền (chữ, số, '.', '-', '_'), IPv4, hoặc IPv6 không ngoặc vuông (hex, ':' và '.', ít nhất hai dấu ':').
fn normalize_host(v: Option<&Value>) -> Result<String> {
    let h = super::input::js_trim(v.and_then(Value::as_str).unwrap_or(""));
    let b = h.as_bytes();
    let ok = if h.contains(':') {
        b.iter().all(|c| c.is_ascii_hexdigit() || *c == b':' || *c == b'.') && h.split(':').count() >= 3
    } else {
        let edge = |c: u8| c.is_ascii_alphanumeric();
        !b.is_empty() && edge(b[0]) && edge(b[b.len() - 1]) && b.iter().all(|&c| edge(c) || c == b'.' || c == b'_' || c == b'-')
    };
    if !ok {
        return Err(user("Máy chủ proxy không hợp lệ"));
    }
    Ok(h.to_string())
}

fn check_port(v: Option<&Value>) -> Result<i64> {
    v.and_then(as_int).filter(|p| (1..=65535).contains(p)).ok_or_else(|| user("Cổng proxy phải là số nguyên từ 1 đến 65535"))
}

/// `x || null` của JS cho chuỗi: chuỗi rỗng, null, vắng → None. Kiểu khác → lỗi tham số.
fn opt_text(v: Option<&Value>) -> Result<Option<String>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok((!s.is_empty()).then(|| s.clone())),
        Some(Value::Bool(false)) => Ok(None),
        Some(_) => Err(user(super::BAD_ARGS)),
    }
}

fn proxy_key(protocol: ProxyProtocol, host: &str, port: i64, username: Option<&str>) -> String {
    format!("{}|{}|{}|{}", protocol.as_str(), host.to_lowercase(), port, username.unwrap_or(""))
}

impl Core {
    pub fn list_proxies(&self) -> Result<Vec<ProxyView>> {
        Ok(self.store.lock().list_proxies()?.into_iter().map(ProxyView::from).collect())
    }

    fn prepare_proxy(&self, protocol: Option<&Value>, host: Option<&Value>, port: Option<&Value>, username: Option<&Value>, password: Option<&Value>) -> Result<NewProxyRow> {
        let protocol = check_protocol(protocol)?;
        let host = normalize_host(host)?;
        let port = check_port(port)?;
        let username = opt_text(username)?;
        let password = opt_text(password)?;
        if password.is_some() && username.is_none() {
            return Err(user("Cần tài khoản khi có mật khẩu"));
        }
        let password_encrypted = password.map(|p| self.shared.secrets.encrypt(&p)).transpose()?;
        Ok(NewProxyRow { protocol, host, port, username, password_encrypted })
    }

    pub fn create_proxy(&self, input: &Value) -> Result<ProxyView> {
        let o = object(input)?;
        let row = self.prepare_proxy(o.get("protocol"), o.get("host"), o.get("port"), o.get("username"), o.get("password"))?;
        let view = ProxyView::from(self.store.lock().create_proxy(row)?);
        self.emit("");
        Ok(view)
    }

    pub fn update_proxy(&self, id: &str, patch: &Value) -> Result<ProxyView> {
        let g = self.store.lock();
        let current = g.get_proxy(id)?.ok_or_else(|| user("Không tìm thấy proxy"))?;
        let o = object(patch)?;
        // Danh sách trường cho phép: không bao giờ trải nguyên đối tượng của người gọi vào DB.
        let mut p = ProxyRowPatch::default();
        let mut changed = false;
        if let Some(v) = o.get("protocol") {
            p.protocol = Some(check_protocol(Some(v))?);
            changed = true;
        }
        if let Some(v) = o.get("host") {
            p.host = Some(normalize_host(Some(v))?);
            changed = true;
        }
        if let Some(v) = o.get("port") {
            p.port = Some(check_port(Some(v))?);
            changed = true;
        }
        if let Some(v) = o.get("username") {
            p.username = Some(opt_text(Some(v))?);
            changed = true;
        }
        if let Some(v) = o.get("password") {
            p.password_encrypted = Some(opt_text(Some(v))?.map(|x| self.shared.secrets.encrypt(&x)).transpose()?);
            changed = true;
        }
        let username = p.username.clone().unwrap_or(current.username.clone());
        let enc = p.password_encrypted.clone().unwrap_or(current.password_encrypted.clone());
        if enc.is_some() && username.is_none() {
            return Err(user("Cần tài khoản khi có mật khẩu"));
        }
        if changed {
            g.transaction(|t| {
                t.update_proxy(id, p)?;
                t.clear_proxy_check(id)
            })?;
        }
        let view = ProxyView::from(g.get_proxy(id)?.ok_or_else(|| user("Không tìm thấy proxy"))?);
        drop(g);
        if changed {
            self.emit("");
        }
        Ok(view)
    }

    pub fn delete_proxy(&self, id: &str) -> Result<()> {
        {
            let g = self.store.lock();
            if g.get_proxy(id)?.is_none() {
                return Err(user("Không tìm thấy proxy"));
            }
            let users: Vec<String> = g.list_profiles(&ProfileFilter::default())?.into_iter().filter(|p| p.proxy_id.as_deref() == Some(id)).map(|p| p.name).collect();
            if !users.is_empty() {
                return Err(user(format!("Proxy đang được dùng bởi hồ sơ: {}. Hãy đổi proxy của các hồ sơ đó trước.", users.join(", "))));
            }
            g.delete_proxy(id)?;
        }
        self.emit("");
        Ok(())
    }

    pub fn import_proxies(&self, text: &Value, default_protocol: Option<&Value>) -> Result<ProxyImportResult> {
        let text = text.as_str().ok_or_else(|| user("Danh sách proxy không hợp lệ"))?;
        let too_long = || user("Danh sách proxy quá dài (tối đa 5000 dòng)");
        if js_len(text) > MAX_IMPORT_CHARS {
            return Err(too_long());
        }
        let protocol = match default_protocol {
            None => ProxyProtocol::Http,
            Some(v) => check_protocol(Some(v))?,
        };
        let parsed = parse_proxy_list(text, protocol);
        if parsed.proxies.len() + parsed.errors.len() > MAX_IMPORT_LINES {
            return Err(too_long());
        }
        let mut errors = parsed.errors.clone();
        let g = self.store.lock();
        let mut seen: HashSet<String> = g.list_proxies()?.iter().map(|x| proxy_key(x.protocol, &x.host, x.port, x.username.as_deref())).collect();
        let mut rows = Vec::new();
        let mut skipped = 0;
        // Kiểm tra từng dòng trước khi ghi: chỉ lỗi kiểm tra mới thành lỗi theo dòng.
        for item in &parsed.proxies {
            let key = proxy_key(item.protocol, &item.host, item.port as i64, item.username.as_deref());
            if seen.contains(&key) {
                skipped += 1;
                continue;
            }
            let as_val = |s: &Option<String>| s.clone().map(Value::String);
            let (u, pw) = (as_val(&item.username), as_val(&item.password));
            match self.prepare_proxy(Some(&Value::from(item.protocol.as_str())), Some(&Value::from(item.host.clone())), Some(&Value::from(item.port)), u.as_ref(), pw.as_ref()) {
                Ok(row) => {
                    rows.push(row);
                    seen.insert(key);
                }
                Err(e) => {
                    let reason = match e {
                        crate::error::CoreError::Internal(_) => "Không mã hoá được mật khẩu".to_string(),
                        e => e.to_string(),
                    };
                    errors.push(ProxyParseError { line: item.line, reason });
                }
            }
        }
        // Một transaction: lỗi lưu trữ thật sự làm hỏng cả lần nhập, không đổi gì.
        let created: Vec<ProxyView> = g.transaction(|t| rows.into_iter().map(|r| t.create_proxy(r).map(ProxyView::from)).collect())?;
        drop(g);
        errors.sort_by_key(|e| e.line);
        if !created.is_empty() {
            self.emit("");
        }
        Ok(ProxyImportResult { created, skipped, errors })
    }

    pub(crate) fn upstream_of(&self, p: &Proxy) -> Result<Upstream> {
        let password = p.password_encrypted.as_deref().map(|c| self.shared.secrets.decrypt(c)).transpose()?;
        Ok(Upstream { protocol: p.protocol, host: p.host.clone(), port: p.port as u16, username: p.username.clone(), password })
    }

    pub async fn check_proxy(&self, id: &str) -> Result<ProxyView> {
        let proxy = self.store.lock().get_proxy(id)?.ok_or_else(|| user("Không tìm thấy proxy"))?;
        let up = self.upstream_of(&proxy)?;
        let r = self.hooks.proxy_check(&up, &CheckOptions { lookup_url: self.lookup_url.clone(), timeout: Duration::from_secs(10) }).await;
        let view = {
            let g = self.store.lock();
            let now = g.get_proxy(id)?.ok_or_else(|| user("Không tìm thấy proxy"))?;
            if now.protocol != proxy.protocol || now.host != proxy.host || now.port != proxy.port || now.username != proxy.username || now.password_encrypted != proxy.password_encrypted {
                return Err(user("Proxy đã thay đổi trong lúc kiểm tra, hãy kiểm tra lại"));
            }
            if r.rate_limited {
                return Err(user(RATE_LIMITED));
            }
            g.save_proxy_check(id, &ProxyCheckRecord { ok: r.ok, ip: r.ip, country: r.country, timezone: r.timezone, error: r.error })?;
            ProxyView::from(g.get_proxy(id)?.ok_or_else(|| user("Không tìm thấy proxy"))?)
        };
        self.emit(id);
        Ok(view)
    }

    pub async fn check_proxies(&self, ids: &Value) -> Result<()> {
        let list = ids.as_array().ok_or_else(|| user("Danh sách proxy không hợp lệ"))?;
        if list.len() > MAX_CHECK_IDS {
            return Err(user(format!("Kiểm tra tối đa {MAX_CHECK_IDS} proxy một lần")));
        }
        let mut queue: Vec<String> = Vec::new();
        for id in list.iter().filter_map(Value::as_str) {
            if !queue.iter().any(|x| x == id) {
                queue.push(id.to_string());
            }
        }
        futures_util::stream::iter(queue)
            .for_each_concurrent(CHECK_CONCURRENCY, |id| async move {
                let _ = self.check_proxy(&id).await;
            })
            .await;
        Ok(())
    }
}
