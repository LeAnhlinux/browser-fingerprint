//! Nhập và xuất cookie qua CDP.
use super::input::{js_len, user};
use super::{CdpCalls, Core, BAD_ARGS};
use crate::cdp::CdpError;
use crate::cookies::{cookie_key, parse_cookies, to_export_cookies, CdpCookie, CookieFormat, CookieParam, CookieParseResult, CookieRowError};
use crate::error::{CoreError, Result};
use crate::launcher::LaunchOptions;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;

const MAX_COOKIE_CHARS: usize = 5_000_000;
const COOKIE_CHUNK: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieImportResult {
    pub format: CookieFormat,
    pub imported: usize,
    pub failed: usize,
    pub session_skipped: usize,
    pub errors: Vec<CookieRowError>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CookieExport {
    pub count: usize,
    pub json: String,
}

fn cdp_err(e: CdpError) -> CoreError {
    CoreError::User(e.message)
}

fn now_sec() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Mỗi hồ sơ chỉ một thao tác cookie một lúc; tự bỏ khi rời phạm vi.
struct CookieBusy<'a> {
    core: &'a Core,
    id: String,
}
impl Drop for CookieBusy<'_> {
    fn drop(&mut self) {
        self.core.cookie_busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
    }
}

fn result_of(parsed: &CookieParseResult, to_set: usize, imported: usize) -> CookieImportResult {
    CookieImportResult {
        format: parsed.format,
        imported,
        failed: to_set - imported,
        session_skipped: parsed.cookies.len() - to_set,
        errors: parsed.errors.clone(),
    }
}

async fn stored_cookies(cdp: &Arc<dyn CdpCalls>) -> Result<Vec<CdpCookie>> {
    let stored = cdp.call("Storage.getCookies", json!({})).await.map_err(cdp_err)?;
    serde_json::from_value(stored.get("cookies").cloned().unwrap_or(Value::Array(vec![]))).map_err(|_| CoreError::Internal("Phản hồi cookie từ nhân không hợp lệ".into()))
}

impl Core {
    /// Chạy `f` với một kết nối CDP tới hồ sơ. Hồ sơ chưa chạy thì mở ẩn qua Launcher (vẫn qua cầu proxy)
    /// và luôn dừng lại sau đó, kể cả khi `f` lỗi.
    async fn with_browser<T, F, Fut>(&self, id: &str, f: F) -> Result<T>
    where
        F: FnOnce(Arc<dyn CdpCalls>, bool) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        if self.store.lock().get_profile(id)?.is_none() {
            return Err(user("Không tìm thấy hồ sơ"));
        }
        {
            let mut busy = self.cookie_busy.lock().unwrap_or_else(|e| e.into_inner());
            if !busy.insert(id.to_string()) {
                return Err(user("Hồ sơ đang có thao tác cookie khác, hãy chờ xong"));
            }
        }
        let _busy = CookieBusy { core: self, id: id.to_string() };
        let existing = self.launcher.status(id);
        let temporary = existing.is_none();
        let run = match existing {
            Some(r) => r,
            None => {
                if self.launcher.is_active(id) {
                    return Err(user("Hồ sơ đang khởi động, hãy thử lại sau"));
                }
                self.launcher.launch(id, LaunchOptions { headless: true }).await?
            }
        };
        let result = async {
            let cdp: Arc<dyn CdpCalls> = Arc::from(self.hooks.cdp_connect(&run.cdp_url).await.map_err(cdp_err)?);
            let r = f(cdp.clone(), temporary).await;
            cdp.close();
            r
        }
        .await;
        // Chỉ dừng nếu lần chạy hiện tại vẫn là lần chạy ẩn của ta (người dùng có thể đã mở lại có giao diện).
        if temporary && self.launcher.status(id).is_some_and(|r| r.headless) {
            self.launcher.stop(id).await;
        }
        result
    }

    pub async fn import_cookies(self: &Arc<Self>, id: &str, text: &Value) -> Result<CookieImportResult> {
        let text = text.as_str().ok_or_else(|| user(BAD_ARGS))?;
        if js_len(text) > MAX_COOKIE_CHARS {
            return Err(user("Nội dung cookie quá dài (tối đa 5 MB)"));
        }
        if self.store.lock().get_profile(id)?.is_none() {
            return Err(user("Không tìm thấy hồ sơ"));
        }
        let parsed = parse_cookies(text, now_sec())?;
        let (this, id) = (self.clone(), id.to_string());
        tokio::spawn(async move { this.import_parsed(&id, parsed).await })
            .await
            .map_err(|e| CoreError::Internal(e.to_string()))?
    }

    async fn import_parsed(&self, id: &str, parsed: CookieParseResult) -> Result<CookieImportResult> {
        let persistent: Vec<CookieParam> = parsed.cookies.iter().filter(|c| c.expires.is_some()).cloned().collect();
        // Không có gì để ghi thì không mở nhân.
        if self.launcher.status(id).is_none() && persistent.is_empty() {
            return Ok(result_of(&parsed, 0, 0));
        }
        if self.launcher.status(id).is_some() && parsed.cookies.is_empty() {
            return Ok(result_of(&parsed, 0, 0));
        }
        self.with_browser(id, |cdp, temporary| async move {
            let to_set = if temporary { persistent } else { parsed.cookies.clone() };
            for chunk in to_set.chunks(COOKIE_CHUNK) {
                match cdp.call("Storage.setCookies", json!({ "cookies": chunk })).await {
                    Ok(_) => {}
                    // Nhân từ chối cả lô vì một cookie sai: ghi lại từng cookie để các cookie tốt vẫn vào.
                    Err(e) if e.protocol => {
                        for c in chunk {
                            if let Err(e) = cdp.call("Storage.setCookies", json!({ "cookies": [c] })).await {
                                if !e.protocol {
                                    return Err(cdp_err(e));
                                }
                            }
                        }
                    }
                    Err(e) => return Err(cdp_err(e)),
                }
            }
            // Nhân có thể nhận lệnh mà không lưu cookie, nên đếm bằng cách đọc lại.
            let cookies = stored_cookies(&cdp).await?;
            let have: HashSet<String> = cookies.iter().map(|c| cookie_key(&c.name, &c.domain, &c.path)).collect();
            let imported = to_set.iter().filter(|c| have.contains(&cookie_key(&c.name, &c.domain, &c.path))).count();
            Ok(result_of(&parsed, to_set.len(), imported))
        })
        .await
    }

    pub async fn export_cookies(self: &Arc<Self>, id: &str) -> Result<CookieExport> {
        let (this, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            this.with_browser(&id, |cdp, _| async move {
                let cookies = stored_cookies(&cdp).await?;
                let out = to_export_cookies(&cookies);
                Ok(CookieExport { count: out.len(), json: serde_json::to_string_pretty(&out).map_err(|_| CoreError::Internal("Không tạo được tệp cookie".into()))? })
            })
            .await
        })
        .await
        .map_err(|e| CoreError::Internal(e.to_string()))?
    }
}
