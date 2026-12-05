//! Lệnh `bf`. Dịch từ packages/api/src/cli.ts.
use crate::client::{ApiClient, ApiError};
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

#[async_trait]
pub trait CliIo: Send + Sync {
    fn out(&self, line: &str);
    fn err(&self, line: &str);
    async fn read_file(&self, path: &str) -> std::io::Result<String>;
    async fn write_file(&self, path: &str, data: &str) -> std::io::Result<()>;
}

pub const USAGE: &str = r#"Cách dùng: bf <lệnh> [tuỳ chọn]

  info
  list [--search <chuỗi>] [--group <mã nhóm|none>]
  show <mã hồ sơ>
  create <tên> [--group <mã|none>] [--proxy <mã|none>] [--timezone <tz>] [--lang <tag>] [--accept-lang <ds>] [--notes <chuỗi>]
  update <mã hồ sơ> [--name <tên>] [các tuỳ chọn như create]
  delete <mã hồ sơ>
  start <mã hồ sơ> [--headless]      in địa chỉ CDP (ws://...) của trình duyệt
  stop <mã hồ sơ>
  cookies export <mã hồ sơ> [-o <file>]   không có -o thì in phiên đăng nhập ra màn hình (stdout)
  cookies import <mã hồ sơ> <file>
  groups
  proxies
  proxy check <mã proxy>
  captcha balance                    số dư CapMonster (key nhập trong app: Cài đặt → CapMonster)
  captcha solve <task JSON|@file> [--timeout <giây>]
                                     giải captcha qua CapMonster; task theo tài liệu API CapMonster,
                                     ví dụ '{"type":"TurnstileTask","websiteURL":"...","websiteKey":"..."}'
  mcp                                chạy máy chủ MCP qua stdio (cho Claude Desktop, Cursor...)

Tuỳ chọn chung: --json (in JSON), -h/--help
App Browser Fingerprint phải đang mở. Biến môi trường: BF_API_PORT, BF_API_TOKEN_FILE (để trống thì tự nhận bản beta theo vị trí file bf)."#;

enum CliError {
    Usage(String),
    Api(ApiError),
}
impl From<ApiError> for CliError {
    fn from(e: ApiError) -> Self {
        CliError::Api(e)
    }
}
fn usage(m: impl Into<String>) -> CliError {
    CliError::Usage(m.into())
}

enum Val {
    Flag,
    Str(String),
}
type Values = HashMap<&'static str, Val>;

/// (tên dài, tên ngắn, là chuỗi)
const OPTIONS: &[(&str, Option<char>, bool)] = &[
    ("json", None, false),
    ("help", Some('h'), false),
    ("headless", None, false),
    ("search", None, true),
    ("group", None, true),
    ("proxy", None, true),
    ("name", None, true),
    ("timezone", None, true),
    ("lang", None, true),
    ("accept-lang", None, true),
    ("notes", None, true),
    ("output", Some('o'), true),
    ("timeout", None, true),
];

fn bad() -> CliError {
    usage("Tuỳ chọn không hợp lệ")
}

/// Giống `parseArgs({ strict: true, allowPositionals: true })` của Node.
fn parse_args(argv: &[String]) -> Result<(Values, Vec<String>), CliError> {
    let mut values = Values::new();
    let mut positionals = Vec::new();
    // Giá trị của tuỳ chọn chuỗi ở arg kế: không được trông như một tuỳ chọn.
    let next_value = |i: &mut usize| -> Result<String, CliError> {
        *i += 1;
        match argv.get(*i) {
            Some(v) if !(v.chars().count() > 1 && v.starts_with('-')) => Ok(v.clone()),
            _ => Err(bad()),
        }
    };
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--" {
            positionals.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if let Some(rest) = a.strip_prefix("--") {
            let (name, inline) = match rest.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (rest, None),
            };
            let &(key, _, is_str) = OPTIONS.iter().find(|o| o.0 == name).ok_or_else(bad)?;
            if is_str {
                let v = match inline {
                    Some(v) => v,
                    None => next_value(&mut i)?,
                };
                values.insert(key, Val::Str(v));
            } else {
                if inline.is_some() {
                    return Err(bad());
                }
                values.insert(key, Val::Flag);
            }
        } else if a.len() > 1 && a.starts_with('-') {
            let chars: Vec<char> = a[1..].chars().collect();
            let mut k = 0;
            while k < chars.len() {
                let &(key, _, is_str) = OPTIONS.iter().find(|o| o.1 == Some(chars[k])).ok_or_else(bad)?;
                if is_str {
                    let rest: String = chars[k + 1..].iter().collect();
                    let v = if rest.is_empty() { next_value(&mut i)? } else { rest };
                    values.insert(key, Val::Str(v));
                    break;
                }
                values.insert(key, Val::Flag);
                k += 1;
            }
        } else {
            positionals.push(a.clone());
        }
        i += 1;
    }
    Ok((values, positionals))
}

