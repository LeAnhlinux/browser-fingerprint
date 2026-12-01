//! Máy chủ MCP qua stdio. Dịch từ packages/api/src/mcp.ts và mcp-main.ts.
use crate::client::{client_from_env, ApiClient, ApiError};
use crate::jsnum::normalize;
use crate::token::{mcp_files_dir, normalize_lexical};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const INSTRUCTIONS: &str = "Điều khiển app Browser Fingerprint đang mở trên máy này: quản lý hồ sơ trình duyệt tách biệt, khởi động để lấy địa chỉ CDP, nhập và xuất cookie qua file. App phải đang mở. Kết quả của công cụ không bao giờ chứa giá trị cookie; cookie chỉ đi qua file trong một thư mục cố định.";

/// Giới hạn của lõi app cho văn bản cookie; đọc quá mức này là vô ích.
pub const MAX_COOKIE_FILE_BYTES: u64 = 5_000_000;

fn io_err(m: &str) -> std::io::Error {
    std::io::Error::other(m.to_string())
}

/// Đọc file cookie do mô hình chỉ định (đầu vào không tin cậy): chỉ file thường, không quá giới hạn.
/// stat trước khi mở để không chạm vào FIFO/thiết bị; mở với O_NONBLOCK phòng file bị thay giữa chừng;
/// kiểm lại trên handle đã mở và đọc có chặn trên.
pub async fn read_cookie_file(path: &Path) -> std::io::Result<String> {
    let before = tokio::fs::metadata(path).await?;
    if !before.is_file() {
        return Err(io_err("not a regular file"));
    }
    if before.len() > MAX_COOKIE_FILE_BYTES {
        return Err(io_err("file too large"));
    }
    let mut opts = tokio::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NONBLOCK);
    let file = opts.open(path).await?;
    if !file.metadata().await?.is_file() {
        return Err(io_err("not a regular file"));
    }
    let mut buf = Vec::new();
    file.take(MAX_COOKIE_FILE_BYTES + 1).read_to_end(&mut buf).await?;
    if buf.len() as u64 > MAX_COOKIE_FILE_BYTES {
        return Err(io_err("file too large"));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Lỗi do người gọi công cụ hoặc do app: thành kết quả isError; mọi lỗi khác không lộ chi tiết.
#[derive(Debug)]
enum Fail {
    Tool(String),
    Api(ApiError),
    /// Lỗi lập trình: thông báo không bao giờ ra ngoài.
    Internal,
}
impl From<ApiError> for Fail {
    fn from(e: ApiError) -> Fail {
        Fail::Api(e)
    }
}
fn tool_err(m: impl Into<String>) -> Fail {
    Fail::Tool(m.into())
}

type Args = Map<String, Value>;

fn str_arg<'a>(args: &'a Args, key: &str) -> Result<&'a str, Fail> {
    match args.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s),
        _ => Err(tool_err(format!("Thiếu tham số: {key}"))),
    }
}

const BAD_FILE_NAME: &str = "fileName không hợp lệ: chỉ là tên file (1-100 ký tự gồm chữ, số, dấu chấm, gạch ngang, gạch dưới), không bắt đầu hoặc kết thúc bằng dấu chấm, không phải đường dẫn";

/// Tên thiết bị của Windows: mở "NUL.json" hay "con" không tạo file mà ghi vào thiết bị.
fn is_windows_device(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let rest = ["con", "prn", "aux", "nul"].iter().find_map(|d| lower.strip_prefix(d)).or_else(|| {
        ["com", "lpt"].iter().find_map(|d| lower.strip_prefix(d).and_then(|r| r.strip_prefix(|c: char| c.is_ascii_digit())))
    });
    rest.is_some_and(|r| r.is_empty() || r.starts_with('.'))
}

