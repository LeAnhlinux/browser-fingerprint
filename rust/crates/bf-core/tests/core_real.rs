// Chạy: BF_TEST_ENGINES_DIR=$PWD/../packages/core/.engines cargo test -p bf-core --test core_real -- --ignored --test-threads=1
// Dịch từ packages/core/test/engine/cookies-extensions.test.ts, cộng cập nhật extension tại chỗ và khoá CapMonster.
mod ext_support;
use bf_core::cdp::CdpSession;
use bf_core::extensions::crx::extension_id_from_key;
use bf_core::facade::CoreOptions;
use bf_core::secrets::SecretBox;
use bf_core::Core;
use ext_support::{make_crx3, zip_of};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

struct Plain;
impl SecretBox for Plain {
    fn encrypt(&self, p: &str) -> bf_core::error::Result<String> {
        Ok(format!("enc:{p}"))
    }
    fn decrypt(&self, c: &str) -> bf_core::error::Result<String> {
        Ok(c.trim_start_matches("enc:").to_string())
    }
}

/// Core với thư mục dữ liệu tạm riêng; Drop dừng mọi nhân kể cả khi `assert` thất bại.
struct Env {
    core: Arc<Core>,
    tmp: tempfile::TempDir,
}

impl Drop for Env {
    fn drop(&mut self) {
        let core = self.core.clone();
        tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(core.shutdown()));
    }
}

impl Env {
    fn data(&self) -> PathBuf {
        self.tmp.path().join("data")
    }
}

fn env() -> Option<Env> {
    let Ok(dir) = std::env::var("BF_TEST_ENGINES_DIR") else {
        eprintln!("bỏ qua: chưa đặt BF_TEST_ENGINES_DIR");
        return None;
    };
    let tmp = tempfile::tempdir().unwrap();
    let mut opts = CoreOptions::new(tmp.path().join("data"), Arc::new(Plain));
    opts.engines_dir = Some(PathBuf::from(dir));
    let core = Core::new(opts).unwrap();
    if !core.info().unwrap().engine_installed {
        eprintln!("bỏ qua: chưa có nhân trong BF_TEST_ENGINES_DIR");
        return None;
    }
    Some(Env { core, tmp })
}

macro_rules! need_env {
    () => {
        match env() {
            Some(e) => e,
            None => return,
        }
    };
}

fn future() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 30 * 86_400
}

const HEADLESS: &str = r#"{"headless":true}"#;

async fn launch(core: &Core, id: &str) -> bf_core::launcher::RunInfo {
    let o: Value = serde_json::from_str(HEADLESS).unwrap();
    core.launch(id, Some(&o)).await.unwrap_or_else(|e| panic!("launch: {e}"))
}

fn extension_files(name: &str) -> Vec<u8> {
    let m = serde_json::to_vec(&json!({ "manifest_version": 3, "name": name, "version": "1.0", "background": { "service_worker": "sw.js" } })).unwrap();
    zip_of(&[("manifest.json", &m), ("sw.js", "console.log(\"sẵn sàng\")".as_bytes())])
}

async fn extension_targets(cdp_url: &str, wanted: usize) -> Vec<String> {
    let cdp = CdpSession::open(cdp_url, Duration::from_secs(10)).await.unwrap();
    let mut urls: Vec<String> = Vec::new();
    for _ in 0..100 {
        let r = cdp.call("Target.getTargets", json!({})).await.unwrap();
        urls = r["targetInfos"].as_array().unwrap().iter().filter_map(|t| t["url"].as_str()).filter(|u| u.starts_with("chrome-extension://")).map(String::from).collect();
        if urls.len() >= wanted {
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    cdp.close();
    urls
}

fn cookies_of(json: &str) -> Vec<Value> {
    serde_json::from_str(json).unwrap()
}

fn find<'a>(v: &'a [Value], name: &str) -> &'a Value {
    v.iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("thiếu cookie {name}"))
}

fn subset(actual: &Value, expected: Value) {
    for (k, v) in expected.as_object().unwrap() {
        assert_eq!(&actual[k], v, "trường {k} của {actual}");
    }
}

