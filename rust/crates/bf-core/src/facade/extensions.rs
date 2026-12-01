//! Thư viện extension của Core.
use super::input::user;
use super::{plain_child, Core, Shared, BAD_ARGS};
use crate::error::{CoreError, Result};
use crate::extensions::files::{install_extension_files, read_manifest_key, set_manifest_key, ExtensionMeta, DEFAULT_EXTENSION_LIMITS};
use crate::store::{NewExtension, ProfileFilter};
use crate::types::Extension;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const COMMA_DIR: &str = "Thư mục dữ liệu của ứng dụng chứa dấu phẩy nên không nạp được extension";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExtensionUpdate {
    pub before: Extension,
    pub after: Extension,
}

fn internal(e: std::io::Error) -> CoreError {
    CoreError::Internal(e.to_string())
}

/// Việc đọc/ghi file nặng chạy ngoài luồng async.
pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| CoreError::Internal(e.to_string()))?
}

pub(crate) async fn remove_dir_quiet(p: &Path) {
    let _ = tokio::fs::remove_dir_all(p).await;
}

/// Giữ mã extension trong `extensions_busy`; tự bỏ khi rời phạm vi, kể cả khi future bị huỷ.
struct Busy {
    shared: Arc<Shared>,
    id: String,
}
impl Busy {
    fn new(shared: &Arc<Shared>, id: &str) -> Result<Busy> {
        if !shared.extensions_busy.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string()) {
            return Err(user("Extension này đang được cập nhật"));
        }
        Ok(Busy { shared: shared.clone(), id: id.to_string() })
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        self.shared.extensions_busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
    }
}

impl Core {
    pub fn list_extensions(&self) -> Result<Vec<Extension>> {
        self.store.lock().list_extensions()
    }

    pub(crate) fn extensions_dir(&self) -> &Path {
        &self.shared.extensions_dir
    }

    pub(crate) fn assert_extension_idle(&self, ext: &Extension) -> Result<()> {
        let g = self.store.lock();
        let mut users = Vec::new();
        for p in g.list_profiles(&ProfileFilter::default())? {
            if self.launcher.is_active(&p.id) && g.extensions_for_profile(&p.id)?.iter().any(|e| e.id == ext.id) {
                users.push(p.name);
            }
        }
        if !users.is_empty() {
            return Err(user(format!("Extension đang được dùng bởi hồ sơ đang chạy: {}. Hãy dừng các hồ sơ đó trước.", users.join(", "))));
        }
        Ok(())
    }

    /// Thay toàn bộ file của extension bằng thư mục `work`, ngay tại thư mục cũ: đường dẫn và khoá manifest giữ nguyên,
    /// nên ID extension, dữ liệu của nó trong từng hồ sơ và việc gán cho nhóm/hồ sơ đều còn.
    pub(crate) async fn replace_extension_dir(&self, existing: &Extension, work: &Path, meta: &ExtensionMeta) -> Result<Extension> {
        let busy = Busy::new(&self.shared, &existing.id)?;
        self.assert_extension_idle(existing)?;
        let dir = self.extensions_dir().join(&existing.id);
        let (d, w) = (dir.clone(), work.to_path_buf());
        let swapped = blocking(move || {
            // Bản mới không mang khoá thì gắn khoá cũ; bản cũ không có khoá thì bỏ khoá của bản mới: ID không đổi.
            let old_key = if d.join("manifest.json").exists() { read_manifest_key(&d).ok().flatten() } else { None };
            set_manifest_key(&w, old_key.as_deref())?;
            let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let old: PathBuf = d.with_file_name(format!("{name}.old-{}", uuid::Uuid::new_v4()));
            std::fs::rename(&d, &old).map_err(internal)?;
            if let Err(e) = std::fs::rename(&w, &d) {
                let _ = std::fs::rename(&old, &d);
                return Err(internal(e));
            }
            let _ = std::fs::remove_dir_all(&old);
            Ok(())
        })
        .await;
        let result = swapped.and_then(|()| self.store.lock().update_extension(&existing.id, &meta.name, &meta.version));
        drop(busy);
        self.emit("");
        result?;
        self.store.lock().get_extension(&existing.id)?.ok_or_else(|| user("Không tìm thấy extension"))
    }

    /// Cập nhật một extension bằng bản mới (.crx, .zip hoặc thư mục). Giữ nguyên ID: .crx của extension khác (khoá khác) bị từ chối.
    pub async fn update_extension_files(self: &Arc<Self>, id: &str, source: &Path) -> Result<ExtensionUpdate> {
        // Chạy trong task riêng: người gọi bị huỷ thì việc thay file và cập nhật DB vẫn xong, thư mục tạm vẫn được dọn.
        let (this, id, source) = (self.clone(), id.to_string(), source.to_path_buf());
        tokio::spawn(async move { this.do_update_extension_files(&id, &source).await }).await.map_err(|e| CoreError::Internal(e.to_string()))?
    }