/// Tên file do mô hình đưa (không tin cậy): chỉ một thành phần đơn giản, không bao giờ thoát được khỏi thư mục.
fn file_name_arg(args: &Args) -> Result<&str, Fail> {
    let name = str_arg(args, "fileName")?;
    let chars_ok = (1..=100).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    if !chars_ok || name.starts_with('.') || name.ends_with('.') || is_windows_device(name) {
        return Err(tool_err(BAD_FILE_NAME));
    }
    Ok(name)
}

/// Tạo thư mục file của MCP (0700) nếu chưa có, và siết quyền nếu đã có.
async fn ensure_files_dir(dir: &Path) -> Result<(), Fail> {
    let run = async {
        let mut b = tokio::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        b.mode(0o700);
        b.create(dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).await?;
        }
        // Windows: bảo vệ dựa vào ACL, chmod không đổi ACL (như token.rs).
        Ok::<(), std::io::Error>(())
    };
    run.await.map_err(|_| tool_err(format!("Không chuẩn bị được thư mục file của MCP: {}", dir.display())))
}

fn id_prop() -> Value {
    json!({ "type": "string", "description": "Mã hồ sơ (trường id trong kết quả list_profiles)" })
}

fn profile_props() -> Map<String, Value> {
    let v = json!({
        "name": { "type": "string", "description": "Tên hồ sơ" },
        "groupId": { "type": ["string", "null"], "description": "Mã nhóm (xem list_groups); null để bỏ nhóm" },
        "proxyId": { "type": ["string", "null"], "description": "Mã proxy (xem list_proxies); null để không dùng proxy" },
        "timezone": { "type": "string", "description": "Múi giờ IANA, ví dụ America/New_York; nên khớp vùng của proxy" },
        "lang": { "type": "string", "description": "Ngôn ngữ giao diện, ví dụ en-US" },
        "acceptLang": { "type": "string", "description": "Giá trị Accept-Language, ví dụ en-US,en" },
        "notes": { "type": "string", "description": "Ghi chú tự do" }
    });
    match v {
        Value::Object(o) => o,
        _ => unreachable!(),
    }
}

const PROFILE_KEYS: [&str; 7] = ["name", "groupId", "proxyId", "timezone", "lang", "acceptLang", "notes"];

fn profile_fields(args: &Args, skip: &[&str]) -> Result<Value, Fail> {
    let mut fields = Map::new();
    for (key, value) in args {
        if skip.contains(&key.as_str()) {
            continue;
        }
        if !PROFILE_KEYS.contains(&key.as_str()) {
            // slice(0, 50) của JS đếm theo đơn vị UTF-16.
            let units: Vec<u16> = key.encode_utf16().take(50).collect();
            return Err(tool_err(format!("Tham số không được hỗ trợ: {}", String::from_utf16_lossy(&units))));
        }
        fields.insert(key.clone(), value.clone());
    }
    Ok(Value::Object(fields))
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub annotations: Option<Value>,
}

fn tool(name: &'static str, description: &'static str, input_schema: Value, annotations: Option<Value>) -> Tool {
    Tool { name, description, input_schema, annotations }
}

fn id_only() -> Value {
    json!({ "type": "object", "properties": { "id": id_prop() }, "required": ["id"], "additionalProperties": false })
}

