use crate::error::CoreError;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::time::Duration;
use tokio::time::Instant;

pub const CAPMONSTER_API: &str = "https://api.capmonster.cloud";
pub const SOLVE_TIMEOUT_DEFAULT_MS: u64 = 120_000;
pub const SOLVE_TIMEOUT_MIN_MS: u64 = 10_000;
pub const SOLVE_TIMEOUT_MAX_MS: u64 = 280_000;
const MAX_TASK_JSON: usize = 1_000_000;
const MAX_RESPONSE: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SolveResult {
    pub task_id: i64,
    pub solution: Value,
    pub cost: Option<f64>,
}

fn known(code: &str) -> Option<&'static str> {
    Some(match code {
        "ERROR_KEY_DOES_NOT_EXIST" => "API key CapMonster không đúng",
        "ERROR_ZERO_BALANCE" => "Tài khoản CapMonster hết tiền",
        "ERROR_NO_SLOT_AVAILABLE" => "CapMonster đang quá tải, thử lại sau",
        "ERROR_CAPTCHA_UNSOLVABLE" => "CapMonster không giải được captcha này",
        "ERROR_IP_BANNED" => "IP của máy này đang bị CapMonster chặn tạm thời",
        "ERROR_NO_SUCH_CAPCHA_ID" | "WRONG_CAPTCHA_ID" => "CapMonster không tìm thấy task",
        "ERROR_TASK_NOT_SUPPORTED" => "CapMonster không hỗ trợ loại captcha này",
        "ERROR_DOMAIN_NOT_ALLOWED" => "CapMonster không giải captcha cho tên miền này",
        _ => return None,
    })
}

fn take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Thông báo tiếng Việt cho người dùng; không mang key hay nội dung request.
fn error_from(data: &Map<String, Value>) -> CoreError {
    let code = data.get("errorCode").and_then(Value::as_str).map(|s| take(s, 80)).unwrap_or_default();
    if let Some(k) = known(&code) {
        return CoreError::user(k);
    }
    let desc = data.get("errorDescription").and_then(Value::as_str).map(|s| take(s, 200)).unwrap_or_default();
    let mut msg = "CapMonster báo lỗi".to_string();
    if !code.is_empty() {
        msg.push(' ');
        msg.push_str(&code);
    }
    if !desc.is_empty() {
        msg.push_str(": ");
        msg.push_str(&desc);
    }
    CoreError::user(msg)
}

/// Số nguyên như JS: chấp nhận 77.0 (phần thập phân bằng 0).
fn whole(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    if let Some(n) = v.as_u64() {
        return i64::try_from(n).ok();
    }
    let f = v.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0).then_some(f as i64)
}

pub fn check_task(task: &Value) -> Result<(), CoreError> {
    let ok = task.as_object().and_then(|o| o.get("type")).and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty());
    if !ok {
        return Err(CoreError::user("task phải là một đối tượng có trường \"type\" (xem tài liệu CapMonster: RecaptchaV2Task, TurnstileTask…)"));
    }
    if serde_json::to_string(task).map(|s| s.len()).unwrap_or(usize::MAX) > MAX_TASK_JSON {
        return Err(CoreError::user("task quá lớn"));
    }
    Ok(())
}

pub fn check_solve_timeout(ms: Option<&Value>) -> Result<u64, CoreError> {
    let Some(v) = ms else { return Ok(SOLVE_TIMEOUT_DEFAULT_MS) };
    match whole(v) {
        Some(n) if (SOLVE_TIMEOUT_MIN_MS as i64..=SOLVE_TIMEOUT_MAX_MS as i64).contains(&n) => Ok(n as u64),
        _ => Err(CoreError::user(format!(
            "Thời gian chờ phải từ {} đến {} giây",
            SOLVE_TIMEOUT_MIN_MS / 1000,
            SOLVE_TIMEOUT_MAX_MS / 1000
        ))),
    }
}

pub struct CapMonster {
    client: reqwest::Client,
    base_url: String,
    poll: Duration,
}

impl CapMonster {
    pub fn new(base_url: Option<String>) -> Self {
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().expect("client");
        CapMonster { client, base_url: base_url.unwrap_or_else(|| CAPMONSTER_API.to_string()), poll: Duration::from_millis(3000) }
    }

    pub fn with_poll(mut self, ms: u64) -> Self {
        self.poll = Duration::from_millis(ms);
        self
    }

