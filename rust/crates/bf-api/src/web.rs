//! Máy chủ của `bf server`: giao diện web tĩnh, /ui/* (cookie phiên), /v1/* (token) và WebSocket CDP.
// Err là cả phản hồi HTTP hoàn chỉnh (trả thẳng cho client), nên cố ý lớn.
#![allow(clippy::result_large_err)]
use crate::server::{self, host_allowed, ApiServer, ApiServerOptions};
use crate::webauth::{self, LoginLimiter, Sessions};
use bf_core::Core;
use futures_util::StreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::{Method, Request, Response};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinSet;

pub type Body = BoxBody<Bytes, std::io::Error>;

const MAX_JSON: usize = 6_000_000;
const MAX_UPLOAD: usize = 50 * 1024 * 1024;
const MAX_LOGIN: usize = 4096;
const MAX_PASSWORD_CHARS: usize = 1024;
const SESSION_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// Giữ nguyên - . _ khi mã hoá phần trăm tên file (RFC 5987).
const FILENAME_SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_');
const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'";
const NO_UI: &str = "<!doctype html><meta charset=utf-8><title>Browser Fingerprint</title><p>Bản build này không kèm giao diện web.</p>";

/// Nguồn file tĩnh của giao diện web.
pub trait WebAssets: Send + Sync {
    /// path không có "/" đầu; "" là index.html. Trả (nội dung, content-type).
    fn get(&self, path: &str) -> Option<(Cow<'static, [u8]>, &'static str)>;
}

/// Không kèm giao diện: chỉ trả một trang HTML ngắn.
pub struct NoAssets;
impl WebAssets for NoAssets {
    fn get(&self, path: &str) -> Option<(Cow<'static, [u8]>, &'static str)> {
        matches!(path, "" | "index.html").then(|| (Cow::Borrowed(NO_UI.as_bytes()), "text/html; charset=utf-8"))
    }
}

pub struct WebServerOptions {
    pub core: Arc<Core>,
    pub token: String,
    pub port: Option<u16>,
    pub public_host: Option<String>,
    pub data_dir: PathBuf,
    pub assets: Arc<dyn WebAssets>,
}

/// Tin nội bộ cho SSE: tiến độ cài nhân, hoặc "đã đổi" sau khi cài xong.
#[derive(Clone, Copy)]
pub(crate) enum Internal {
    Progress(u64, u64),
    Change,
}

pub(crate) struct WebShared {
    pub(crate) v1: Arc<server::Shared>,
    pub(crate) core: Arc<Core>,
    pub(crate) port: u16,
    pub(crate) public_host: Option<String>,
    pub(crate) data_dir: PathBuf,
    pub(crate) assets: Arc<dyn WebAssets>,
    pub(crate) sessions: Sessions,
    pub(crate) limiter: LoginLimiter,
    /// Giới hạn số lần băm argon2 chạy đồng thời (tránh cạn RAM/CPU khi bị dội đăng nhập).
    pub(crate) login_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) internal: broadcast::Sender<Internal>,
    /// Số đường hầm CDP chạy đồng thời tối đa.
    pub(crate) cdp_slots: Arc<tokio::sync::Semaphore>,
    /// Đặt thành true khi máy chủ đóng để mọi đường hầm CDP dừng theo.
    pub(crate) cdp_shutdown: tokio::sync::watch::Sender<bool>,
}

pub(crate) fn full(b: impl Into<Bytes>) -> Body {
    Full::new(b.into()).map_err(|never| match never {}).boxed()
}

fn json_resp(status: u16, v: &Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json; charset=utf-8")
        .header("cache-control", "no-store")
        .body(full(serde_json::to_vec(v).unwrap_or_default()))
        .unwrap()
}

pub(crate) fn err(status: u16, msg: &str) -> Response<Body> {
    json_resp(status, &json!({ "error": msg }))
}

fn client_ip(req: &Request<Incoming>, peer: SocketAddr) -> IpAddr {
    if peer.ip().is_loopback() {
        let fwd = req.headers().get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|s| s.rsplit(',').next()).and_then(|s| s.trim().parse().ok());
        if let Some(ip) = fwd {
            return ip;
        }
    }
    peer.ip()
}