fn sv<'a>(v: &'a Values, k: &str) -> Option<&'a str> {
    match v.get(k) {
        Some(Val::Str(s)) => Some(s),
        _ => None,
    }
}
fn flag(v: &Values, k: &str) -> bool {
    matches!(v.get(k), Some(Val::Flag))
}

/// `none` nghĩa là bỏ gán (null).
fn reference<'a>(v: &'a Values, k: &str) -> Option<Option<&'a str>> {
    sv(v, k).map(|s| if s == "none" { None } else { Some(s) })
}

/// Chỉ các trường người dùng thực sự nêu trên dòng lệnh.
fn profile_fields(v: &Values) -> Map<String, Value> {
    let mut f = Map::new();
    if let Some(s) = sv(v, "name") {
        f.insert("name".into(), json!(s));
    }
    if let Some(r) = reference(v, "group") {
        f.insert("groupId".into(), json!(r));
    }
    if let Some(r) = reference(v, "proxy") {
        f.insert("proxyId".into(), json!(r));
    }
    if let Some(s) = sv(v, "timezone") {
        f.insert("timezone".into(), json!(s));
    }
    if let Some(s) = sv(v, "lang") {
        f.insert("lang".into(), json!(s));
    }
    if let Some(s) = sv(v, "accept-lang") {
        f.insert("acceptLang".into(), json!(s));
    }
    if let Some(s) = sv(v, "notes") {
        f.insert("notes".into(), json!(s));
    }
    f
}

/// Như `${x}` của JS: chuỗi không có dấu nháy.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => crate::jsnum::number_text(n),
        other => other.to_string(),
    }
}

fn profile_line(p: &Value) -> String {
    let run = &p["run"];
    let status = if run.is_null() {
        "sẵn sàng"
    } else if run["headless"].as_bool() == Some(true) {
        "đang chạy ẩn"
    } else {
        "đang chạy"
    };
    format!("{}\t{}\t{}", text(&p["id"]), text(&p["name"]), status)
}

fn proxy_line(x: &Value) -> String {
    let status = match x["lastStatus"].as_str() {
        Some("ok") => {
            let mut parts = vec!["sống".to_string()];
            for k in ["lastIp", "lastCountry", "lastTimezone"] {
                if let Some(s) = x[k].as_str().filter(|s| !s.is_empty()) {
                    parts.push(s.to_string());
                }
            }
            parts.join(" · ")
        }
        Some("fail") => format!("lỗi: {}", x["lastError"].as_str().unwrap_or("không rõ")),
        _ => "chưa kiểm tra".to_string(),
    };
    format!("{}\t{}://{}:{}\t{}", text(&x["id"]), text(&x["protocol"]), text(&x["host"]), text(&x["port"]), status)
}

