//! Dịch từ packages/api/src/server.ts.
use crate::token::DEFAULT_PORT;
use async_trait::async_trait;
use bf_core::error::CoreError;
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::task::JoinSet;

// Cố định: không có tuỳ chọn nào để nghe trên địa chỉ khác.
const HOST: &str = "127.0.0.1";
const MAX_BODY: usize = 6_000_000;
pub(crate) const NEED_OBJECT: &str = "Thân yêu cầu phải là một đối tượng JSON";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupQuery {
    Any,
    None,
    Id(String),
}

type R = Result<Value, CoreError>;

/// Những gì máy chủ cần ở lõi. Lõi thật được cài trong core_impl.rs.
#[async_trait]
pub trait ApiCore: Send + Sync {
    async fn info(&self) -> R;
    async fn list_profiles(&self, search: Option<String>, group: GroupQuery) -> R;
    async fn get_profile(&self, id: &str) -> R;
    async fn create_profile(&self, input: Value) -> R;
    async fn update_profile(&self, id: &str, patch: Value) -> R;
    async fn delete_profile(&self, id: &str) -> R;
    async fn launch(&self, id: &str, headless: bool) -> R;
    async fn stop(&self, id: &str) -> R;
    async fn measure_fingerprint(&self, id: &str) -> R;
    async fn regenerate_fingerprint(&self, id: &str) -> R;
    async fn import_cookies(&self, id: &str, text: String) -> R;
    /// `{"count": n, "json": "<chuỗi JSON>"}` như exportCookies của Node.
    async fn export_cookies(&self, id: &str) -> R;
    async fn list_groups(&self) -> R;
    async fn list_proxies(&self) -> R;
    async fn check_proxy(&self, id: &str) -> R;
    async fn capmonster_balance(&self) -> R;
    async fn solve_captcha(&self, task: Value, timeout_ms: Option<Value>) -> R;
}

#[derive(Debug, Clone)]
pub struct ErrorInfo {
    pub method: String,
    pub route: String,
    pub name: String,
}

pub struct ApiServerOptions {
    pub core: Arc<dyn ApiCore>,
    pub token: String,
    /// None: DEFAULT_PORT. Some(0): hệ điều hành chọn cổng trống.
    pub port: Option<u16>,
    /// Gọi khi một request kết thúc bằng 500. Không bao giờ có thông báo lỗi, URL thật hay mã hồ sơ.
    pub on_error: Option<Arc<dyn Fn(ErrorInfo) + Send + Sync>>,
    /// Host công khai (qua Caddy) được chấp nhận ngoài 127.0.0.1/localhost. None: chỉ cục bộ.
    pub public_host: Option<String>,
}