    async fn call(&self, method: &str, body: Value, timeout: Duration) -> Result<Map<String, Value>, CoreError> {
        let res = self
            .client
            .post(format!("{}/{}", self.base_url, method))
            .json(&body)
            .timeout(timeout.max(Duration::from_millis(1)))
            .send()
            .await
            .map_err(|_| CoreError::user("Không kết nối được tới CapMonster"))?;
        let status = res.status().as_u16();
        let ok = res.status().is_success();
        if res.status().is_redirection() {
            return Err(CoreError::user("Không kết nối được tới CapMonster"));
        }
        let invalid = || CoreError::user(format!("CapMonster trả lời không hợp lệ (HTTP {status})"));
        let mut bytes = Vec::new();
        let mut stream = res.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| invalid())?;
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(invalid());
            }
            bytes.extend_from_slice(&chunk);
        }
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let Value::Object(data) = data else {
            return Err(CoreError::user(format!("CapMonster trả lời không hợp lệ (HTTP {status})")));
        };
        match data.get("errorId") {
            None => {}
            Some(v) if whole(v) == Some(0) => {}
            Some(_) => return Err(error_from(&data)),
        }
        if !ok {
            return Err(CoreError::user(format!("CapMonster trả lời lỗi HTTP {status}")));
        }
        Ok(data)
    }

    pub async fn get_balance(&self, key: &str) -> Result<f64, CoreError> {
        let data = self.call("getBalance", json!({ "clientKey": key }), REQUEST_TIMEOUT).await?;
        data.get("balance").and_then(Value::as_f64).filter(|_| data["balance"].is_number()).ok_or_else(|| CoreError::user("CapMonster trả lời không hợp lệ"))
    }

    pub async fn solve(&self, key: &str, task: &Value, timeout_ms: u64) -> Result<SolveResult, CoreError> {
        self.solve_with(key, task, Duration::from_millis(timeout_ms)).await
    }

    /// Tạo task rồi hỏi kết quả tới khi xong hoặc hết giờ. Mỗi lần gọi không vượt quá thời gian còn lại.
    pub(crate) async fn solve_with(&self, key: &str, task: &Value, timeout: Duration) -> Result<SolveResult, CoreError> {
        check_task(task)?;
        let deadline = Instant::now() + timeout;
        let late = || CoreError::user(format!("CapMonster chưa giải xong sau {} giây", (timeout.as_millis() as f64 / 1000.0).round() as u64));
        let remaining = || REQUEST_TIMEOUT.min(deadline.saturating_duration_since(Instant::now()));
        let created = self.call("createTask", json!({ "clientKey": key, "task": task }), remaining()).await?;
        let task_id = created.get("taskId").and_then(whole).ok_or_else(|| CoreError::user("CapMonster không trả mã task"))?;
        loop {
            if Instant::now() + self.poll >= deadline {
                return Err(late());
            }
            tokio::time::sleep(self.poll).await;
            let r = match self.call("getTaskResult", json!({ "clientKey": key, "taskId": task_id }), remaining()).await {
                Ok(r) => r,
                Err(e) => {
                    if Instant::now() >= deadline {
                        return Err(late());
                    }
                    return Err(e);
                }
            };
            match r.get("status").and_then(Value::as_str) {
                Some("ready") => {
                    let cost = r.get("cost").filter(|v| v.is_number()).and_then(Value::as_f64);
                    return Ok(SolveResult { task_id, solution: r.get("solution").cloned().unwrap_or(Value::Null), cost });
                }
                Some("processing") => {}
                _ => return Err(CoreError::user("CapMonster trả trạng thái không rõ")),
            }
        }
    }
}

pub const CAPMONSTER_EXTENSION_URL: &str = "https://zenno.link/chrome-actual-build";
const SETTINGS_FILE: &str = "defaultSettings.json";
const MAX_ZIP_BYTES: u64 = 50_000_000;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const DOWNLOAD_FAILED: &str = "Không tải được gói extension CapMonster tự động. Hãy tải file zip theo hướng dẫn trên trang docs.capmonster.cloud rồi thêm ở trang Extension (nút \"Thêm file .crx/.zip…\").";