fn empty_schema() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub fn tools() -> Vec<Tool> {
    let read_only = || Some(json!({ "readOnlyHint": true }));
    let mut update_props = Map::new();
    update_props.insert("id".into(), id_prop());
    update_props.extend(profile_props());
    vec![
        tool(
            "list_profiles",
            "Liệt kê các hồ sơ trình duyệt, kèm trạng thái chạy và địa chỉ CDP nếu đang chạy. Lọc theo tên hoặc theo nhóm.",
            json!({
                "type": "object",
                "properties": { "search": { "type": "string", "description": "Chuỗi cần có trong tên" }, "groupId": { "type": ["string", "null"], "description": "Mã nhóm; null để lấy hồ sơ chưa gán nhóm" } },
                "additionalProperties": false
            }),
            read_only(),
        ),
        tool("get_profile", "Xem đầy đủ một hồ sơ: dấu vân tay, proxy, nhóm, extension và trạng thái chạy.", id_only(), read_only()),
        tool(
            "create_profile",
            "Tạo một hồ sơ trình duyệt mới với dấu vân tay ngẫu nhiên cố định. Chỉ cần tên; các trường khác mặc định theo máy.",
            json!({ "type": "object", "properties": profile_props(), "required": ["name"], "additionalProperties": false }),
            None,
        ),
        tool(
            "update_profile",
            "Sửa một hồ sơ. Chỉ các trường được nêu mới đổi; dấu vân tay (seed) không đổi được.",
            json!({ "type": "object", "properties": update_props, "required": ["id"], "additionalProperties": false }),
            None,
        ),
        tool(
            "delete_profile",
            "Xoá vĩnh viễn một hồ sơ cùng toàn bộ dữ liệu trình duyệt của nó (cookie, phiên đăng nhập, dữ liệu extension). Không khôi phục được. Hồ sơ phải đang dừng.",
            id_only(),
            Some(json!({ "destructiveHint": true })),
        ),
        tool(
            "start_profile",
            "Khởi động trình duyệt của một hồ sơ (qua proxy của nó nếu có) và trả về cdpUrl để nối Playwright/Puppeteer. Đang chạy rồi thì trả phiên hiện có. Lưu ý: cdpUrl cho toàn quyền điều khiển trình duyệt đó, kể cả đọc cookie của nó.",
            json!({
                "type": "object",
                "properties": { "id": id_prop(), "headless": { "type": "boolean", "description": "true để chạy không cửa sổ" } },
                "required": ["id"],
                "additionalProperties": false
            }),
            None,
        ),
        tool("stop_profile", "Dừng trình duyệt của một hồ sơ. Hồ sơ không chạy thì không làm gì.", id_only(), None),
        tool(
            "import_cookies",
            "Nhập cookie vào một hồ sơ từ một file (JSON kiểu extension cookie hoặc Netscape cookies.txt) nằm trong thư mục file của MCP; chỉ nhận tên file, không nhận đường dẫn. Kết quả là số cookie đã nhập, không có giá trị cookie.",
            json!({
                "type": "object",
                "properties": { "id": id_prop(), "fileName": { "type": "string", "description": "Tên file cookie trong thư mục file của MCP (1-100 ký tự: chữ, số, ., -, _; không bắt đầu bằng dấu chấm)" } },
                "required": ["id", "fileName"],
                "additionalProperties": false
            }),
            None,
        ),
        tool(
            "export_cookies",
            "Xuất cookie của một hồ sơ ra một file JSON mới trong thư mục file của MCP (chỉ chủ máy đọc được), chỉ nhận tên file; trả về số lượng và đường dẫn đầy đủ. File đã có thì không ghi đè. Kết quả không chứa giá trị cookie, nhưng file tương đương mật khẩu.",
            json!({
                "type": "object",
                "properties": { "id": id_prop(), "fileName": { "type": "string", "description": "Tên file sẽ tạo trong thư mục file của MCP (1-100 ký tự: chữ, số, ., -, _; không bắt đầu bằng dấu chấm); file không được tồn tại sẵn" } },
                "required": ["id", "fileName"],
                "additionalProperties": false
            }),
            None,
        ),
        tool("list_groups", "Liệt kê các nhóm hồ sơ (mã và tên) để dùng làm groupId khi tạo hoặc lọc hồ sơ.", empty_schema(), read_only()),
        tool(
            "list_proxies",
            "Liệt kê các proxy đã lưu kèm kết quả kiểm tra gần nhất (IP, quốc gia, múi giờ). Không bao giờ trả mật khẩu proxy.",
            empty_schema(),
            read_only(),
        ),
        tool(
            "check_proxy",
            "Kiểm tra một proxy còn sống không bằng cách gửi một request tra IP qua chính nó; trả về IP, quốc gia và múi giờ.",
            json!({ "type": "object", "properties": { "id": { "type": "string", "description": "Mã proxy (xem list_proxies)" } }, "required": ["id"], "additionalProperties": false }),
            None,
        ),
        tool(
            "captcha_balance",
            "Xem số dư tài khoản CapMonster Cloud (USD). API key được nhập trong app (Cài đặt → CapMonster), công cụ không bao giờ trả key.",
            empty_schema(),
            read_only(),
        ),
        tool(
            "solve_captcha",
            r#"Giải một captcha qua CapMonster Cloud (tốn tiền trong tài khoản CapMonster của người dùng) và trả về lời giải (token hoặc chữ) cùng chi phí. task theo đúng định dạng API createTask của CapMonster, ví dụ {"type":"RecaptchaV2Task","websiteURL":"...","websiteKey":"..."} hoặc TurnstileTask, ImageToTextTask..."#,
            json!({
                "type": "object",
                "properties": {
                    "task": { "type": "object", "description": "Object task theo tài liệu CapMonster, bắt buộc có trường type" },
                    "timeoutSeconds": { "type": "integer", "description": "Thời gian chờ tối đa, 10-280 giây (mặc định 120)" }
                },
                "required": ["task"],
                "additionalProperties": false
            }),
            None,
        ),
    ]
}