/// Máy chủ đang chạy. Thả (drop) mà không gọi `close()` cũng dừng máy chủ: kênh dừng bị đóng nên vòng nhận kết nối thoát,
/// nhưng `close()` còn chờ cho tới khi mọi kết nối đã đóng hẳn.
pub struct ApiServer {
    pub port: u16,
    pub address: String,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl ApiServer {
    /// Dựng từ các phần đã có (dùng cho máy chủ web ghép chung bộ xử lý).
    pub(crate) fn from_parts(port: u16, address: String, stop: tokio::sync::oneshot::Sender<()>, task: tokio::task::JoinHandle<()>) -> ApiServer {
        ApiServer { port, address, stop, task }
    }

    /// Ngừng nhận kết nối và đóng ngay mọi kết nối đang mở (như closeAllConnections của Node).
    pub async fn close(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

/// Lỗi của chính lớp HTTP (không phải của lõi).
pub(crate) struct HttpError(pub u16, pub String);
pub(crate) enum Fail {
    Http(HttpError),
    Core(CoreError),
}
impl From<CoreError> for Fail {
    fn from(e: CoreError) -> Self {
        Fail::Core(e)
    }
}
pub(crate) fn http_err(status: u16, m: impl Into<String>) -> Fail {
    Fail::Http(HttpError(status, m.into()))
}

/// So sánh thời gian hằng; băm trước để hai vế luôn cùng độ dài.
fn same_token(given: &str, expected: &str) -> bool {
    Sha256::digest(given.as_bytes()).ct_eq(&Sha256::digest(expected.as_bytes())).into()
}

/// Host của request có được nhận không: 127.0.0.1 / localhost kèm cổng, hoặc host công khai đã cấu hình (không phân biệt hoa thường).
pub(crate) fn host_allowed(host: &str, port: u16, public_host: Option<&str>) -> bool {
    let host = host.to_lowercase();
    host == format!("{HOST}:{port}") || host == format!("localhost:{port}") || public_host.is_some_and(|p| same_public_authority(&host, &p.to_lowercase()))
}

/// Hai authority https coi là một nếu bằng nhau, hoặc chỉ khác hậu tố cổng mặc định ":443".
pub(crate) fn same_public_authority(a: &str, b: &str) -> bool {
    let strip = |x: &str| x.strip_suffix(":443").unwrap_or(x).to_string();
    a == b || strip(a) == strip(b)
}

/// Header Authorization có đúng `Bearer <token>` không.
pub(crate) fn bearer_ok(headers: &hyper::HeaderMap, token: &str) -> bool {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
    let given = auth.strip_prefix("Bearer ").filter(|t| !t.is_empty() && !t.chars().any(char::is_whitespace));
    given.is_some_and(|t| same_token(t, token))
}

fn to_http(f: &Fail) -> (u16, String) {
    match f {
        Fail::Http(HttpError(s, m)) => (*s, m.clone()),
        Fail::Core(CoreError::User(m)) => (if m.starts_with("Không tìm thấy") { 404 } else { 400 }, m.clone()),
        Fail::Core(CoreError::Internal(_)) => (500, "Lỗi nội bộ".into()),
    }
}

fn send(status: u16, body: &Value) -> Response<Full<Bytes>> {
    let data = serde_json::to_vec(&crate::jsnum::normalize(body.clone())).unwrap_or_else(|_| b"{}".to_vec());
    let mut b = Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Content-Length", data.len())
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff");
    if status == 401 {
        b = b.header("WWW-Authenticate", "Bearer");
    }
    // Từ chối sớm thì thân request có thể chưa được đọc: đóng kết nối thay vì dùng lại.
    if matches!(status, 401 | 403 | 413) {
        b = b.header("Connection", "close");
    }
    b.body(Full::new(Bytes::from(data))).expect("response hợp lệ")
}

pub(crate) struct Ctx {
    pub id: String,
    pub query: Vec<(String, String)>,
    pub body: Option<Value>,
}

impl Ctx {
    /// Như URLSearchParams.get: giá trị đầu tiên của khoá.
    pub fn query(&self, k: &str) -> Option<&str> {
        self.query.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
}

/// Một route: phương thức, các đoạn đường dẫn sau "/v1/" (đoạn "{id}" khớp một đoạn bất kỳ không rỗng), mã thành công.
pub(crate) struct Route {
    pub method: &'static str,
    pub pattern: &'static str,
    pub status: u16,
}

impl Route {
    /// None: không khớp. Some(raw_id): khớp, kèm đoạn id thô (chưa giải mã), "" nếu route không có id.
    fn matches(&self, path: &str) -> Option<String> {
        let rest = path.strip_prefix("/v1/")?;
        let want: Vec<&str> = self.pattern.split('/').collect();
        let got: Vec<&str> = rest.split('/').collect();
        if want.len() != got.len() {
            return None;
        }
        let mut id = String::new();
        for (w, g) in want.iter().zip(&got) {
            if *w == "{id}" {
                if g.is_empty() {
                    return None;
                }
                id = g.to_string();
            } else if w != g {
                return None;
            }
        }
        Some(id)
    }
}

pub(crate) const ROUTES: &[Route] = &[
    Route { method: "GET", pattern: "info", status: 200 },
    Route { method: "GET", pattern: "profiles", status: 200 },
    Route { method: "POST", pattern: "profiles", status: 201 },
    Route { method: "GET", pattern: "profiles/{id}", status: 200 },
    Route { method: "PATCH", pattern: "profiles/{id}", status: 200 },
    Route { method: "DELETE", pattern: "profiles/{id}", status: 200 },
    Route { method: "POST", pattern: "profiles/{id}/start", status: 200 },
    Route { method: "POST", pattern: "profiles/{id}/fingerprint/measure", status: 200 },
    Route { method: "POST", pattern: "profiles/{id}/fingerprint/regenerate", status: 200 },
    Route { method: "POST", pattern: "profiles/{id}/stop", status: 200 },
    Route { method: "GET", pattern: "profiles/{id}/cookies", status: 200 },
    Route { method: "POST", pattern: "profiles/{id}/cookies", status: 200 },
    Route { method: "GET", pattern: "groups", status: 200 },
    Route { method: "GET", pattern: "proxies", status: 200 },
    Route { method: "POST", pattern: "proxies/{id}/check", status: 200 },
    Route { method: "GET", pattern: "captcha/balance", status: 200 },
    Route { method: "POST", pattern: "captcha/solve", status: 200 },
];

const PROFILE_FIELDS: [&str; 15] = [
    "name", "groupId", "notes", "platform", "platformVersion", "brand", "hardwareConcurrency",
    "screenWidth", "screenHeight", "screenScale", "lang", "acceptLang", "timezone", "proxyId", "extensionIds",
];

fn profile_fields(body: Option<Value>) -> Result<Value, Fail> {
    let Some(Value::Object(o)) = body else { return Err(http_err(400, NEED_OBJECT)) };
    if let Some(k) = o.keys().find(|k| !PROFILE_FIELDS.contains(&k.as_str())) {
        let short: String = k.chars().take(50).collect();
        return Err(http_err(400, format!("Trường không được hỗ trợ: {short}")));
    }
    Ok(Value::Object(o))
}

fn id_of(v: &Value) -> String {
    v.get("id").and_then(Value::as_str).unwrap_or_default().to_string()
}

/// Dạng `RegExp.source` của Node cho route, ví dụ `^\/v1\/profiles\/([^/]+)$`.
fn route_source(pattern: &str) -> String {
    let parts: Vec<&str> = pattern.split('/').map(|p| if p == "{id}" { "([^/]+)" } else { p }).collect();
    format!("^\\/v1\\/{}$", parts.join("\\/"))
}

async fn run_route(core: &Arc<dyn ApiCore>, r: &Route, ctx: Ctx) -> Result<Value, Fail> {
    let id = ctx.id.as_str();
    match (r.method, r.pattern) {
        ("GET", "info") => {
            let mut info = core.info().await?;
            if let Some(o) = info.as_object_mut() {
                o.insert("apiVersion".into(), json!(1));
            }
            Ok(info)
        }
        ("GET", "profiles") => {
            let search = ctx.query("search").filter(|s| !s.is_empty()).map(str::to_string);
            let group = match ctx.query("groupId") {
                None | Some("") => GroupQuery::Any,
                Some("none") => GroupQuery::None,
                Some(g) => GroupQuery::Id(g.to_string()),
            };
            Ok(core.list_profiles(search, group).await?)
        }
        ("POST", "profiles") => {
            let created = core.create_profile(profile_fields(ctx.body)?).await?;
            Ok(core.get_profile(&id_of(&created)).await?)
        }
        ("GET", "profiles/{id}") => Ok(core.get_profile(id).await?),
        ("PATCH", "profiles/{id}") => {
            core.update_profile(id, profile_fields(ctx.body)?).await?;
            Ok(core.get_profile(id).await?)
        }
        ("DELETE", "profiles/{id}") => {
            core.delete_profile(id).await?;
            Ok(json!({ "ok": true }))
        }
        ("POST", "profiles/{id}/start") => {
            let bad = || http_err(400, "Thân yêu cầu chỉ nhận { \"headless\": true | false }");
            let mut headless = false;
            if let Some(body) = &ctx.body {
                let Value::Object(o) = body else { return Err(bad()) };
                if o.keys().any(|k| k != "headless") {
                    return Err(bad());
                }
                match o.get("headless") {
                    None => {}
                    Some(Value::Bool(b)) => headless = *b,
                    Some(_) => return Err(bad()),
                }
            }
            // Gọi lại khi đang chạy thì trả phiên hiện có, để script gọi start nhiều lần vẫn an toàn.
            let running = core.get_profile(id).await?.get("run").cloned().unwrap_or(Value::Null);
            if !running.is_null() {
                return Ok(running);
            }
            Ok(core.launch(id, headless).await?)
        }
        ("POST", "profiles/{id}/fingerprint/measure") => Ok(core.measure_fingerprint(id).await?),
        ("POST", "profiles/{id}/fingerprint/regenerate") => {
            core.regenerate_fingerprint(id).await?;
            Ok(core.get_profile(id).await?)
        }
        ("POST", "profiles/{id}/stop") => {
            core.get_profile(id).await?;
            core.stop(id).await?;
            Ok(json!({ "ok": true }))
        }
        ("GET", "profiles/{id}/cookies") => {
            let out = core.export_cookies(id).await?;
            let text = out.get("json").and_then(Value::as_str).unwrap_or("[]");
            let cookies: Value = serde_json::from_str(text).map_err(|e| CoreError::Internal(e.to_string()))?;
            Ok(json!({ "count": out.get("count").cloned().unwrap_or(Value::Null), "cookies": cookies }))
        }
        ("POST", "profiles/{id}/cookies") => {
            let Some(Value::Object(o)) = ctx.body else { return Err(http_err(400, NEED_OBJECT)) };
            let text = o.get("text").and_then(Value::as_str);
            let list = o.get("cookies").filter(|v| v.is_array());
            if text.is_some() == list.is_some() || o.keys().any(|k| k != "text" && k != "cookies") {
                return Err(http_err(400, "Thân yêu cầu phải có đúng một trong hai trường: \"text\" (chuỗi) hoặc \"cookies\" (mảng)"));
            }
            let text = match (text, list) {
                (Some(t), _) => t.to_string(),
                (None, Some(l)) => serde_json::to_string(l).map_err(|e| CoreError::Internal(e.to_string()))?,
                (None, None) => unreachable!(),
            };
            Ok(core.import_cookies(id, text).await?)
        }
        ("GET", "groups") => Ok(core.list_groups().await?),
        ("GET", "proxies") => Ok(core.list_proxies().await?),
        ("POST", "proxies/{id}/check") => Ok(core.check_proxy(id).await?),
        ("GET", "captcha/balance") => Ok(json!({ "balance": core.capmonster_balance().await? })),
        ("POST", "captcha/solve") => {
            let Some(Value::Object(o)) = ctx.body else { return Err(http_err(400, SOLVE_BODY)) };
            if o.keys().any(|k| k != "task" && k != "timeoutMs") {
                return Err(http_err(400, SOLVE_BODY));
            }
            Ok(core.solve_captcha(o.get("task").cloned().unwrap_or(Value::Null), o.get("timeoutMs").cloned()).await?)
        }
        _ => Err(http_err(404, "Không tìm thấy đường dẫn")),
    }
}

const SOLVE_BODY: &str = "Thân yêu cầu phải là { \"task\": {...}, \"timeoutMs\"?: số }";

/// Đọc thân tối đa MAX_BODY. Quá giới hạn thì vẫn đọc bỏ phần còn lại (có trần và thời hạn) rồi mới báo 413:
/// đóng kết nối khi bên kia còn đang gửi sẽ làm TCP gửi RST và phản hồi 413 có thể bị mất.
async fn read_json(req: Request<Incoming>) -> Result<Option<Value>, Fail> {
    const DRAIN_CAP: usize = 64 * 1024 * 1024;
    const DRAIN_TIME: std::time::Duration = std::time::Duration::from_secs(10);
    let content_type = req.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
    let mut body = req.into_body();
    let mut buf: Vec<u8> = Vec::new();
    let mut seen = 0usize;
    // Thời hạn chỉ áp dụng cho phần đọc bỏ sau khi đã quá giới hạn.
    let mut deadline: Option<tokio::time::Instant> = None;
    loop {
        let next = match deadline {
            None => body.frame().await,
            Some(d) => match tokio::time::timeout_at(d, body.frame()).await {
                Ok(f) => f,
                Err(_) => break,
            },
        };
        match next {
            None => break,
            Some(Err(_)) if deadline.is_none() => return Err(http_err(400, "JSON không hợp lệ")),
            Some(Err(_)) => break,
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    seen += data.len();
                    if seen > MAX_BODY {
                        if deadline.is_none() {
                            deadline = Some(tokio::time::Instant::now() + DRAIN_TIME);
                            buf = Vec::new();
                        }
                        if seen > MAX_BODY + DRAIN_CAP {
                            break;
                        }
                    } else {
                        buf.extend_from_slice(&data);
                    }
                }
            }
        }
    }
    if deadline.is_some() {
        return Err(http_err(413, "Nội dung quá lớn (tối đa 6 MB)"));
    }
    let bytes = Bytes::from(buf);
    if bytes.is_empty() {
        return Ok(None);
    }
    if content_type != "application/json" {
        return Err(http_err(415, "Content-Type phải là application/json"));
    }
    serde_json::from_slice(&bytes).map(|v| Some(crate::jsnum::normalize(v))).map_err(|_| http_err(400, "JSON không hợp lệ"))
}

pub(crate) struct Shared {
    pub(crate) core: Arc<dyn ApiCore>,
    pub(crate) token: String,
    pub(crate) port: u16,
    pub(crate) on_error: Option<Arc<dyn Fn(ErrorInfo) + Send + Sync>>,
    pub(crate) public_host: Option<String>,
}

pub(crate) fn shared(opts: ApiServerOptions, port: u16) -> Arc<Shared> {
    Arc::new(Shared { core: opts.core, token: opts.token, port, on_error: opts.on_error, public_host: opts.public_host.map(|h| h.to_lowercase()) })
}

pub(crate) async fn handle(s: Arc<Shared>, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let method = req.method().as_str().to_string();
    let mut route_name = "chưa khớp route".to_string();
    let result: Result<(u16, Value), Fail> = async {
        // Thứ tự là một phần của thiết kế: Host (chặn DNS rebinding), Origin (chặn trang web), rồi mới tới token.
        let host = req.headers().get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
        if !host_allowed(host, s.port, s.public_host.as_deref()) {
            return Err(http_err(403, "Host không hợp lệ"));
        }
        if req.headers().contains_key("origin") {
            return Err(http_err(403, "Không nhận yêu cầu từ trang web"));
        }
        if !bearer_ok(req.headers(), &s.token) {
            return Err(http_err(401, "Thiếu hoặc sai token"));
        }
        // Chuẩn hoá đường dẫn như new URL() của trình duyệt (gộp "..", ".").
        let raw = req.uri().path_and_query().map(|p| p.as_str()).unwrap_or("/");
        let url = url::Url::parse(&format!("http://{HOST}{raw}")).map_err(|_| http_err(400, "Đường dẫn không hợp lệ"))?;
        let path = url.path().to_string();
        let candidates: Vec<(&Route, String)> = ROUTES.iter().filter_map(|r| r.matches(&path).map(|id| (r, id))).collect();
        if candidates.is_empty() {
            return Err(http_err(404, "Không tìm thấy đường dẫn"));
        }
        let (route, raw_id) = candidates.into_iter().find(|(r, _)| r.method == method).ok_or_else(|| http_err(405, "Phương thức không được hỗ trợ"))?;
        route_name = route_source(route.pattern);
        if !valid_percent(&raw_id) {
            return Err(http_err(400, "Mã không hợp lệ"));
        }
        let id = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map_err(|_| http_err(400, "Mã không hợp lệ"))?.into_owned();
        let query = url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        let body = if method == "POST" || method == "PATCH" { read_json(req).await? } else { None };
        let mut value = run_route(&s.core, route, Ctx { id: id.clone(), query, body }).await?;
        if let (Some(public), "POST", "profiles/{id}/start", Value::Object(o)) = (&s.public_host, route.method, route.pattern, &mut value) {
            let id = percent_encoding::utf8_percent_encode(&id, percent_encoding::NON_ALPHANUMERIC);
            o.insert("remoteCdpUrl".into(), json!(format!("wss://{public}/v1/profiles/{id}/cdp")));
        }
        Ok((route.status, value))
    }
    .await;
    match result {
        Ok((status, v)) => send(status, &v),
        Err(f) => {
            let (status, message) = to_http(&f);
            if status == 500 {
                if let Some(cb) = &s.on_error {
                    let info = ErrorInfo { method: method.clone(), route: route_name.clone(), name: "CoreError::Internal".into() };
                    // Trình ghi log hỏng không được làm hỏng phản hồi.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb(info)));
                }
            }
            send(status, &json!({ "error": message }))
        }
    }
}

/// decodeURIComponent của JS báo lỗi khi "%" không có đúng hai chữ số hex theo sau.
pub(crate) fn valid_percent(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if !(b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)) {
                return false;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    true
}

/// Thời hạn nhận đủ header của một request, như `headersTimeout` mặc định của Node (60 giây).
const HEADER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

pub async fn start_api_server(opts: ApiServerOptions) -> Result<ApiServer, String> {
    start_api_server_with_header_timeout(opts, HEADER_READ_TIMEOUT).await
}

/// Như `start_api_server` nhưng cho chỉnh thời hạn đọc header (dành cho test).
#[doc(hidden)]
pub async fn start_api_server_with_header_timeout(opts: ApiServerOptions, header_timeout: std::time::Duration) -> Result<ApiServer, String> {
    let wanted = opts.port.unwrap_or(DEFAULT_PORT);
    let listener = TcpListener::bind((HOST, wanted)).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            format!("Cổng {wanted} đang được dùng bởi chương trình khác")
        } else {
            "Không mở được cổng cho API".to_string()
        }
    })?;
    let addr = listener.local_addr().map_err(|_| "Không mở được cổng cho API".to_string())?;
    let shared = shared(opts, addr.port());
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut conns = JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        // Hết mô tả tệp (EMFILE) thì không quay vòng liên tục.
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        continue;
                    };
                    let s = shared.clone();
                    conns.spawn(async move {
                        let svc = hyper::service::service_fn(move |req| {
                            let s = s.clone();
                            async move { Ok::<_, std::convert::Infallible>(handle(s, req).await) }
                        });
                        let _ = hyper::server::conn::http1::Builder::new()
                            .timer(hyper_util::rt::TokioTimer::new())
                            .header_read_timeout(header_timeout)
                            .serve_connection(hyper_util::rt::TokioIo::new(stream), svc).await;
                    });
                }
                Some(_) = conns.join_next(), if !conns.is_empty() => {}
            }
        }
        conns.abort_all();
        while conns.join_next().await.is_some() {}
    });
    Ok(ApiServer { port: addr.port(), address: addr.ip().to_string(), stop: stop_tx, task })
}

#[cfg(test)]
mod host_tests {
    use super::host_allowed;

    #[test]
    fn host_443_tolerant() {
        assert!(host_allowed("bf.example.com", 47800, Some("bf.example.com:443")));
        assert!(host_allowed("bf.example.com:443", 47800, Some("bf.example.com")));
        assert!(host_allowed("BF.example.com", 47800, Some("bf.example.com:443")));
        assert!(!host_allowed("evil.com", 47800, Some("bf.example.com:443")));
        assert!(!host_allowed("bf.example.com:9443", 47800, Some("bf.example.com:443")));
        assert!(host_allowed("bf.example.com:9443", 47800, Some("bf.example.com:9443")));
    }
}
