//! Dịch từ packages/api/src/server.ts.
use crate::token::DEFAULT_PORT;
use async_trait::async_trait;
use bf_core::error::CoreError;
use http_body_util::{BodyExt, Full, Limited};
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
// Task 3 dùng khi thêm các route.
#[allow(dead_code)]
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
}

pub struct ApiServer {
    pub port: u16,
    pub address: String,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl ApiServer {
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

fn to_http(f: &Fail) -> (u16, String) {
    match f {
        Fail::Http(HttpError(s, m)) => (*s, m.clone()),
        Fail::Core(CoreError::User(m)) => (if m.starts_with("Không tìm thấy") { 404 } else { 400 }, m.clone()),
        Fail::Core(CoreError::Internal(_)) => (500, "Lỗi nội bộ".into()),
    }
}

fn send(status: u16, body: &Value) -> Response<Full<Bytes>> {
    let data = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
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

// Các trường được Task 3 dùng khi thêm các route.
#[allow(dead_code)]
pub(crate) struct Ctx {
    pub id: String,
    pub query: Vec<(String, String)>,
    pub body: Option<Value>,
}

#[allow(dead_code)]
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
    // Task 3 thêm các route còn lại, đúng thứ tự của buildRoutes trong server.ts.
];

async fn run_route(core: &Arc<dyn ApiCore>, r: &Route, _ctx: Ctx) -> Result<Value, Fail> {
    match (r.method, r.pattern) {
        ("GET", "info") => {
            let mut info = core.info().await?;
            if let Some(o) = info.as_object_mut() {
                o.insert("apiVersion".into(), json!(1));
            }
            Ok(info)
        }
        _ => Err(http_err(404, "Không tìm thấy đường dẫn")),
    }
}

async fn read_json(req: Request<Incoming>) -> Result<Option<Value>, Fail> {
    let content_type = req.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
    let collected = Limited::new(req.into_body(), MAX_BODY).collect().await;
    let bytes = match collected {
        Ok(c) => c.to_bytes(),
        Err(e) if e.downcast_ref::<http_body_util::LengthLimitError>().is_some() => return Err(http_err(413, "Nội dung quá lớn (tối đa 6 MB)")),
        Err(_) => return Err(http_err(400, "JSON không hợp lệ")),
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    if content_type != "application/json" {
        return Err(http_err(415, "Content-Type phải là application/json"));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|_| http_err(400, "JSON không hợp lệ"))
}

struct Shared {
    core: Arc<dyn ApiCore>,
    token: String,
    port: u16,
    on_error: Option<Arc<dyn Fn(ErrorInfo) + Send + Sync>>,
}

async fn handle(s: Arc<Shared>, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let method = req.method().as_str().to_string();
    let mut route_name = "chưa khớp route".to_string();
    let result: Result<(u16, Value), Fail> = async {
        // Thứ tự là một phần của thiết kế: Host (chặn DNS rebinding), Origin (chặn trang web), rồi mới tới token.
        let host = req.headers().get("host").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        if host != format!("{HOST}:{}", s.port) && host != format!("localhost:{}", s.port) {
            return Err(http_err(403, "Host không hợp lệ"));
        }
        if req.headers().contains_key("origin") {
            return Err(http_err(403, "Không nhận yêu cầu từ trang web"));
        }
        let auth = req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
        let given = auth.strip_prefix("Bearer ").filter(|t| !t.is_empty() && !t.chars().any(char::is_whitespace));
        if !given.is_some_and(|t| same_token(t, &s.token)) {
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
        route_name = format!("^/v1/{}$", route.pattern.replace("{id}", "([^/]+)"));
        if !valid_percent(&raw_id) {
            return Err(http_err(400, "Mã không hợp lệ"));
        }
        let id = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map_err(|_| http_err(400, "Mã không hợp lệ"))?.into_owned();
        let query = url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        let body = if method == "POST" || method == "PATCH" { read_json(req).await? } else { None };
        let value = run_route(&s.core, route, Ctx { id, query, body }).await?;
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
fn valid_percent(s: &str) -> bool {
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

pub async fn start_api_server(opts: ApiServerOptions) -> Result<ApiServer, String> {
    let wanted = opts.port.unwrap_or(DEFAULT_PORT);
    let listener = TcpListener::bind((HOST, wanted)).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            format!("Cổng {wanted} đang được dùng bởi chương trình khác")
        } else {
            "Không mở được cổng cho API".to_string()
        }
    })?;
    let addr = listener.local_addr().map_err(|_| "Không mở được cổng cho API".to_string())?;
    let shared = Arc::new(Shared { core: opts.core, token: opts.token, port: addr.port(), on_error: opts.on_error });
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut conns = JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let s = shared.clone();
                    conns.spawn(async move {
                        let svc = hyper::service::service_fn(move |req| {
                            let s = s.clone();
                            async move { Ok::<_, std::convert::Infallible>(handle(s, req).await) }
                        });
                        let _ = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(stream), svc).await;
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
