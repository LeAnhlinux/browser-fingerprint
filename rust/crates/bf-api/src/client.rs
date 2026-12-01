//! Dịch từ packages/api/src/client.ts.
use crate::token::{default_data_dir, read_token, token_path, DEFAULT_PORT};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Bằng thời gian giải mặc định của lõi.
const SOLVE_TIMEOUT_DEFAULT_MS: u64 = 120_000;
const TIMED_OUT: &str = "App không trả lời kịp thời gian";
const BAD_REPLY: &str = "Máy chủ API trả lời không hợp lệ";
const NOT_RUNNING: &str = "Không kết nối được tới app. Hãy mở Browser Fingerprint trước (API chỉ chạy khi app đang mở).";

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub message: String,
    /// Mã HTTP; 0 khi không kết nối được tới app hoặc không đọc được token.
    pub status: u16,
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}
fn err(m: impl Into<String>, status: u16) -> ApiError {
    ApiError { message: m.into(), status }
}

#[derive(Clone)]
pub enum TokenSource {
    Fixed(String),
    /// Gọi lại ở mỗi request.
    Reader(Arc<dyn Fn() -> Result<String, String> + Send + Sync>),
}

#[derive(Clone)]
pub struct ApiClient {
    base: String,
    token: TokenSource,
    timeout: Duration,
    http: reqwest::Client,
}

fn enc(s: &str) -> String {
    // Giống encodeURIComponent.
    const KEEP: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');
    percent_encoding::utf8_percent_encode(s, KEEP).to_string()
}

impl ApiClient {
    pub fn new(token: TokenSource, port: u16, timeout: Duration) -> ApiClient {
        // Token chỉ gửi tới đúng địa chỉ này: không theo chuyển hướng, không đi qua proxy hệ thống.
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().expect("reqwest client");
        ApiClient { base: format!("http://127.0.0.1:{port}/v1"), token, timeout, http }
    }

    async fn request(&self, method: reqwest::Method, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, ApiError> {
        let token = match &self.token {
            TokenSource::Fixed(t) => t.clone(),
            TokenSource::Reader(f) => f().map_err(|m| err(m, 0))?,
        };
        let mut req = self.http.request(method, format!("{}{}", self.base, path)).bearer_auth(token).timeout(timeout);
        if let Some(b) = body {
            req = req.header("Content-Type", "application/json").body(serde_json::to_vec(b).unwrap_or_default());
        }
        let res = req.send().await.map_err(|e| if e.is_timeout() { err(TIMED_OUT, 0) } else { err(NOT_RUNNING, 0) })?;
        let status = res.status();
        if status.is_redirection() {
            return Err(err(BAD_REPLY, 0));
        }
        let data: Value = match res.bytes().await {
            Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
            Err(e) if e.is_timeout() => return Err(err(TIMED_OUT, 0)),
            Err(_) => Value::Null,
        };
        if !status.is_success() {
            let m = data.get("error").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("Lỗi HTTP {}", status.as_u16()));
            return Err(err(m, status.as_u16()));
        }
        Ok(data)
    }

    async fn go(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        self.request(method, path, body, self.timeout).await
    }

    fn profile(id: &str) -> String {
        format!("/profiles/{}", enc(id))
    }

    pub async fn info(&self) -> Result<Value, ApiError> {
        self.go(reqwest::Method::GET, "/info", None).await
    }

    pub async fn list_profiles(&self, search: Option<&str>, group: Option<Option<&str>>) -> Result<Value, ApiError> {
        let mut q = url::form_urlencoded::Serializer::new(String::new());
        if let Some(s) = search.filter(|s| !s.is_empty()) {
            q.append_pair("search", s);
        }
        if let Some(g) = group {
            q.append_pair("groupId", g.unwrap_or("none"));
        }
        let qs = q.finish();
        self.go(reqwest::Method::GET, &format!("/profiles{}", if qs.is_empty() { String::new() } else { format!("?{qs}") }), None).await
    }

    pub async fn get_profile(&self, id: &str) -> Result<Value, ApiError> {
        self.go(reqwest::Method::GET, &Self::profile(id), None).await
    }
    pub async fn create_profile(&self, input: &Value) -> Result<Value, ApiError> {
        self.go(reqwest::Method::POST, "/profiles", Some(input)).await
    }
    pub async fn update_profile(&self, id: &str, patch: &Value) -> Result<Value, ApiError> {
        self.go(reqwest::Method::PATCH, &Self::profile(id), Some(patch)).await
    }
    pub async fn delete_profile(&self, id: &str) -> Result<Value, ApiError> {
        self.go(reqwest::Method::DELETE, &Self::profile(id), None).await
    }
    pub async fn start_profile(&self, id: &str, headless: Option<bool>) -> Result<Value, ApiError> {
        let body = headless.map(|h| json!({ "headless": h }));
        self.go(reqwest::Method::POST, &format!("{}/start", Self::profile(id)), body.as_ref()).await
    }
    pub async fn stop_profile(&self, id: &str) -> Result<Value, ApiError> {
        self.go(reqwest::Method::POST, &format!("{}/stop", Self::profile(id)), None).await
    }
    pub async fn export_cookies(&self, id: &str) -> Result<Value, ApiError> {
        self.go(reqwest::Method::GET, &format!("{}/cookies", Self::profile(id)), None).await
    }
    pub async fn import_cookies(&self, id: &str, text: &str) -> Result<Value, ApiError> {
        self.go(reqwest::Method::POST, &format!("{}/cookies", Self::profile(id)), Some(&json!({ "text": text }))).await
    }
    pub async fn list_groups(&self) -> Result<Value, ApiError> {
        self.go(reqwest::Method::GET, "/groups", None).await
    }
    pub async fn list_proxies(&self) -> Result<Value, ApiError> {
        self.go(reqwest::Method::GET, "/proxies", None).await
    }
    pub async fn check_proxy(&self, id: &str) -> Result<Value, ApiError> {
        self.go(reqwest::Method::POST, &format!("/proxies/{}/check", enc(id)), None).await
    }
    pub async fn captcha_balance(&self) -> Result<Value, ApiError> {
        self.go(reqwest::Method::GET, "/captcha/balance", None).await
    }
    /// Chờ dư hơn thời gian giải để app (luôn dừng trong timeoutMs) kịp trả lỗi hết giờ của chính nó.
    pub async fn solve_captcha(&self, task: &Value, timeout_ms: Option<u64>) -> Result<Value, ApiError> {
        let wait = self.timeout.max(Duration::from_millis(timeout_ms.unwrap_or(SOLVE_TIMEOUT_DEFAULT_MS).saturating_add(30_000)));
        let body = match timeout_ms {
            None => json!({ "task": task }),
            Some(ms) => json!({ "task": task, "timeoutMs": ms }),
        };
        self.request(reqwest::Method::POST, "/captcha/solve", Some(&body), wait).await
    }
}

/// Máy khách cho CLI và MCP: cổng và file token lấy từ biến môi trường, không thì dùng mặc định của app.
pub fn client_from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<ApiClient, String> {
    let port = match env("BF_API_PORT").filter(|v| !v.is_empty()) {
        None => DEFAULT_PORT,
        Some(raw) => raw.parse::<u16>().ok().filter(|p| *p >= 1).ok_or("BF_API_PORT không hợp lệ")?,
    };
    let file: PathBuf = env("BF_API_TOKEN_FILE").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| token_path(&default_data_dir()));
    Ok(ApiClient::new(TokenSource::Reader(Arc::new(move || read_token(&file))), port, REQUEST_TIMEOUT))
}
