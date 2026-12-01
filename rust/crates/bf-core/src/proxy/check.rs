use super::Upstream;
use crate::locale::canonical_timezone;
use futures_util::StreamExt;
use serde::Serialize;
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub const DEFAULT_LOOKUP_URL: &str = "http://ip-api.com/json/?fields=status,message,query,countryCode,timezone";
pub const RATE_LIMITED: &str = "Dịch vụ tra IP đang giới hạn tốc độ, hãy thử lại sau";
const TIMEOUT: &str = "Hết thời gian chờ";
const UNREADABLE: &str = "Dịch vụ tra IP trả dữ liệu không đọc được";
const CONNECT_FAILED: &str = "Không kết nối được qua proxy";
const MAX_BODY: usize = 16 * 1024;
const MAX_IP: usize = 45;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyCheckResult {
    pub ok: bool,
    pub ip: Option<String>,
    pub country: Option<String>,
    pub timezone: Option<String>,
    pub error: Option<String>,
    pub ms: u64,
    pub rate_limited: bool,
}

#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub lookup_url: Option<String>,
    pub timeout: Duration,
}

impl Default for CheckOptions {
    fn default() -> Self {
        CheckOptions { lookup_url: None, timeout: Duration::from_secs(10) }
    }
}

fn fail(error: &str, started: Instant) -> ProxyCheckResult {
    ProxyCheckResult { ok: false, ip: None, country: None, timezone: None, error: Some(error.to_string()), ms: started.elapsed().as_millis() as u64, rate_limited: false }
}

fn valid_country(v: Option<&serde_json::Value>) -> Option<String> {
    let s = v?.as_str()?;
    (s.len() == 2 && s.chars().all(|c| c.is_ascii_alphabetic())).then(|| s.to_ascii_uppercase())
}

/// Gửi đúng một request HTTP qua proxy tới dịch vụ tra IP. Không bao giờ lỗi; `timeout` là hạn chót cho cả lần kiểm tra.
pub async fn check_proxy(up: &Upstream, opts: &CheckOptions) -> ProxyCheckResult {
    let started = Instant::now();
    let lookup = opts.lookup_url.clone().unwrap_or_else(|| DEFAULT_LOOKUP_URL.to_string());
    let Ok(parsed) = url::Url::parse(&lookup) else { return fail("Địa chỉ tra IP phải dùng http://", started) };
    if parsed.scheme() != "http" {
        return fail("Địa chỉ tra IP phải dùng http://", started);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return fail("Địa chỉ tra IP không được chứa tài khoản", started);
    }
    match tokio::time::timeout(opts.timeout, run(up, &lookup, started)).await {
        Ok(r) => r,
        Err(_) => fail(TIMEOUT, started),
    }
}

async fn run(up: &Upstream, lookup: &str, started: Instant) -> ProxyCheckResult {
    let Ok(proxy) = reqwest::Proxy::all(up.url()) else { return fail(CONNECT_FAILED, started) };
    let Ok(client) = reqwest::Client::builder().no_proxy().proxy(proxy).redirect(reqwest::redirect::Policy::none()).build() else {
        return fail(CONNECT_FAILED, started);
    };
    let res = match client.get(lookup).send().await {
        Ok(r) => r,
        Err(_) => return fail(CONNECT_FAILED, started),
    };
    let status = res.status().as_u16();
    if status == 407 {
        return fail("Proxy từ chối tài khoản hoặc mật khẩu", started);
    }
    if status == 429 {
        return ProxyCheckResult { rate_limited: true, ..fail(RATE_LIMITED, started) };
    }
    if (590..=599).contains(&status) {
        return fail(CONNECT_FAILED, started);
    }
    if !(200..300).contains(&status) {
        return fail(&format!("Proxy hoặc dịch vụ tra IP trả mã {status}"), started);
    }
    let mut body = Vec::new();
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else { return fail(CONNECT_FAILED, started) };
        if body.len() + chunk.len() > MAX_BODY {
            return fail(UNREADABLE, started);
        }
        body.extend_from_slice(&chunk);
    }
    let Ok(serde_json::Value::Object(json)) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return fail(UNREADABLE, started);
    };
    if let Some(st) = json.get("status").and_then(|v| v.as_str()) {
        if st != "success" {
            let detail = json.get("message").and_then(|v| v.as_str()).unwrap_or(st);
            let clean: String = detail.chars().map(|c| if c <= '\u{1f}' || c == '\u{7f}' { ' ' } else { c }).take(120).collect();
            return fail(&format!("Dịch vụ tra IP báo lỗi: {clean}"), started);
        }
    }
    let ip = json.get("query").and_then(|v| v.as_str()).or_else(|| json.get("ip").and_then(|v| v.as_str()));
    let Some(ip) = ip.filter(|ip| ip.len() <= MAX_IP && !ip.contains('%') && ip.parse::<IpAddr>().is_ok()) else {
        return fail("Dịch vụ tra IP không trả địa chỉ IP", started);
    };
    ProxyCheckResult {
        ok: true,
        ip: Some(ip.to_string()),
        country: valid_country(json.get("countryCode").filter(|v| !v.is_null()).or_else(|| json.get("country"))),
        timezone: json.get("timezone").and_then(|v| v.as_str()).and_then(canonical_timezone),
        error: None,
        ms: started.elapsed().as_millis() as u64,
        rate_limited: false,
    }
}
