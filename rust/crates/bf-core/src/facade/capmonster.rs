//! CapMonster trong Core.
use super::extensions::{blocking, remove_dir_quiet, COMMA_DIR};
use super::input::{js_trim, user};
use super::run::CAPMONSTER_KEY_SETTING;
use super::{Core, SharedFut, BAD_ARGS};
use crate::capmonster::{apply_capmonster_key, check_solve_timeout, check_task, is_capmonster_extension, SolveResult};
use crate::error::{CoreError, Result};
use crate::extensions::files::{install_extension_files, DEFAULT_EXTENSION_LIMITS};
use crate::store::NewExtension;
use crate::types::Extension;
use futures_util::FutureExt;
use serde::Serialize;
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const MAX_CONCURRENT_SOLVES: usize = 10;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapMonsterStatus {
    pub has_key: bool,
    /// Có key đã lưu nhưng không giải mã được (ví dụ keychain đổi): cần nhập lại.
    pub key_unreadable: bool,
    pub extension: Option<Extension>,
}

/// ^[A-Za-z0-9_-]{8,128}$
fn key_ok(k: &str) -> bool {
    (8..=128).contains(&k.len()) && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

struct Solving<'a>(&'a std::sync::atomic::AtomicUsize);
impl Drop for Solving<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct ClearInstalling(Arc<Core>);
impl Drop for ClearInstalling {
    fn drop(&mut self) {
        *self.0.shared.capmonster_installing.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Core {
    pub(crate) fn capmonster_extensions(&self) -> Result<Vec<Extension>> {
        let list = self.store.lock().list_extensions()?;
        Ok(list.into_iter().filter(|e| is_capmonster_extension(&self.shared.extensions_dir.join(&e.id), &e.name)).collect())
    }

    pub fn capmonster_status(&self) -> Result<CapMonsterStatus> {
        let (key, unreadable) = self.shared.read_capmonster_key()?;
        Ok(CapMonsterStatus { has_key: key.is_some(), key_unreadable: unreadable, extension: self.capmonster_extensions()?.into_iter().next() })
    }

    fn require_capmonster_key(&self) -> Result<String> {
        let (key, unreadable) = self.shared.read_capmonster_key()?;
        if unreadable {
            return Err(user("Không đọc được API key CapMonster đã lưu. Hãy nhập lại key trong Cài đặt."));
        }
        key.filter(|k| !k.is_empty()).ok_or_else(|| user("Chưa nhập API key CapMonster (Cài đặt → CapMonster)"))
    }

    /// Lưu (mã hoá) hoặc xoá key. Key không bao giờ được trả ra ngoài. Ghi ngay key mới (hoặc chuỗi rỗng)
    /// vào mọi extension CapMonster, để xoá key thì bản chữ thường trong file extension cũng mất luôn.
    pub fn set_capmonster_key(&self, key: &Value) -> Result<()> {
        let value = match key {
            Value::Null => "",
            Value::String(s) => js_trim(s),
            _ => return Err(user(BAD_ARGS)),
        };
        if !value.is_empty() && !key_ok(value) {
            return Err(user("API key CapMonster không hợp lệ"));
        }
        let enc = (!value.is_empty()).then(|| self.shared.secrets.encrypt(value)).transpose()?;
        self.store.lock().set_setting(CAPMONSTER_KEY_SETTING, enc.as_deref())?;
        let applied = (|| -> Result<()> {
            for e in self.capmonster_extensions()? {
                apply_capmonster_key(&self.shared.extensions_dir.join(&e.id), value).map_err(|e| CoreError::Internal(e.to_string()))?;
            }
            Ok(())
        })();
        self.emit("");
        applied
    }

    pub async fn capmonster_balance(&self) -> Result<f64> {
        let key = self.require_capmonster_key()?;
        self.capmonster.get_balance(&key).await
    }

    /// Giải một task theo định dạng API CapMonster (cho script qua REST/CLI/MCP).
    pub async fn solve_captcha(&self, task: &Value, timeout_ms: Option<&Value>) -> Result<SolveResult> {
        check_task(task)?;
        let timeout = check_solve_timeout(timeout_ms)?;
        let key = self.require_capmonster_key()?;
        // Chặn script chạy lỗi tiêu tiền song song không giới hạn.
        let prev = self.capmonster_solving.fetch_add(1, Ordering::SeqCst);
        let _guard = Solving(&self.capmonster_solving);
        if prev >= MAX_CONCURRENT_SOLVES {
            return Err(user(format!("Đang giải {MAX_CONCURRENT_SOLVES} captcha cùng lúc; hãy chờ bớt rồi gửi tiếp")));
        }
        self.capmonster.solve(&key, task, timeout).await
    }

    /// Tải gói chính thức rồi cài mới, hoặc thay file tại chỗ để giữ việc gán và dữ liệu extension.
    /// Hai lần gọi cùng lúc dùng chung một lần cài.
    pub async fn install_capmonster_extension(self: &Arc<Self>) -> Result<Extension> {
        let fut: SharedFut<Extension> = {
            let mut slot = self.shared.capmonster_installing.lock().unwrap_or_else(|e| e.into_inner());
            match slot.as_ref() {
                Some(f) => f.clone(),
                None => {
                    let this = self.clone();
                    let f = async move {
                        // Guard dọn ô kể cả khi việc cài bị panic.
                        let _clear = ClearInstalling(this.clone());
                        this.do_install_capmonster().await
                    }
                    .boxed()
                    .shared();
                    *slot = Some(f.clone());
                    f
                }
            }
        };
        tokio::spawn(fut).await.map_err(|e| CoreError::Internal(e.to_string()))?
    }

    async fn do_install_capmonster(&self) -> Result<Extension> {
        let dir_root = self.shared.extensions_dir.clone();
        if dir_root.to_string_lossy().contains(',') {
            return Err(user(COMMA_DIR));
        }
        let existing = self.capmonster_extensions()?.into_iter().next();
        if let Some(e) = &existing {
            self.assert_extension_idle(e)?;
        }
        let tag = uuid::Uuid::new_v4();
        let work = dir_root.join(format!(".capmonster-{tag}"));
        let zip = dir_root.join(format!(".capmonster-{tag}.zip"));
        let result = async {
            self.hooks.capmonster_download(&zip).await?;
            let (z, w) = (zip.clone(), work.clone());
            let meta = blocking(move || install_extension_files(&z, &w, &DEFAULT_EXTENSION_LIMITS)).await?;
            if !is_capmonster_extension(&work, &meta.name) {
                return Err(user("File tải về không phải extension CapMonster"));
            }
            if let Some(e) = &existing {
                return self.replace_extension_dir(e, &work, &meta).await;
            }
            let id = uuid::Uuid::new_v4().to_string();
            let dir = dir_root.join(&id);
            tokio::fs::rename(&work, &dir).await.map_err(|e| CoreError::Internal(e.to_string()))?;
            match self.store.lock().create_extension(NewExtension { id, name: meta.name, version: meta.version, path: dir.to_string_lossy().into_owned() }) {
                Ok(ext) => {
                    self.emit("");
                    Ok(ext)
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&dir);
                    Err(e)
                }
            }
        }
        .await;
        let _ = tokio::fs::remove_file(&zip).await;
        remove_dir_quiet(&work).await;
        result
    }
}