fn read_settings(dir: &Path) -> Option<Map<String, Value>> {
    let bytes = std::fs::read(dir.join(SETTINGS_FILE)).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    match serde_json::from_str::<Value>(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()? {
        Value::Object(m) if m.get("clientKey").is_some_and(Value::is_string) => Some(m),
        _ => None,
    }
}

/// Nhận theo nội dung: tên có "CapMonster" và có file cài đặt mặc định với trường clientKey.
pub fn is_capmonster_extension(dir: &Path, name: &str) -> bool {
    name.to_lowercase().contains("capmonster") && read_settings(dir).is_some()
}

/// Ghi key vào defaultSettings.json (cách CapMonster hướng dẫn), ghi qua file tạm rồi đổi tên, quyền 600.
pub fn apply_capmonster_key(dir: &Path, client_key: &str) -> std::io::Result<()> {
    let Some(mut settings) = read_settings(dir) else { return Ok(()) };
    if settings.get("clientKey").and_then(Value::as_str) == Some(client_key) {
        return Ok(());
    }
    settings.insert("clientKey".into(), Value::String(client_key.into()));
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, serde_json::ser::PrettyFormatter::with_indent(b"    "));
    serde::Serialize::serialize(&settings, &mut ser).map_err(std::io::Error::other)?;
    let target = dir.join(SETTINGS_FILE);
    let tmp = dir.join(format!(".{SETTINGS_FILE}.{}.tmp", hex::encode(rand::random::<[u8; 6]>())));
    let write = || -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        std::io::Write::write_all(&mut opts.open(&tmp)?, &buf)?;
        std::fs::rename(&tmp, &target)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Trang Google Drive → đường tải thẳng của Drive.
pub fn drive_direct_url(final_url: &str) -> Option<String> {
    let rest = final_url.strip_prefix("https://drive.google.com/file/d/")?;
    let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    let after = &rest[id.len()..];
    let ok = (10..=100).contains(&id.len()) && (after.is_empty() || after.starts_with('/'));
    ok.then(|| format!("https://drive.usercontent.google.com/download?id={id}&export=download"))
}

fn is_zip(b: &[u8]) -> bool {
    b.len() > 4 && b[..4] == [0x50, 0x4b, 0x03, 0x04]
}

async fn read_limited(res: reqwest::Response) -> Result<Vec<u8>, CoreError> {
    let too_big = || CoreError::user("Gói extension quá lớn");
    if res.content_length().is_some_and(|n| n > MAX_ZIP_BYTES) {
        return Err(too_big());
    }
    let mut out = Vec::new();
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| CoreError::user(DOWNLOAD_FAILED))?;
        if (out.len() + chunk.len()) as u64 > MAX_ZIP_BYTES {
            return Err(too_big());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub async fn download_zip_from(dest: &Path, url: &str, drive: impl Fn(&str) -> Option<String>) -> Result<(), CoreError> {
    let failed = || CoreError::user(DOWNLOAD_FAILED);
    let client = reqwest::Client::builder().timeout(DOWNLOAD_TIMEOUT).build().map_err(|_| failed())?;
    let get = |u: String| {
        let client = client.clone();
        async move {
            let res = client.get(u).send().await.map_err(|_| failed())?;
            if !res.status().is_success() {
                return Err(failed());
            }
            Ok(res)
        }
    };
    let res = get(url.to_string()).await?;
    let final_url = res.url().to_string();
    let mut buf = read_limited(res).await?;
    if !is_zip(&buf) {
        let direct = drive(&final_url).ok_or_else(failed)?;
        buf = read_limited(get(direct).await?).await?;
        if !is_zip(&buf) {
            return Err(failed());
        }
    }
    tokio::fs::write(dest, buf).await.map_err(|e| CoreError::Internal(e.to_string()))
}

/// Tải gói extension Chrome theo link chính thức.
pub async fn download_capmonster_zip(dest: &Path) -> Result<(), CoreError> {
    download_zip_from(dest, CAPMONSTER_EXTENSION_URL, drive_direct_url).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn server() -> MockServer { MockServer::start().await }

    #[tokio::test]
    async fn balance_with_client_key() {
        let s = server().await;
        Mock::given(method("POST")).and(path("/getBalance")).and(body_json(json!({"clientKey":"KEY12345"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"balance":12.5}))).expect(1).mount(&s).await;
        assert_eq!(CapMonster::new(Some(s.uri())).get_balance("KEY12345").await.unwrap(), 12.5);
    }

    #[tokio::test]
    async fn known_error_codes_translated_and_key_never_leaks() {
        let s = server().await;
        Mock::given(path("/getBalance")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":1,"errorCode":"ERROR_KEY_DOES_NOT_EXIST"}))).mount(&s).await;
        assert_eq!(CapMonster::new(Some(s.uri())).get_balance("KEY12345").await.unwrap_err().to_string(), "API key CapMonster không đúng");
        let s2 = server().await;
        Mock::given(path("/getBalance")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":1,"errorCode":"ERROR_SOMETHING","errorDescription":"mô tả"}))).mount(&s2).await;
        let e = CapMonster::new(Some(s2.uri())).get_balance("KEY12345").await.unwrap_err().to_string();
        assert_eq!(e, "CapMonster báo lỗi ERROR_SOMETHING: mô tả");
        assert!(!e.contains("KEY12345"));
    }

    #[tokio::test]
    async fn network_error_is_friendly() {
        let e = CapMonster::new(Some("http://127.0.0.1:9".into())).get_balance("KEY12345").await.unwrap_err();
        assert_eq!(e.to_string(), "Không kết nối được tới CapMonster");
    }

    #[tokio::test]
    async fn create_then_poll_until_ready() {
        let s = server().await;
        let task = json!({"type":"TurnstileTask","websiteURL":"https://a.example","websiteKey":"k"});
        Mock::given(path("/createTask")).and(body_json(json!({"clientKey":"KEY12345","task":task.clone()})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"taskId":77}))).expect(1).mount(&s).await;
        Mock::given(path("/getTaskResult")).and(body_json(json!({"clientKey":"KEY12345","taskId":77})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"status":"processing"}))).up_to_n_times(1).mount(&s).await;
        Mock::given(path("/getTaskResult"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"status":"ready","solution":{"token":"T"},"cost":0.0013}))).mount(&s).await;
        let r = CapMonster::new(Some(s.uri())).with_poll(10).solve("KEY12345", &task, 60_000).await.unwrap();
        assert_eq!(r, SolveResult { task_id: 77, solution: json!({"token":"T"}), cost: Some(0.0013) });
    }

    #[tokio::test]
    async fn string_cost_becomes_none_like_node() {
        let s = server().await;
        Mock::given(path("/createTask")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"taskId":1}))).mount(&s).await;
        Mock::given(path("/getTaskResult")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"status":"ready","solution":{},"cost":"0.0006"}))).mount(&s).await;
        let r = CapMonster::new(Some(s.uri())).with_poll(10).solve("K1234567", &json!({"type":"X"}), 60_000).await.unwrap();
        assert_eq!(r.cost, None);
    }

    #[tokio::test]
    async fn deadline_stops_polling() {
        let s = server().await;
        Mock::given(path("/createTask")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"taskId":1}))).mount(&s).await;
        Mock::given(path("/getTaskResult")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"status":"processing"}))).mount(&s).await;
        let e = CapMonster::new(Some(s.uri())).with_poll(100).solve_with("K1234567", &json!({"type":"X"}), Duration::from_millis(300)).await.unwrap_err();
        assert!(e.to_string().starts_with("CapMonster chưa giải xong sau"), "{e}");
        assert!(s.received_requests().await.unwrap().len() < 6);
    }

    #[tokio::test]
    async fn hanging_call_after_deadline_reports_timeout() {
        let s = server().await;
        Mock::given(path("/createTask")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"errorId":0,"taskId":1}))).mount(&s).await;
        Mock::given(path("/getTaskResult")).respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(2)).set_body_json(json!({"errorId":0,"status":"processing"}))).mount(&s).await;
        let e = CapMonster::new(Some(s.uri())).with_poll(50).solve_with("K1234567", &json!({"type":"X"}), Duration::from_millis(500)).await.unwrap_err();
        assert!(e.to_string().starts_with("CapMonster chưa giải xong sau"), "{e}");
    }

    #[tokio::test]
    async fn oversized_response_rejected() {
        let s = server().await;
        let big = format!("{{\"errorId\":0,\"balance\":1,\"pad\":\"{}\"}}", "a".repeat(1024 * 1024 + 10));
        Mock::given(path("/getBalance")).respond_with(ResponseTemplate::new(200).set_body_string(big)).mount(&s).await;
        let e = CapMonster::new(Some(s.uri())).get_balance("KEY12345").await.unwrap_err();
        assert_eq!(e.to_string(), "CapMonster trả lời không hợp lệ (HTTP 200)");
    }

    #[tokio::test]
    async fn redirect_is_connection_failure() {
        let s = server().await;
        Mock::given(path("/getBalance")).respond_with(ResponseTemplate::new(302).insert_header("location", "http://127.0.0.1:9/x")).mount(&s).await;
        let e = CapMonster::new(Some(s.uri())).get_balance("KEY12345").await.unwrap_err();
        assert_eq!(e.to_string(), "Không kết nối được tới CapMonster");
    }

    #[tokio::test]
    async fn float_integers_accepted_like_js() {
        let s = server().await;
        Mock::given(path("/createTask")).respond_with(ResponseTemplate::new(200).set_body_string(r#"{"errorId":0.0,"taskId":77.0}"#)).mount(&s).await;
        Mock::given(path("/getTaskResult")).respond_with(ResponseTemplate::new(200).set_body_string(r#"{"errorId":0.0,"status":"ready","solution":{}}"#)).mount(&s).await;
        let r = CapMonster::new(Some(s.uri())).with_poll(10).solve("K1234567", &json!({"type":"X"}), 60_000).await.unwrap();
        assert_eq!(r.task_id, 77);
        assert_eq!(check_solve_timeout(Some(&json!(60000.0))).unwrap(), 60_000);
        assert!(check_solve_timeout(Some(&json!(12.5))).is_err());
    }

    #[tokio::test]
    async fn validates_task_and_timeout_before_calling() {
        let s = server().await;
        let cm = CapMonster::new(Some(s.uri()));
        for bad in [json!({"websiteURL":"x"}), json!("chuỗi")] {
            assert!(cm.solve("K1234567", &bad, 60_000).await.unwrap_err().to_string().contains("trường \"type\""));
        }
        assert!(s.received_requests().await.unwrap().is_empty());
        assert_eq!(check_solve_timeout(None).unwrap(), 120_000);
        for bad in [json!(5000), json!(300_000), json!(12.5), json!("60000")] {
            assert!(check_solve_timeout(Some(&bad)).unwrap_err().to_string().contains("10 đến 280 giây"));
        }
    }

    #[test]
    fn recognised_by_name_and_default_settings() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("defaultSettings.json"), "\u{feff}{\"clientKey\":\"\",\"x\":1}").unwrap();
        assert!(is_capmonster_extension(tmp.path(), "CapMonster Cloud"));
        assert!(!is_capmonster_extension(tmp.path(), "Khác"));
        let other = tempfile::tempdir().unwrap();
        assert!(!is_capmonster_extension(other.path(), "CapMonster"));
    }

    #[test]
    fn key_written_keeping_other_settings() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("defaultSettings.json"), r#"{"b":2,"clientKey":"","a":1}"#).unwrap();
        apply_capmonster_key(tmp.path(), "KEY12345").unwrap();
        let text = std::fs::read_to_string(tmp.path().join("defaultSettings.json")).unwrap();
        assert_eq!(text, "{\n    \"b\": 2,\n    \"clientKey\": \"KEY12345\",\n    \"a\": 1\n}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(tmp.path().join("defaultSettings.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn drive_page_to_direct_url() {
        assert_eq!(drive_direct_url("https://drive.google.com/file/d/AbCdEf_-1234/view?usp=sharing").as_deref(),
            Some("https://drive.usercontent.google.com/download?id=AbCdEf_-1234&export=download"));
        assert_eq!(drive_direct_url("https://drive.google.com/file/d/short/view"), None);
        assert_eq!(drive_direct_url("https://evil.example/file/d/AbCdEf_-1234/"), None);
    }

    #[tokio::test]
    async fn follows_drive_page_to_direct_download() {
        let s = server().await;
        let zip = b"PK\x03\x04rest-of-zip".to_vec();
        Mock::given(path("/start")).respond_with(ResponseTemplate::new(302).insert_header("location", "/file/d/ABCDEFGHIJKL/view")).mount(&s).await;
        Mock::given(path("/file/d/ABCDEFGHIJKL/view")).respond_with(ResponseTemplate::new(200).set_body_string("<html>drive</html>")).mount(&s).await;
        Mock::given(path("/direct")).respond_with(ResponseTemplate::new(200).set_body_bytes(zip.clone())).mount(&s).await;
        let base = s.uri();
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("c.zip");
        download_zip_from(&dest, &format!("{base}/start"), |u| u.contains("/file/d/ABCDEFGHIJKL").then(|| format!("{base}/direct"))).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), zip);
    }

    #[tokio::test]
    async fn not_zip_reports_manual_download() {
        let s = server().await;
        Mock::given(path("/start")).respond_with(ResponseTemplate::new(200).set_body_string("<html/>")).mount(&s).await;
        let tmp = tempfile::tempdir().unwrap();
        let err = download_zip_from(&tmp.path().join("c.zip"), &format!("{}/start", s.uri()), |_| None).await.unwrap_err();
        assert!(err.to_string().starts_with("Không tải được gói extension CapMonster tự động."));
        assert!(!tmp.path().join("c.zip").exists());
    }

    #[tokio::test]
    async fn declared_too_big_is_refused() {
        let s = server().await;
        Mock::given(path("/big")).respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; 50_000_001])).mount(&s).await;
        let tmp = tempfile::tempdir().unwrap();
        let err = download_zip_from(&tmp.path().join("c.zip"), &format!("{}/big", s.uri()), |_| None).await.unwrap_err();
        assert_eq!(err.to_string(), "Gói extension quá lớn");
    }
}