pub fn tool_names() -> Vec<&'static str> {
    tools().iter().map(|t| t.name).collect()
}

fn fail(id: Option<&Value>, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id.cloned().map(normalize).unwrap_or(Value::Null), "error": { "code": code, "message": message } })
}

/// ToolError và ApiError mang thông báo dành cho người dùng; mọi lỗi khác không lộ chi tiết.
fn error_result(f: &Fail) -> Value {
    let text = match f {
        Fail::Tool(m) => m.as_str(),
        Fail::Api(e) => e.message.as_str(),
        Fail::Internal => "Lỗi nội bộ của MCP server",
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

pub struct McpHandler {
    pub client: ApiClient,
    /// Thư mục duy nhất (đường dẫn tuyệt đối) mà import_cookies và export_cookies được đọc và ghi.
    pub files_dir: PathBuf,
}

impl McpHandler {
    async fn import_cookies(&self, args: &Args) -> Result<Value, Fail> {
        let id = str_arg(args, "id")?;
        let path = self.files_dir.join(file_name_arg(args)?);
        ensure_files_dir(&self.files_dir).await?;
        let read = async {
            // Một liên kết trong thư mục không được dẫn việc đọc ra ngoài.
            if tokio::fs::symlink_metadata(&path).await?.is_symlink() {
                return Err(io_err("symlink"));
            }
            read_cookie_file(&path).await
        };
        let text = read.await.map_err(|_| tool_err(format!("Không đọc được file: {}", path.display())))?;
        Ok(self.client.import_cookies(id, &text).await?)
    }

    async fn export_cookies(&self, args: &Args) -> Result<Value, Fail> {
        let id = str_arg(args, "id")?;
        let path = self.files_dir.join(file_name_arg(args)?);
        ensure_files_dir(&self.files_dir).await?;
        // Giữ chỗ đích TRƯỚC khi xuất (có thể mở một trình duyệt ẩn): create_new thất bại nếu đã có gì ở đó,
        // kể cả liên kết; 0600 vì file cookie chỉ chủ máy được đọc.
        let mut opts = tokio::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut file = opts.open(&path).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                tool_err(format!("File đã tồn tại, hãy chọn tên khác: {}", path.display()))
            } else {
                tool_err(format!("Không ghi được file: {}", path.display()))
            }
        })?;
        let work = async {
            let out = self.client.export_cookies(id).await?;
            let write_fail = || tool_err(format!("Không ghi được file: {}", path.display()));
            let cookies = out.get("cookies").cloned().ok_or_else(write_fail)?;
            let text = serde_json::to_string_pretty(&normalize(cookies)).map_err(|_| write_fail())?;
            file.write_all(text.as_bytes()).await.map_err(|_| write_fail())?;
            file.flush().await.map_err(|_| write_fail())?;
            let mut res = Map::new();
            if let Some(c) = out.get("count") {
                res.insert("count".into(), c.clone());
            }
            res.insert("filePath".into(), json!(path.to_string_lossy()));
            Ok::<Value, Fail>(Value::Object(res))
        };
        let result = work.await;
        drop(file);
        if result.is_err() {
            let _ = tokio::fs::remove_file(&path).await;
        }
        result
    }

    async fn run(&self, name: &str, args: &Args) -> Result<Value, Fail> {
        let c = &self.client;
        Ok(match name {
            "list_profiles" => {
                let search = args.get("search").and_then(Value::as_str);
                let group = match args.get("groupId") {
                    Some(Value::String(s)) => Some(Some(s.as_str())),
                    Some(Value::Null) => Some(None),
                    _ => None,
                };
                c.list_profiles(search, group).await?
            }
            "get_profile" => c.get_profile(str_arg(args, "id")?).await?,
            "create_profile" => {
                str_arg(args, "name")?;
                c.create_profile(&profile_fields(args, &[])?).await?
            }
            "update_profile" => {
                let id = str_arg(args, "id")?;
                c.update_profile(id, &profile_fields(args, &["id"])?).await?
            }
            "delete_profile" => c.delete_profile(str_arg(args, "id")?).await?,
            "start_profile" => {
                let headless = match args.get("headless") {
                    None => None,
                    Some(Value::Bool(b)) => Some(*b),
                    Some(_) => return Err(tool_err("Tham số headless phải là true hoặc false")),
                };
                c.start_profile(str_arg(args, "id")?, headless).await?
            }
            "stop_profile" => c.stop_profile(str_arg(args, "id")?).await?,
            "import_cookies" => self.import_cookies(args).await?,
            "export_cookies" => self.export_cookies(args).await?,
            "list_groups" => c.list_groups().await?,
            "list_proxies" => c.list_proxies().await?,
            "check_proxy" => c.check_proxy(str_arg(args, "id")?).await?,
            "captcha_balance" => c.captcha_balance().await?,
            "solve_captcha" => {
                let Some(task @ Value::Object(_)) = args.get("task") else { return Err(tool_err("Thiếu tham số: task (đối tượng)")) };
                let ms = match args.get("timeoutSeconds") {
                    None => None,
                    Some(Value::Number(n)) => match n.as_f64() {
                        Some(f) if f.is_finite() && f.fract() == 0.0 => Some((f * 1000.0).max(0.0) as u64),
                        _ => return Err(tool_err("timeoutSeconds phải là số nguyên")),
                    },
                    Some(_) => return Err(tool_err("timeoutSeconds phải là số nguyên")),
                };
                c.solve_captcha(task, ms).await?
            }
            _ => unreachable!("tên công cụ đã được kiểm tra"),
        })
    }

    /// Xử lý một thông điệp JSON-RPC; `None` khi không được trả lời (thông báo hoặc phản hồi gửi cho mình).
    pub async fn handle(&self, message: Value) -> Option<Value> {
        let Some(msg) = message.as_object() else { return Some(fail(None, -32600, "Invalid Request")) };
        let id = msg.get("id");
        let method = msg.get("method");
        // Phản hồi gửi cho mình (không có method): bỏ qua.
        if method.is_none() && (msg.contains_key("result") || msg.contains_key("error")) {
            return None;
        }
        let (true, Some(Value::String(method))) = (msg.get("jsonrpc") == Some(&json!("2.0")), method) else {
            return Some(fail(id, -32600, "Invalid Request"));
        };
        // Thông báo (không có id) không bao giờ được trả lời.
        let id = id?;
        let ok = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": normalize(id.clone()), "result": result }));
        let params = msg.get("params").and_then(Value::as_object);

        match method.as_str() {
            "initialize" => {
                let wanted = params.and_then(|p| p.get("protocolVersion")).and_then(Value::as_str);
                let version = wanted.filter(|w| PROTOCOLS.contains(w)).unwrap_or(PROTOCOLS[0]);
                ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "browser-fingerprint", "version": "0.1.0" },
                    "instructions": INSTRUCTIONS
                }))
            }
            "ping" => ok(json!({})),
            "tools/list" => {
                let list: Vec<Value> = tools()
                    .into_iter()
                    .map(|t| {
                        let mut o = Map::new();
                        o.insert("name".into(), json!(t.name));
                        o.insert("description".into(), json!(t.description));
                        o.insert("inputSchema".into(), t.input_schema);
                        if let Some(a) = t.annotations {
                            o.insert("annotations".into(), a);
                        }
                        Value::Object(o)
                    })
                    .collect();
                ok(json!({ "tools": list }))
            }
            "tools/call" => {
                let name = params.and_then(|p| p.get("name")).and_then(Value::as_str).filter(|n| tool_names().contains(n));
                let (Some(name), Some(params)) = (name, params) else { return Some(fail(Some(id), -32602, "Unknown tool")) };
                let outcome = match params.get("arguments") {
                    None => self.run(name, &Map::new()).await,
                    Some(Value::Object(a)) => self.run(name, a).await,
                    Some(_) => Err(tool_err("arguments phải là một đối tượng")),
                };
                ok(match outcome {
                    Ok(v) => match serde_json::to_string_pretty(&normalize(v)) {
                        Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                        Err(_) => error_result(&Fail::Internal),
                    },
                    Err(f) => error_result(&f),
                })
            }
            _ => Some(fail(Some(id), -32601, "Method not found")),
        }
    }
}