/// Đọc thân tối đa `max`. Quá giới hạn thì đọc bỏ phần còn lại (có trần và thời hạn) rồi báo 413,
/// tránh đóng kết nối khi bên kia còn gửi làm mất phản hồi.
async fn read_limited(req: Request<Incoming>, max: usize, too_big: &str, drain: bool) -> Result<Bytes, Response<Body>> {
    const DRAIN_CAP: usize = 64 * 1024 * 1024;
    let mut body = req.into_body();
    let mut buf: Vec<u8> = Vec::new();
    let mut seen = 0usize;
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
            Some(Err(_)) if deadline.is_none() => return Err(err(400, "Thân yêu cầu không hợp lệ")),
            Some(Err(_)) => break,
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    seen += data.len();
                    if seen > max {
                        if !drain {
                            // Không đọc bỏ phần còn lại: trả 413 và đóng kết nối.
                            let mut r = err(413, too_big);
                            r.headers_mut().insert("connection", "close".parse().unwrap());
                            return Err(r);
                        }
                        if deadline.is_none() {
                            deadline = Some(tokio::time::Instant::now() + Duration::from_secs(10));
                            buf = Vec::new();
                        }
                        if seen > max + DRAIN_CAP {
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
        return Err(err(413, too_big));
    }
    Ok(Bytes::from(buf))
}

async fn read_json(req: Request<Incoming>, max: usize, too_big: &str, drain: bool) -> Result<Value, Response<Body>> {
    let bytes = read_limited(req, max, too_big, drain).await?;
    serde_json::from_slice(&bytes).map(crate::jsnum::normalize).map_err(|_| err(400, "JSON không hợp lệ"))
}

/// Chuyển yêu cầu CDP WebSocket sang bộ chuyển tiếp.
async fn cdp_dispatch(s: &Arc<WebShared>, req: Request<Incoming>) -> Response<Body> {
    crate::cdp_proxy::handle(s, req).await
}

fn is_cdp_upgrade(req: &Request<Incoming>, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    req.method() == Method::GET && parts.len() == 5 && parts[1] == "v1" && parts[2] == "profiles" && parts[4] == "cdp" && req.headers().contains_key("upgrade")
}

pub(crate) async fn handle(s: Arc<WebShared>, req: Request<Incoming>, peer: SocketAddr) -> Response<Body> {
    let host = req.headers().get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    if !host_allowed(host, s.port, s.public_host.as_deref()) {
        return err(403, "Host không hợp lệ");
    }
    let path = req.uri().path().to_string();
    if path.starts_with("/v1/") {
        if is_cdp_upgrade(&req, &path) {
            return cdp_dispatch(&s, req).await;
        }
        return server::handle(s.v1.clone(), req).await.map(|b| b.map_err(|never| match never {}).boxed());
    }
    if let Some(rest) = path.strip_prefix("/ui/") {
        return ui(s, req, peer, rest.to_string()).await;
    }
    static_file(&s, &req, &path)
}

fn static_file(s: &WebShared, req: &Request<Incoming>, path: &str) -> Response<Body> {
    let secure = |mut r: Response<Body>| {
        let h = r.headers_mut();
        h.insert("content-security-policy", CSP.parse().unwrap());
        h.insert("x-content-type-options", "nosniff".parse().unwrap());
        h.insert("referrer-policy", "no-referrer".parse().unwrap());
        r
    };
    if req.method() != Method::GET {
        return secure(err(405, "Phương thức không được hỗ trợ"));
    }
    let key = path.trim_start_matches('/');
    let found = s.assets.get(key).or_else(|| (!key.contains('.')).then(|| s.assets.get("")).flatten());
    match found {
        Some((data, ctype)) => secure(Response::builder().status(200).header("content-type", ctype).header("cache-control", "no-cache").body(full(data.into_owned())).unwrap()),
        None => secure(err(404, "Không tìm thấy")),
    }
}

fn session_ok(s: &WebShared, req: &Request<Incoming>) -> bool {
    let c = req.headers().get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("");
    webauth::cookie_value(c, webauth::SESSION_COOKIE).is_some_and(|id| s.sessions.check(id))
}

async fn ui(s: Arc<WebShared>, req: Request<Incoming>, peer: SocketAddr, route: String) -> Response<Body> {
    let method = req.method().clone();
    let password_set = webauth::password_set(&s.data_dir);
    if method == Method::GET && route == "session" {
        return json_resp(200, &json!({ "loggedIn": password_set && session_ok(&s, &req), "passwordSet": password_set }));
    }
    if method == Method::POST || method == Method::PUT {
        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok());
        if !webauth::origin_ok(origin, s.port, s.public_host.as_deref()) {
            return err(403, "Origin không hợp lệ");
        }
    }
    if !password_set {
        return err(503, "Chưa đặt mật khẩu: chạy bf server set-password");
    }
    if method == Method::POST && route == "login" {
        return login(s, req, peer).await;
    }
    if !session_ok(&s, &req) {
        return err(401, "Chưa đăng nhập");
    }
    let parts: Vec<&str> = route.split('/').collect();
    match (&method, parts.as_slice()) {
        (&Method::POST, ["logout"]) => logout(&s, &req),
        (&Method::POST, ["call"]) => call(&s, req).await,
        (&Method::GET, ["events"]) => events(&s),
        (&Method::POST, ["engine", "install"]) => engine_install(&s).await,
        (&Method::POST, ["extensions"]) => extension_upload(&s, req, None).await,
        (&Method::PUT, ["extensions", id]) => extension_upload(&s, req, Some(id.to_string())).await,
        (&Method::GET, ["profiles", id, "cookies.json"]) => cookies_download(&s, id).await,
        (&Method::GET, ["api-info"]) => api_info(&s),
        _ => err(404, "Không tìm thấy đường dẫn"),
    }
}