fn write(path: &Path, data: &[u8]) -> PathBuf {
    std::fs::write(path, data).unwrap();
    path.to_path_buf()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn cookies_idle_profile_import_skip_session_and_export() {
    let env = need_env!();
    let core = &env.core;
    let f = future();
    let p = core.create_profile(&json!({ "name": "cookie-dung" })).unwrap();
    let text = json!([
        { "domain": ".example.com", "name": "sid", "value": "abc", "path": "/", "secure": true, "httpOnly": true, "sameSite": "no_restriction", "expirationDate": f },
        { "domain": "www.example.com", "name": "host", "value": "1", "hostOnly": true, "expirationDate": f },
        { "domain": "example.org", "name": "__Host-h", "value": "2", "secure": true, "path": "/", "expirationDate": f },
        { "domain": ".example.com", "name": "phien", "value": "x" },
    ])
    .to_string();
    let r = core.import_cookies(&p.id, &Value::String(text)).await.unwrap();
    assert_eq!((r.imported, r.failed, r.session_skipped, r.errors.len()), (3, 0, 1, 0), "{r:?}");
    assert!(core.get_profile(&p.id).unwrap().run.is_none());
    let out = cookies_of(&core.export_cookies(&p.id).await.unwrap().json);
    let mut names: Vec<&str> = out.iter().filter_map(|c| c["name"].as_str()).collect();
    names.sort();
    assert_eq!(names, ["__Host-h", "host", "sid"]);
    subset(find(&out, "sid"), json!({ "domain": ".example.com", "hostOnly": false, "sameSite": "no_restriction", "httpOnly": true }));
    subset(find(&out, "host"), json!({ "domain": "www.example.com", "hostOnly": true }));
    assert!(core.get_profile(&p.id).unwrap().run.is_none());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn cookies_running_profile_keeps_session_cookies_netscape_no_stop() {
    let env = need_env!();
    let core = &env.core;
    let p = core.create_profile(&json!({ "name": "cookie-chay" })).unwrap();
    launch(core, &p.id).await;
    let text = format!(".example.net\tTRUE\t/\tTRUE\t{}\ttok\txyz\nexample.net\tFALSE\t/\tFALSE\t0\tphien\t1", future());
    let r = core.import_cookies(&p.id, &Value::String(text)).await.unwrap();
    assert_eq!(serde_json::to_value(r.format).unwrap(), json!("netscape"));
    assert_eq!((r.imported, r.failed, r.session_skipped), (2, 0, 0), "{r:?}");
    assert!(core.get_profile(&p.id).unwrap().run.is_some());
    let out = cookies_of(&core.export_cookies(&p.id).await.unwrap().json);
    assert_eq!(find(&out, "phien")["session"], true);
    assert_eq!(find(&out, "tok")["session"], false);
    core.stop(&p.id).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn cookies_export_then_import_into_other_profile_round_trips() {
    let env = need_env!();
    let core = &env.core;
    let a = core.create_profile(&json!({ "name": "nguon" })).unwrap();
    let b = core.create_profile(&json!({ "name": "dich" })).unwrap();
    let text = json!([{ "domain": ".example.com", "name": "k", "value": "v", "expirationDate": future(), "secure": true, "sameSite": "lax" }]).to_string();
    core.import_cookies(&a.id, &Value::String(text)).await.unwrap();
    let exported = core.export_cookies(&a.id).await.unwrap();
    let r = core.import_cookies(&b.id, &Value::String(exported.json.clone())).await.unwrap();
    assert_eq!((r.imported, r.failed, r.errors.len()), (exported.count, 0, 0), "{r:?}");
    let back: Value = serde_json::from_str(&core.export_cookies(&b.id).await.unwrap().json).unwrap();
    let orig: Value = serde_json::from_str(&exported.json).unwrap();
    assert_eq!(back, orig);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn extension_from_crx_loads_with_id_from_public_key() {
    let env = need_env!();
    let core = &env.core;
    let key = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ext-key.der")).unwrap();
    let crx = write(&env.tmp.path().join("vi.crx"), &make_crx3(&extension_files("Ví CRX"), &key, &[]));
    let ext = core.add_extension(&crx).await.unwrap();
    assert_eq!(ext.name, "Ví CRX");
    let p = core.create_profile(&json!({ "name": "co-vi", "extensionIds": [ext.id] })).unwrap();
    let run = launch(core, &p.id).await;
    let urls = extension_targets(&run.cdp_url, 1).await;
    let want = format!("chrome-extension://{}/", extension_id_from_key(&key));
    assert!(urls.iter().any(|u| u.starts_with(&want)), "{urls:?} không có {want}");
    core.stop(&p.id).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn extension_group_plus_own_loaded_outside_group_not() {
    let env = need_env!();
    let core = &env.core;
    let dir = env.tmp.path().join("ext-src");
    std::fs::create_dir_all(&dir).unwrap();
    let m = serde_json::to_vec(&json!({ "manifest_version": 3, "name": "Ví thư mục", "version": "1.0", "background": { "service_worker": "sw.js" } })).unwrap();
    write(&dir.join("manifest.json"), &m);
    write(&dir.join("sw.js"), "console.log(\"sẵn sàng\")".as_bytes());
    let from_folder = core.add_extension(&dir).await.unwrap();
    let zip = write(&env.tmp.path().join("khac.zip"), &extension_files("Ví zip"));
    let from_zip = core.add_extension(&zip).await.unwrap();
    let g = core.create_group("airdrop").unwrap();
    core.set_group_extensions(&g.id, &json!([from_folder.id])).unwrap();
    let in_group = core.create_profile(&json!({ "name": "trong-nhom", "groupId": g.id, "extensionIds": [from_zip.id] })).unwrap();
    let outside = core.create_profile(&json!({ "name": "ngoai-nhom" })).unwrap();
    let a = launch(core, &in_group.id).await;
    let b = launch(core, &outside.id).await;
    let ids: std::collections::HashSet<String> = extension_targets(&a.cdp_url, 2).await.iter().map(|u| u.split('/').nth(2).unwrap().to_string()).collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert!(extension_targets(&b.cdp_url, 1).await.is_empty());
    core.stop(&in_group.id).await;
    core.stop(&outside.id).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn extension_in_place_update_keeps_id_and_data() {
    let env = need_env!();
    let core = &env.core;
    let key = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ext-key.der")).unwrap();
    let ext_id = extension_id_from_key(&key);
    let m1 = serde_json::to_vec(&json!({
        "manifest_version": 3, "name": "Cap nhat", "version": "1.0", "permissions": ["storage"], "background": { "service_worker": "sw.js" }
    }))
    .unwrap();
    let sw1 = r#"chrome.runtime.onInstalled.addListener((d) => { if (d.reason === "install") chrome.storage.local.set({ ok: 1 }); });"#;
    let v1 = write(&env.tmp.path().join("v1.crx"), &make_crx3(&zip_of(&[("manifest.json", &m1), ("sw.js", sw1.as_bytes())]), &key, &[]));
    let ext = core.add_extension(&v1).await.unwrap();
    let p = core.create_profile(&json!({ "name": "cap-nhat" })).unwrap();
    core.set_profile_extensions(&p.id, &json!([ext.id])).unwrap();
    let run = launch(core, &p.id).await;
    let want = format!("chrome-extension://{ext_id}/");
    assert!(extension_targets(&run.cdp_url, 1).await.iter().any(|u| u.starts_with(&want)));
    let data = env.data().join("profiles").join(&p.id).join("Default").join("Local Extension Settings").join(&ext_id);
    for _ in 0..100 {
        if data.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    core.stop(&p.id).await;
    assert!(data.exists(), "thiếu {}", data.display());

    let m2 = serde_json::to_vec(&json!({
        "manifest_version": 3, "name": "Cap nhat", "version": "2.0", "permissions": ["storage"], "background": { "service_worker": "sw.js" }
    }))
    .unwrap();
    let v2 = write(&env.tmp.path().join("v2.zip"), &zip_of(&[("manifest.json", &m2), ("sw.js", b"console.log(2)")]));
    let up = core.update_extension_files(&ext.id, &v2).await.unwrap();
    assert_eq!((up.before.version.as_str(), up.after.version.as_str()), ("1.0", "2.0"));
    assert_eq!(up.after.id, ext.id);

    let run = launch(core, &p.id).await;
    let urls = extension_targets(&run.cdp_url, 1).await;
    assert!(urls.iter().any(|u| u.starts_with(&want)), "ID đổi sau khi cập nhật: {urls:?}");
    assert!(data.exists(), "dữ liệu extension mất sau khi cập nhật");
    // Dữ liệu do v1 ghi phải còn: v2 không ghi gì vào storage, nên chỉ đọc lại được nếu cập nhật giữ dữ liệu.
    let cdp = CdpSession::open(&run.cdp_url, Duration::from_secs(10)).await.unwrap();
    let mut value = Value::Null;
    'outer: for _ in 0..100 {
        let r = cdp.call("Target.getTargets", json!({})).await.unwrap();
        for t in r["targetInfos"].as_array().unwrap() {
            if t["type"] == "service_worker" && t["url"].as_str().is_some_and(|u| u.starts_with(&want)) {
                let ws = format!("ws://127.0.0.1:{}/devtools/page/{}", run.cdp_port, t["targetId"].as_str().unwrap());
                let sw = CdpSession::open(&ws, Duration::from_secs(10)).await.unwrap();
                let r = sw.call("Runtime.evaluate", json!({ "expression": "chrome.storage.local.get('ok').then(r => r.ok)", "awaitPromise": true, "returnByValue": true })).await.unwrap();
                sw.close();
                value = r["result"]["value"].clone();
                break 'outer;
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    cdp.close();
    assert_eq!(value, json!(1), "chrome.storage.local của v1 mất sau khi cập nhật");
    core.stop(&p.id).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn capmonster_key_written_on_launch_and_cleared() {
    let env = need_env!();
    let core = &env.core;
    let src = env.tmp.path().join("capmonster-src");
    std::fs::create_dir_all(&src).unwrap();
    let m = serde_json::to_vec(&json!({ "manifest_version": 3, "name": "CapMonster Cloud", "version": "1.0", "background": { "service_worker": "sw.js" } })).unwrap();
    write(&src.join("manifest.json"), &m);
    write(&src.join("sw.js"), b"console.log(1)");
    write(&src.join("defaultSettings.json"), br#"{"clientKey":""}"#);
    let ext = core.add_extension(&src).await.unwrap();
    core.set_capmonster_key(&json!("ABCDEFGH1234")).unwrap();
    let p = core.create_profile(&json!({ "name": "cap" })).unwrap();
    core.set_profile_extensions(&p.id, &json!([ext.id])).unwrap();
    let settings = env.data().join("extensions").join(&ext.id).join("defaultSettings.json");
    let key_in_file = || -> String {
        let v: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        v["clientKey"].as_str().unwrap().to_string()
    };
    launch(core, &p.id).await;
    assert_eq!(key_in_file(), "ABCDEFGH1234");
    core.stop(&p.id).await;
    core.set_capmonster_key(&Value::Null).unwrap();
    assert_eq!(key_in_file(), "");
}
