//! Bộ chia lệnh cho giao diện: dịch `ipcMain.handle('bf:call', …)` của bản Electron.
//! Chỉ các hàm trong METHODS; tham số là mảng giá trị JSON như bản Node truyền.
use crate::jsnum::normalize;
use bf_core::error::CoreError;
use bf_core::store::{GroupFilter, ProfileFilter};
use bf_core::Core;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub const METHODS: [&str; 34] = [
    "info", "listProfiles", "createProfile", "updateProfile", "deleteProfile", "measureFingerprint", "regenerateFingerprint",
    "capmonsterStatus", "setCapMonsterKey", "capmonsterBalance", "installCapMonsterExtension", "listGroups", "createGroup",
    "renameGroup", "deleteGroup", "listProxies", "createProxy", "updateProxy", "deleteProxy", "importProxies", "checkProxy",
    "checkProxies", "createProfilesBulk", "updateProfilesBulk", "assignUnusedProxies", "applyProxyLocale", "importCookies",
    "listExtensions", "deleteExtension", "setProfileExtensions", "setGroupExtensions", "listGroupExtensions", "launch", "stop",
];

fn msg(e: CoreError) -> String {
    e.to_string()
}

fn out<T: Serialize>(r: Result<T, CoreError>) -> Result<Value, String> {
    let v = r.map_err(msg)?;
    serde_json::to_value(v).map(normalize).map_err(|e| e.to_string())
}

/// Tham số thứ i; vắng thì là Null.
fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

/// Mã (hồ sơ, nhóm, proxy, extension) ở vị trí i. Không phải chuỗi thì dùng "" để lõi báo
/// "Không tìm thấy …" như bản Node (lõi Node kiểm `typeof id` rồi báo không tìm thấy).
fn id(args: &[Value], i: usize) -> String {
    args.get(i).and_then(Value::as_str).unwrap_or("").to_string()
}

fn filter_of(v: &Value) -> ProfileFilter {
    let search = v.get("search").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    let group_id = match v.get("groupId") {
        None => GroupFilter::Any,
        Some(Value::Null) => GroupFilter::None,
        Some(Value::String(s)) => GroupFilter::Id(s.clone()),
        Some(_) => GroupFilter::Any,
    };
    ProfileFilter { search, group_id }
}

/// Chạy hàm đồng bộ của Core ngoài luồng async.
async fn blocking<T: Serialize + Send + 'static>(core: &Arc<Core>, f: impl FnOnce(&Core) -> Result<T, CoreError> + Send + 'static) -> Result<Value, String> {
    let c = core.clone();
    let r = tokio::task::spawn_blocking(move || f(&c)).await.map_err(|e| e.to_string())?;
    out(r)
}

pub async fn dispatch(core: &Arc<Core>, method: &str, args: Vec<Value>) -> Result<Value, String> {
    if !METHODS.contains(&method) {
        return Err(format!("Phương thức không hợp lệ: {method}"));
    }
    let a = args;
    match method {
        "info" => blocking(core, |c| c.info()).await,
        "listProfiles" => {
            let f = filter_of(&arg(&a, 0));
            blocking(core, move |c| c.list_profiles(&f)).await
        }
        "createProfile" => {
            let v = arg(&a, 0);
            blocking(core, move |c| c.create_profile(&v)).await
        }
        "updateProfile" => {
            let (i, v) = (id(&a, 0), arg(&a, 1));
            blocking(core, move |c| c.update_profile(&i, &v)).await
        }
        "deleteProfile" => {
            let i = id(&a, 0);
            blocking(core, move |c| c.delete_profile(&i)).await
        }
        "measureFingerprint" => out(core.measure_fingerprint(&id(&a, 0)).await),
        "regenerateFingerprint" => {
            let i = id(&a, 0);
            blocking(core, move |c| c.regenerate_fingerprint(&i)).await
        }
        "capmonsterStatus" => blocking(core, |c| c.capmonster_status()).await,
        "setCapMonsterKey" => {
            let v = arg(&a, 0);
            blocking(core, move |c| c.set_capmonster_key(&v)).await
        }
        "capmonsterBalance" => out(core.capmonster_balance().await),
        "installCapMonsterExtension" => out(core.install_capmonster_extension().await),
        "listGroups" => blocking(core, |c| c.list_groups()).await,
        "createGroup" => {
            let n = id(&a, 0);
            blocking(core, move |c| c.create_group(&n)).await
        }
        "renameGroup" => {
            let (i, n) = (id(&a, 0), id(&a, 1));
            blocking(core, move |c| c.rename_group(&i, &n)).await
        }
        "deleteGroup" => {
            let i = id(&a, 0);
            blocking(core, move |c| c.delete_group(&i)).await
        }
        "listProxies" => blocking(core, |c| c.list_proxies()).await,
        "createProxy" => {
            let v = arg(&a, 0);
            blocking(core, move |c| c.create_proxy(&v)).await
        }
        "updateProxy" => {
            let (i, v) = (id(&a, 0), arg(&a, 1));
            blocking(core, move |c| c.update_proxy(&i, &v)).await
        }
        "deleteProxy" => {
            let i = id(&a, 0);
            blocking(core, move |c| c.delete_proxy(&i)).await
        }
        "importProxies" => {
            let (t, p) = (arg(&a, 0), a.get(1).cloned());
            blocking(core, move |c| c.import_proxies(&t, p.as_ref())).await
        }
        "checkProxy" => out(core.check_proxy(&id(&a, 0)).await),
        "checkProxies" => out(core.check_proxies(&arg(&a, 0)).await),
        "createProfilesBulk" => {
            let v = arg(&a, 0);
            blocking(core, move |c| c.create_profiles_bulk(&v)).await
        }
        "updateProfilesBulk" => {
            let (ids, p) = (arg(&a, 0), arg(&a, 1));
            blocking(core, move |c| c.update_profiles_bulk(&ids, &p)).await
        }
        "assignUnusedProxies" => {
            let ids = arg(&a, 0);
            blocking(core, move |c| c.assign_unused_proxies(&ids)).await
        }
        "applyProxyLocale" => {
            let ids = arg(&a, 0);
            blocking(core, move |c| c.apply_proxy_locale(&ids)).await
        }
        "importCookies" => out(core.import_cookies(&id(&a, 0), &arg(&a, 1)).await),
        "listExtensions" => blocking(core, |c| c.list_extensions()).await,
        "deleteExtension" => {
            let i = id(&a, 0);
            blocking(core, move |c| c.delete_extension(&i)).await
        }
        "setProfileExtensions" => {
            let (i, v) = (id(&a, 0), arg(&a, 1));
            blocking(core, move |c| c.set_profile_extensions(&i, &v)).await
        }
        "setGroupExtensions" => {
            let (i, v) = (id(&a, 0), arg(&a, 1));
            blocking(core, move |c| c.set_group_extensions(&i, &v)).await
        }
        "listGroupExtensions" => blocking(core, |c| c.list_group_extensions()).await,
        "launch" => {
            // Giao diện gọi launch(id) không có tuỳ chọn; tham số thứ hai (nếu có) đi thẳng vào lõi để lõi tự kiểm.
            let opts = a.get(1).cloned();
            out(core.launch(&id(&a, 0), opts.as_ref()).await)
        }
        "stop" => {
            core.stop(&id(&a, 0)).await;
            Ok(json!(null))
        }
        _ => Err(format!("Phương thức không hợp lệ: {method}")),
    }
}