/// Số lần xác minh mật khẩu (argon2) chạy đồng thời tối đa.
const LOGIN_CONCURRENCY: usize = 4;
/// Chờ tối đa bao lâu để có chỗ xác minh mật khẩu.
const LOGIN_WAIT: Duration = Duration::from_secs(10);

/// Lấy một chỗ xác minh mật khẩu; None nếu quá thời gian chờ.
async fn acquire_login_slot(sem: &Arc<tokio::sync::Semaphore>, wait: Duration) -> Option<tokio::sync::OwnedSemaphorePermit> {
    tokio::time::timeout(wait, sem.clone().acquire_owned()).await.ok()?.ok()
}

async fn login(s: Arc<WebShared>, req: Request<Incoming>, peer: SocketAddr) -> Response<Body> {
    let ip = client_ip(&req, peer);
    let secure = req.headers().get("x-forwarded-proto").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("https"));
    // Giữ chỗ một lần thử nguyên tử TRƯỚC khi băm argon2, để các lần thử song song không cùng lọt qua.
    if !s.limiter.try_attempt(ip) {
        return err(429, "Sai mật khẩu quá nhiều lần, thử lại sau 15 phút");
    }
    let body = match read_json(req, MAX_LOGIN, "Nội dung quá lớn", false).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let password = body.get("password").and_then(Value::as_str).unwrap_or("").to_string();
    if password.chars().count() > MAX_PASSWORD_CHARS {
        return err(401, "Sai mật khẩu");
    }
    let Some(permit) = acquire_login_slot(&s.login_slots, LOGIN_WAIT).await else {
        return err(429, "Máy chủ đang bận, thử lại sau");
    };
    let dir = s.data_dir.clone();
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        webauth::verify_password(&dir, &password)
    })
    .await;
    match verified {
        Ok(Ok(true)) => {
            s.limiter.succeeded(ip);
            let id = s.sessions.create();
            let mut r = json_resp(200, &json!({}));
            r.headers_mut().insert("set-cookie", webauth::session_cookie(&id, secure).parse().unwrap());
            r
        }
        Ok(Ok(false)) => err(401, "Sai mật khẩu"),
        Ok(Err(m)) => err(500, &m),
        Err(_) => err(500, "Lỗi nội bộ"),
    }
}

fn logout(s: &WebShared, req: &Request<Incoming>) -> Response<Body> {
    let c = req.headers().get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("");
    if let Some(id) = webauth::cookie_value(c, webauth::SESSION_COOKIE) {
        s.sessions.remove(id);
    }
    let mut r = json_resp(200, &json!({}));
    r.headers_mut().insert("set-cookie", format!("{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0", webauth::SESSION_COOKIE).parse().unwrap());
    r
}

async fn call(s: &WebShared, req: Request<Incoming>) -> Response<Body> {
    let body = match read_json(req, MAX_JSON, "Nội dung quá lớn (tối đa 6 MB)", true).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (Some(method), args) = (body.get("method").and_then(Value::as_str), body.get("args").cloned().unwrap_or(json!([]))) else {
        return err(400, "Thân yêu cầu không hợp lệ");
    };
    let Some(args) = args.as_array() else { return err(400, "Thân yêu cầu không hợp lệ") };
    match crate::ipc::dispatch(&s.core, method, args.clone()).await {
        Ok(v) => json_resp(200, &json!({ "result": v })),
        Err(m) => err(400, &m),
    }
}