    async fn do_update_extension_files(&self, id: &str, source: &Path) -> Result<ExtensionUpdate> {
        if source.as_os_str().is_empty() {
            return Err(user(BAD_ARGS));
        }
        let before = self.store.lock().get_extension(id)?.ok_or_else(|| user("Không tìm thấy extension"))?;
        if self.shared.extensions_busy.lock().unwrap_or_else(|e| e.into_inner()).contains(id) {
            return Err(user("Extension này đang được cập nhật"));
        }
        self.assert_extension_idle(&before)?;
        let dir = self.extensions_dir().join(id);
        let work = self.extensions_dir().join(format!(".update-{}", uuid::Uuid::new_v4()));
        let result = async {
            let (src, w) = (source.to_path_buf(), work.clone());
            let meta = blocking(move || install_extension_files(&src, &w, &DEFAULT_EXTENSION_LIMITS)).await?;
            let (d, w) = (dir.clone(), work.clone());
            let (old_key, new_key) = blocking(move || {
                let old = if d.join("manifest.json").exists() { read_manifest_key(&d).ok().flatten() } else { None };
                Ok((old, read_manifest_key(&w)?))
            })
            .await?;
            if let (Some(o), Some(n)) = (&old_key, &new_key) {
                if o != n {
                    return Err(user("File này là một extension khác (khác ID). Hãy thêm nó như một extension mới."));
                }
            }
            let after = self.replace_extension_dir(&before, &work, &meta).await?;
            Ok(ExtensionUpdate { before: before.clone(), after })
        }
        .await;
        remove_dir_quiet(&work).await;
        result
    }

    /// Chỉ gọi sau hộp thoại chọn file của hệ điều hành; không đưa vào danh sách lệnh của giao diện.
    pub async fn add_extension(self: &Arc<Self>, source: &Path) -> Result<Extension> {
        let (this, source) = (self.clone(), source.to_path_buf());
        tokio::spawn(async move { this.do_add_extension(&source).await }).await.map_err(|e| CoreError::Internal(e.to_string()))?
    }

    async fn do_add_extension(&self, source: &Path) -> Result<Extension> {
        if source.as_os_str().is_empty() {
            return Err(user(BAD_ARGS));
        }
        if self.extensions_dir().to_string_lossy().contains(',') {
            return Err(user(COMMA_DIR));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let dir = self.extensions_dir().join(&id);
        let result = async {
            let (src, d) = (source.to_path_buf(), dir.clone());
            let meta = blocking(move || install_extension_files(&src, &d, &DEFAULT_EXTENSION_LIMITS)).await?;
            self.store.lock().create_extension(NewExtension { id: id.clone(), name: meta.name, version: meta.version, path: dir.to_string_lossy().into_owned() })
        }
        .await;
        match result {
            Ok(ext) => {
                self.emit("");
                Ok(ext)
            }
            Err(e) => {
                remove_dir_quiet(&dir).await;
                Err(e)
            }
        }
    }

    pub fn delete_extension(&self, id: &str) -> Result<()> {
        let ext = self.store.lock().get_extension(id)?.ok_or_else(|| user("Không tìm thấy extension"))?;
        self.assert_extension_idle(&ext)?;
        let dir = plain_child(self.extensions_dir(), id).ok_or_else(|| user("Mã extension không hợp lệ"))?;
        self.store.lock().delete_extension(id)?;
        let removed = match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(internal(e)),
            _ => Ok(()),
        };
        self.emit("");
        removed
    }

    pub fn set_profile_extensions(&self, profile_id: &str, ids: &Value) -> Result<()> {
        {
            let g = self.store.lock();
            if g.get_profile(profile_id)?.is_none() {
                return Err(user("Không tìm thấy hồ sơ"));
            }
            let exts = self.check_extension_ids(&g, ids)?;
            g.transaction(|t| t.set_profile_extensions(profile_id, &exts))?;
        }
        self.emit(profile_id);
        Ok(())
    }

    pub fn set_group_extensions(&self, group_id: &str, ids: &Value) -> Result<()> {
        {
            let g = self.store.lock();
            if !g.list_groups()?.iter().any(|x| x.id == group_id) {
                return Err(user("Không tìm thấy nhóm"));
            }
            let exts = self.check_extension_ids(&g, ids)?;
            g.transaction(|t| t.set_group_extensions(group_id, &exts))?;
        }
        self.emit("");
        Ok(())
    }

    pub fn list_group_extensions(&self) -> Result<BTreeMap<String, Vec<String>>> {
        self.store.lock().group_extension_links()
    }
}