fn need(args: &[String], count: usize) -> Result<(), CliError> {
    if args.len() != count {
        return Err(usage("Sai số tham số"));
    }
    Ok(())
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

async fn read_input(io: &dyn CliIo, path: &str) -> Result<String, CliError> {
    io.read_file(path).await.map_err(|_| ApiError { message: format!("Không đọc được file {path}"), status: 0 }.into())
}

async fn dispatch(positionals: &[String], v: &Values, client: &ApiClient, io: &dyn CliIo) -> Result<(), CliError> {
    let json_out = flag(v, "json");
    let print = |value: &Value| io.out(&serde_json::to_string_pretty(&crate::jsnum::normalize(value.clone())).unwrap_or_default());
    // run_cli đã loại trường hợp rỗng; get() chỉ để không bao giờ panic.
    let Some(command) = positionals.first().map(String::as_str) else {
        return Err(usage("Thiếu lệnh"));
    };
    let args = &positionals[1..];

    match command {
        "info" => {
            need(args, 0)?;
            let info = client.info().await?;
            if json_out {
                print(&info);
                return Ok(());
            }
            io.out(&format!("Nhân: {} ({})", text(&info["engineVersion"]), if info["engineInstalled"].as_bool() == Some(true) { "đã cài" } else { "chưa cài" }));
            io.out(&format!("Hệ điều hành: {}", text(&info["hostPlatform"])));
            io.out(&format!("API: v{}", text(&info["apiVersion"])));
        }
        "list" => {
            need(args, 0)?;
            let profiles = client.list_profiles(sv(v, "search"), reference(v, "group")).await?;
            if json_out {
                print(&profiles);
            } else {
                for p in items(&profiles) {
                    io.out(&profile_line(p));
                }
            }
        }
        "show" => {
            need(args, 1)?;
            print(&client.get_profile(&args[0]).await?);
        }
        "create" => {
            need(args, 1)?;
            let mut fields = profile_fields(v);
            fields.insert("name".into(), json!(args[0]));
            let created = client.create_profile(&Value::Object(fields)).await?;
            if json_out {
                print(&created);
            } else {
                io.out(&text(&created["id"]));
            }
        }
        "update" => {
            need(args, 1)?;
            let fields = profile_fields(v);
            if fields.is_empty() {
                return Err(usage("Chưa nêu thay đổi nào"));
            }
            let updated = client.update_profile(&args[0], &Value::Object(fields)).await?;
            if json_out {
                print(&updated);
            } else {
                io.out(&profile_line(&updated));
            }
        }
        "delete" => {
            need(args, 1)?;
            client.delete_profile(&args[0]).await?;
            if json_out {
                print(&json!({"ok": true}));
            } else {
                io.out(&format!("Đã xoá {}", args[0]));
            }
        }
        "start" => {
            need(args, 1)?;
            let run = client.start_profile(&args[0], if flag(v, "headless") { Some(true) } else { None }).await?;
            if json_out {
                print(&run);
            } else {
                io.out(&text(&run["cdpUrl"]));
            }
        }
        "stop" => {
            need(args, 1)?;
            client.stop_profile(&args[0]).await?;
            if json_out {
                print(&json!({"ok": true}));
            } else {
                io.out(&format!("Đã dừng {}", args[0]));
            }
        }
        "cookies" => match args.first().map(String::as_str) {
            Some("export") => {
                need(args, 2)?;
                let r = client.export_cookies(&args[1]).await?;
                let Some(output) = sv(v, "output") else {
                    print(&r["cookies"]);
                    return Ok(());
                };
                let data = serde_json::to_string_pretty(&crate::jsnum::normalize(r["cookies"].clone())).unwrap_or_default();
                io.write_file(output, &data).await.map_err(|e| ApiError { message: e.to_string(), status: 0 })?;
                if json_out {
                    print(&json!({"count": r["count"], "file": output}));
                } else {
                    io.out(&format!("Đã lưu {} cookie vào {}", text(&r["count"]), output));
                }
            }
            Some("import") => {
                need(args, 3)?;
                let body = read_input(io, &args[2]).await?;
                let r = client.import_cookies(&args[1], &body).await?;
                if json_out {
                    print(&r);
                    return Ok(());
                }
                let errors = items(&r["errors"]);
                io.out(&format!(
                    "Đã nhập {} cookie; {} bị từ chối; bỏ qua {} cookie phiên; {} lỗi phân tích",
                    text(&r["imported"]),
                    text(&r["failed"]),
                    text(&r["sessionSkipped"]),
                    errors.len()
                ));
                let label = if r["format"].as_str() == Some("netscape") { "Dòng" } else { "Mục" };
                for e in errors {
                    io.out(&format!("{label} {}: {}", text(&e["index"]), text(&e["reason"])));
                }
            }
            _ => return Err(usage("Lệnh cookies cần export hoặc import")),
        },
        "groups" => {
            need(args, 0)?;
            let groups = client.list_groups().await?;
            if json_out {
                print(&groups);
            } else {
                for g in items(&groups) {
                    io.out(&format!("{}\t{}", text(&g["id"]), text(&g["name"])));
                }
            }
        }
        "proxies" => {
            need(args, 0)?;
            let proxies = client.list_proxies().await?;
            if json_out {
                print(&proxies);
            } else {
                for x in items(&proxies) {
                    io.out(&proxy_line(x));
                }
            }
        }
        "proxy" => {
            if args.first().map(String::as_str) != Some("check") {
                return Err(usage("Lệnh proxy cần check"));
            }
            need(args, 2)?;
            let checked = client.check_proxy(&args[1]).await?;
            if json_out {
                print(&checked);
            } else {
                io.out(&proxy_line(&checked));
            }
        }
        "captcha" => {
            if args.first().map(String::as_str) == Some("balance") {
                need(args, 1)?;
                let r = client.captcha_balance().await?;
                let balance = r["balance"].clone();
                if json_out {
                    print(&json!({"balance": balance}));
                } else {
                    io.out(&format!("Số dư CapMonster: ${}", text(&balance)));
                }
                return Ok(());
            }
            if args.first().map(String::as_str) != Some("solve") {
                return Err(usage("Lệnh captcha cần balance hoặc solve"));
            }
            need(args, 2)?;
            let mut body = args[1].clone();
            if let Some(path) = body.strip_prefix('@') {
                body = read_input(io, path).await?;
            }
            let task: Value = serde_json::from_str(&body).map_err(|_| usage("task phải là JSON hợp lệ"))?;
            let mut timeout_ms = None;
            if let Some(t) = sv(v, "timeout") {
                let seconds = t.trim().parse::<f64>().ok().filter(|s| s.is_finite() && s.fract() == 0.0 && *s > 0.0);
                let seconds = seconds.ok_or_else(|| usage("--timeout phải là số giây nguyên dương"))?;
                timeout_ms = Some((seconds as u64).saturating_mul(1000));
            }
            let r = client.solve_captcha(&task, timeout_ms).await?;
            if json_out {
                print(&r);
            } else {
                print(&r["solution"]);
            }
        }
        other => return Err(usage(format!("Không có lệnh: {}", other.chars().take(40).collect::<String>()))),
    }
    Ok(())
}

pub async fn run_cli(argv: &[String], client: &ApiClient, io: &dyn CliIo) -> i32 {
    let result: Result<i32, CliError> = async {
        let (values, positionals) = parse_args(argv)?;
        if flag(&values, "help") {
            io.out(USAGE);
            return Ok(0);
        }
        if positionals.is_empty() {
            return Err(usage("Thiếu lệnh"));
        }
        dispatch(&positionals, &values, client, io).await?;
        Ok(0)
    }
    .await;
    match result {
        Ok(code) => code,
        Err(CliError::Usage(m)) => {
            io.err(&m);
            io.err(USAGE);
            2
        }
        Err(CliError::Api(e)) => {
            io.err(&format!("Lỗi: {}", e.message));
            1
        }
    }
}

/// Ghi file chứa bí mật (cookie phiên đăng nhập) với quyền 0600 cả khi file đích đã tồn tại:
/// ghi vào file tạm mới tạo độc quyền 0600 cùng thư mục rồi đổi tên đè lên đích,
/// nên dữ liệu không bao giờ nằm trong file có quyền rộng hơn.
pub fn write_private_file(path: &Path, data: &str) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let tmp = dir.join(format!(".{}.{}.tmp", name, hex::encode(rand::random::<[u8; 6]>())));
    let result = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&tmp)?;
        f.write_all(data.as_bytes())?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Tên file gợi ý như bản Electron: mỗi chuỗi ký tự không phải chữ, số, . _ - thành một "_", tối đa 50 ký tự.
pub fn safe_file_name(name: &str) -> String {
    let mut out = String::new();
    let mut last_us = false;
    for c in name.chars() {
        if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            last_us = false;
        } else if !last_us {
            out.push('_');
            last_us = true;
        }
    }
    let s: String = out.chars().take(50).collect();
    if s.is_empty() {
        "ho-so".into()
    } else {
        s
    }
}

#[cfg(test)]
mod safe_file_name_tests {
    use super::safe_file_name;

    #[test]
    fn safe_name_collapses_runs() {
        assert_eq!(safe_file_name("Hồ sơ #1 / test"), "Hồ_sơ_1_test");
    }

    #[test]
    fn safe_name_empty_falls_back() {
        assert_eq!(safe_file_name(""), "ho-so");
    }

    #[test]
    fn safe_name_truncates_to_50() {
        assert_eq!(safe_file_name(&"a".repeat(80)).chars().count(), 50);
    }
}