fn sse(event: &str, data: &str) -> Bytes {
    Bytes::from(format!("event: {event}\ndata: {data}\n\n"))
}

fn events(s: &WebShared) -> Response<Body> {
    // Đăng ký trước khi trả phản hồi để không lỡ tin nào sau đó.
    let core_rx = s.core.subscribe();
    let int_rx = s.internal.subscribe();
    let core_stream = futures_util::stream::unfold(core_rx, |mut rx| async move {
        match rx.recv().await {
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => Some((sse("change", "{}"), rx)),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    });
    let int_stream = futures_util::stream::unfold(int_rx, |mut rx| async move {
        match rx.recv().await {
            Ok(Internal::Progress(r, t)) => Some((sse("engine-progress", &format!("[{r},{t}]")), rx)),
            Ok(Internal::Change) | Err(broadcast::error::RecvError::Lagged(_)) => Some((sse("change", "{}"), rx)),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    });
    let ping = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(25), Duration::from_secs(25));
    let ping_stream = futures_util::stream::unfold(ping, |mut t| async move {
        t.tick().await;
        Some((Bytes::from_static(b": ping\n\n"), t))
    });
    let merged = futures_util::stream::select(futures_util::stream::select(core_stream, int_stream), ping_stream).map(|b| Ok::<_, std::io::Error>(Frame::data(b)));
    Response::builder()
        .status(200)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-store")
        .header("x-accel-buffering", "no")
        .body(BodyExt::boxed(StreamBody::new(merged)))
        .unwrap()
}

async fn engine_install(s: &WebShared) -> Response<Body> {
    let tx = s.internal.clone();
    let r = s
        .core
        .install_engine(move |r, t| {
            let _ = tx.send(Internal::Progress(r, t));
        })
        .await;
    match r {
        Ok(()) => {
            let _ = s.internal.send(Internal::Change);
            json_resp(200, &json!({}))
        }
        Err(e) => err(400, &e.to_string()),
    }
}

async fn extension_upload(s: &WebShared, req: Request<Incoming>, id: Option<String>) -> Response<Body> {
    let name = req.headers().get("x-file-name").map(|v| String::from_utf8_lossy(v.as_bytes()).to_lowercase()).unwrap_or_default();
    let suffix = if name.ends_with(".crx") {
        ".crx"
    } else if name.ends_with(".zip") {
        ".zip"
    } else {
        return err(400, "Tệp extension phải có đuôi .crx hoặc .zip");
    };
    let data = match read_limited(req, MAX_UPLOAD, "Tệp quá lớn (tối đa 50 MB)", true).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let tmp_dir = s.data_dir.join("tmp");
    let tmp = match std::fs::create_dir_all(&tmp_dir).and_then(|_| tempfile::Builder::new().suffix(suffix).tempfile_in(&tmp_dir)) {
        Ok(t) => t,
        Err(_) => return err(500, "Không tạo được tệp tạm"),
    };
    if tokio::fs::write(tmp.path(), &data).await.is_err() {
        return err(500, "Không ghi được tệp tạm");
    }
    // `tmp` được thả (xoá file) sau khi lõi xử lý xong, kể cả khi lỗi.
    let result = match &id {
        None => s.core.add_extension(tmp.path()).await.map(serde_json::to_value),
        Some(id) => s.core.update_extension_files(id, tmp.path()).await.map(serde_json::to_value),
    };
    drop(tmp);
    match result {
        Ok(Ok(v)) => json_resp(200, &crate::jsnum::normalize(v)),
        Ok(Err(e)) => err(500, &e.to_string()),
        Err(e) => err(400, &e.to_string()),
    }
}

async fn cookies_download(s: &WebShared, id: &str) -> Response<Body> {
    let (core, pid) = (s.core.clone(), id.to_string());
    let profile = tokio::task::spawn_blocking(move || core.get_profile(&pid)).await;
    let name = match profile {
        Ok(Ok(p)) => p.profile.name,
        _ => return err(404, "Không tìm thấy hồ sơ"),
    };
    let exported = match s.core.export_cookies(id).await {
        Ok(e) => e,
        Err(e) => return err(400, &e.to_string()),
    };
    let safe = crate::cli::safe_file_name(&name);
    let disposition = if safe.is_ascii() {
        format!("attachment; filename=\"cookies-{safe}.json\"")
    } else {
        let ascii: String = safe.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();
        let full_name = format!("cookies-{safe}.json");
        let enc = percent_encoding::utf8_percent_encode(&full_name, FILENAME_SET);
        format!("attachment; filename=\"cookies-{ascii}.json\"; filename*=UTF-8''{enc}")
    };
    Response::builder()
        .status(200)
        .header("content-type", "application/json")
        .header("content-disposition", disposition)
        .header("x-cookie-count", exported.count.to_string())
        .header("cache-control", "no-store")
        .body(full(exported.json))
        .unwrap()
}

fn api_info(s: &WebShared) -> Response<Body> {
    json_resp(
        200,
        &json!({
            "port": s.port,
            "publicUrl": s.public_host.as_ref().map(|h| format!("https://{h}")),
            "tokenPath": crate::token::token_path(&s.data_dir).to_string_lossy(),
        }),
    )
}

pub async fn start_web_server(opts: WebServerOptions) -> Result<ApiServer, String> {
    let wanted = opts.port.unwrap_or(crate::token::DEFAULT_PORT);
    let listener = TcpListener::bind(("127.0.0.1", wanted)).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            format!("Cổng {wanted} đang được dùng bởi chương trình khác")
        } else {
            "Không mở được cổng cho máy chủ".to_string()
        }
    })?;
    let addr = listener.local_addr().map_err(|_| "Không mở được cổng cho máy chủ".to_string())?;
    let port = addr.port();
    let public_host = opts.public_host.map(|h| h.to_lowercase());
    let on_error: Arc<dyn Fn(server::ErrorInfo) + Send + Sync> = Arc::new(|e| eprintln!("[api] lỗi 500: {} {} ({})", e.method, e.route, e.name));
    let v1 = server::shared(
        ApiServerOptions { core: Arc::new(crate::core_impl::CoreApi(opts.core.clone())), token: opts.token, port: Some(port), on_error: Some(on_error), public_host: public_host.clone() },
        port,
    );
    let shared = Arc::new(WebShared {
        v1,
        core: opts.core,
        port,
        public_host,
        data_dir: opts.data_dir,
        assets: opts.assets,
        sessions: Sessions::new(SESSION_TTL),
        limiter: LoginLimiter::new(5, Duration::from_secs(15 * 60)),
        login_slots: Arc::new(tokio::sync::Semaphore::new(LOGIN_CONCURRENCY)),
        internal: broadcast::channel(64).0,
        cdp_slots: Arc::new(tokio::sync::Semaphore::new(crate::cdp_proxy::MAX_PROXIES)),
        cdp_shutdown: tokio::sync::watch::channel(false).0,
    });
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut conns = JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, peer)) = accepted else {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    };
                    let s = shared.clone();
                    conns.spawn(async move {
                        let svc = hyper::service::service_fn(move |req| {
                            let s = s.clone();
                            async move { Ok::<_, std::convert::Infallible>(handle(s, req, peer).await) }
                        });
                        let _ = hyper::server::conn::http1::Builder::new()
                            .timer(hyper_util::rt::TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(60))
                            .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                            .with_upgrades()
                            .await;
                    });
                }
                Some(_) = conns.join_next(), if !conns.is_empty() => {}
            }
        }
        conns.abort_all();
        while conns.join_next().await.is_some() {}
        // Các đường hầm CDP đã nâng cấp nằm ngoài `conns`, phải báo dừng riêng.
        shared.cdp_shutdown.send_replace(true);
    });
    Ok(ApiServer::from_parts(port, addr.ip().to_string(), stop_tx, task))
}

#[cfg(test)]
mod login_slot_tests {
    use super::*;

    #[tokio::test]
    async fn login_slots_are_bounded() {
        let sem = Arc::new(tokio::sync::Semaphore::new(2));
        let a = acquire_login_slot(&sem, Duration::from_millis(50)).await;
        let b = acquire_login_slot(&sem, Duration::from_millis(50)).await;
        assert!(a.is_some() && b.is_some());
        assert!(acquire_login_slot(&sem, Duration::from_millis(50)).await.is_none(), "chỗ thứ 3 phải bị từ chối");
        drop(a);
        assert!(acquire_login_slot(&sem, Duration::from_millis(50)).await.is_some());
    }
}