/// Mỗi dòng vào là một thông điệp, mỗi phản hồi một dòng ra; xử lý tuần tự để phản hồi ra đúng thứ tự yêu cầu.
pub async fn serve_stdio<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(h: &McpHandler, mut input: R, mut output: W) -> std::io::Result<()> {
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if input.read_until(b'\n', &mut raw).await? == 0 {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&raw).into_owned();
        // Như readline của Node, \r cũng ngắt dòng.
        for part in text.split('\r') {
            let line = part.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            if line.is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(line) {
                Ok(m) => h.handle(m).await,
                Err(_) => Some(fail(None, -32700, "Parse error")),
            };
            if let Some(r) = reply {
                output.write_all(format!("{r}\n").as_bytes()).await?;
                output.flush().await?;
            }
        }
    }
}

/// Điểm vào của `bf mcp`. stdout chỉ dành cho giao thức; mọi thông báo khác ra stderr.
pub async fn main_stdio(env: &dyn Fn(&str) -> Option<String>) -> i32 {
    let setup = client_from_env(env).and_then(|client| Ok(McpHandler { client, files_dir: normalize_lexical(&mcp_files_dir(env)?) }));
    let handler = match setup {
        Ok(h) => h,
        Err(e) => {
            eprintln!("browser-fingerprint MCP: {e}");
            return 1;
        }
    };
    match serve_stdio(&handler, tokio::io::BufReader::new(tokio::io::stdin()), tokio::io::stdout()).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("browser-fingerprint MCP: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_errors_do_not_leak() {
        let r = error_result(&Fail::Internal);
        assert_eq!(r["isError"], true);
        assert_eq!(r["content"][0]["text"], "Lỗi nội bộ của MCP server");
    }

    #[test]
    fn windows_device_names() {
        for n in ["con", "NUL.json", "com1.txt", "LPT9", "aux.x.y"] {
            assert!(is_windows_device(n), "{n}");
        }
        for n in ["console.json", "a..b", "com10", "comx", "nulx", "com"] {
            assert!(!is_windows_device(n), "{n}");
        }
    }
}
