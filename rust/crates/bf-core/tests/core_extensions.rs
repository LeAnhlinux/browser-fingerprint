//! Dịch từ core-extensions.test.ts và core-extension-update.test.ts.
//! Bỏ khối `listener change ném lỗi…`: `broadcast` của Rust không cho người nghe ném lỗi ngược vào Core.
mod core_support;
mod ext_support;
use core_support::*;
use ext_support::*;
use serde_json::json;
use std::path::{Path, PathBuf};

fn ext_folder(env: &Env, name: &str, with_manifest: bool) -> PathBuf {
    let dir = tempfile::tempdir_in(env.data()).unwrap().keep();
    if with_manifest {
        std::fs::write(dir.join("manifest.json"), manifest(name, "1.0")).unwrap();
    }
    std::fs::write(dir.join("bg.js"), "x").unwrap();
    dir
}

fn file(env: &Env, name: &str, data: &[u8]) -> PathBuf {
    let p = env.data().join(name);
    std::fs::write(&p, data).unwrap();
    p
}

fn zip_v(name: &str, version: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let m = manifest(name, version);
    let mut files: Vec<(&str, &[u8])> = vec![("manifest.json", &m)];
    for (k, v) in extra {
        files.push((k, v.as_bytes()));
    }
    zip_of(&files)
}

fn ext_path(env: &Env, id: &str) -> PathBuf {
    env.data().join("extensions").join(id)
}

fn manifest_of(env: &Env, id: &str) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(ext_path(env, id).join("manifest.json")).unwrap()).unwrap()
}

fn load_flag(args: &[String]) -> Vec<String> {
    args.iter().find_map(|a| a.strip_prefix("--load-extension=")).map(|s| s.split(',').map(String::from).collect()).unwrap_or_default()
}

fn err<T: std::fmt::Debug>(r: bf_core::error::Result<T>) -> String {
    r.unwrap_err().to_string()
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

fn profile_ids(env: &Env) -> Vec<(String, Vec<String>)> {
    env.core.list_profiles(&Default::default()).unwrap().into_iter().map(|p| (p.profile.name, p.extension_ids)).collect()
}

#[tokio::test]
async fn add_copies_writes_db_and_emits_change() {
    let env = env().await;
    let mut rx = env.core.subscribe();
    let ext = env.core.add_extension(&ext_folder(&env, "Ví A", true)).await.unwrap();
    assert_eq!((ext.name.as_str(), ext.version.as_str()), ("Ví A", "1.0"));
    assert_eq!(ext.path, ext_path(&env, &ext.id).to_string_lossy());
    assert!(ext_path(&env, &ext.id).join("manifest.json").exists());
    assert_eq!(env.core.list_extensions().unwrap().iter().map(|e| e.id.clone()).collect::<Vec<_>>(), vec![ext.id.clone()]);
    assert_eq!(drain(&mut rx).len(), 1);
}

#[tokio::test]
async fn add_failure_leaves_nothing() {
    let env = env().await;
    assert_eq!(err(env.core.add_extension(&ext_folder(&env, "x", false)).await), "Không tìm thấy manifest.json trong extension");
    assert_eq!(err(env.core.add_extension(Path::new("")).await), "Tham số không hợp lệ");
    assert!(env.core.list_extensions().unwrap().is_empty());
    assert!(names(&env.data().join("extensions")).is_empty());
}

#[tokio::test]
async fn launch_loads_union_of_own_and_group_extensions() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "A", true)).await.unwrap();
    let b = env.core.add_extension(&ext_folder(&env, "B", true)).await.unwrap();
    let g = env.core.create_group("g").unwrap();
    let p = env.core.create_profile(&json!({"name": "p", "groupId": g.id, "extensionIds": [a.id]})).unwrap();
    let q = env.core.create_profile(&json!({"name": "q"})).unwrap();
    env.core.set_group_extensions(&g.id, &json!([a.id, b.id])).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    env.core.launch(&q.id, None).await.unwrap();
    let spawned = env.launch.spawned.lock().unwrap().clone();
    let mut got = load_flag(&spawned[0]);
    got.sort();
    let mut want = vec![ext_path(&env, &a.id).to_string_lossy().into_owned(), ext_path(&env, &b.id).to_string_lossy().into_owned()];
    want.sort();
    assert_eq!(got, want);
    assert!(load_flag(&spawned[1]).is_empty());
}

#[tokio::test]
async fn profile_create_update_with_extension_ids() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "A", true)).await.unwrap();
    let b = env.core.add_extension(&ext_folder(&env, "B", true)).await.unwrap();
    let p = env.core.create_profile(&json!({"name": "p", "extensionIds": [a.id, a.id]})).unwrap();
    assert_eq!(profile_ids(&env), vec![("p".to_string(), vec![a.id.clone()])]);
    env.core.update_profile(&p.id, &json!({"name": "p2"})).unwrap();
    assert_eq!(profile_ids(&env), vec![("p2".to_string(), vec![a.id.clone()])]);
    env.core.update_profile(&p.id, &json!({"extensionIds": [b.id]})).unwrap();
    assert_eq!(profile_ids(&env), vec![("p2".to_string(), vec![b.id.clone()])]);
    env.core.set_profile_extensions(&p.id, &json!([])).unwrap();
    assert_eq!(profile_ids(&env), vec![("p2".to_string(), vec![])]);
}

#[tokio::test]
async fn unknown_extension_rejected_without_changes() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "A", true)).await.unwrap();
    assert_eq!(err(env.core.create_profile(&json!({"name": "p", "extensionIds": ["không-có"]}))), "Không tìm thấy extension");
    assert!(env.core.list_profiles(&Default::default()).unwrap().is_empty());
    let p = env.core.create_profile(&json!({"name": "p", "extensionIds": [a.id]})).unwrap();
    assert_eq!(err(env.core.update_profile(&p.id, &json!({"name": "đổi", "extensionIds": ["không-có"]}))), "Không tìm thấy extension");
    assert_eq!(profile_ids(&env), vec![("p".to_string(), vec![a.id.clone()])]);
    assert_eq!(err(env.core.set_profile_extensions(&p.id, &json!("e1"))), "Danh sách extension không hợp lệ");
    let many: Vec<_> = (0..101).map(|_| a.id.clone()).collect();
    assert_eq!(err(env.core.set_profile_extensions(&p.id, &json!(many))), "Tối đa 100 extension");
    assert_eq!(err(env.core.set_profile_extensions("không-có", &json!([a.id]))), "Không tìm thấy hồ sơ");
    assert_eq!(err(env.core.set_group_extensions("không-có", &json!([a.id]))), "Không tìm thấy nhóm");
}

#[tokio::test]
async fn group_assignment_and_listing() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "A", true)).await.unwrap();
    let g = env.core.create_group("g").unwrap();
    env.core.set_group_extensions(&g.id, &json!([a.id])).unwrap();
    assert_eq!(env.core.list_group_extensions().unwrap(), [(g.id.clone(), vec![a.id.clone()])].into_iter().collect());
    env.core.set_group_extensions(&g.id, &json!([])).unwrap();
    assert!(env.core.list_group_extensions().unwrap().is_empty());
}

#[tokio::test]
async fn delete_blocked_while_running_then_removes_files_and_links() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "A", true)).await.unwrap();
    let p = env.core.create_profile(&json!({"name": "ví-1", "extensionIds": [a.id]})).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    assert_eq!(err(env.core.delete_extension(&a.id)), "Extension đang được dùng bởi hồ sơ đang chạy: ví-1. Hãy dừng các hồ sơ đó trước.");
    env.core.stop(&p.id).await;
    env.core.delete_extension(&a.id).unwrap();
    assert!(env.core.list_extensions().unwrap().is_empty());
    assert!(!ext_path(&env, &a.id).exists());
    assert_eq!(profile_ids(&env), vec![("ví-1".to_string(), vec![])]);
    assert_eq!(err(env.core.delete_extension(&a.id)), "Không tìm thấy extension");
}

#[tokio::test]
async fn deleting_profile_or_group_cleans_links() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "A", true)).await.unwrap();
    let g = env.core.create_group("g").unwrap();
    let p = env.core.create_profile(&json!({"name": "p", "extensionIds": [a.id]})).unwrap();
    env.core.set_group_extensions(&g.id, &json!([a.id])).unwrap();
    env.core.delete_profile(&p.id).unwrap();
    env.core.delete_group(&g.id).unwrap();
    let s = env.core.store().lock();
    assert!(s.profile_extension_links().unwrap().is_empty());
    assert!(s.group_extension_links().unwrap().is_empty());
}

#[tokio::test]
async fn missing_extension_files_block_launch() {
    let env = env().await;
    let a = env.core.add_extension(&ext_folder(&env, "Ví A", true)).await.unwrap();
    let p = env.core.create_profile(&json!({"name": "p", "extensionIds": [a.id]})).unwrap();
    std::fs::remove_dir_all(ext_path(&env, &a.id)).unwrap();
    assert_eq!(err(env.core.launch(&p.id, None).await), "Thiếu file của extension \"Ví A\". Hãy xoá rồi thêm lại extension này.");
    assert!(env.launch.spawned.lock().unwrap().is_empty());
}

// ---- core-extension-update.test.ts ----

#[tokio::test]
async fn update_replaces_files_keeps_id_dir_and_assignments() {
    let env = env().await;
    let ext = env.core.add_extension(&file(&env, "a.zip", &zip_v("Ví A", "1.0", &[("old.js", "cũ")]))).await.unwrap();
    let g = env.core.create_group("G").unwrap();
    env.core.set_group_extensions(&g.id, &json!([ext.id])).unwrap();
    let p = env.core.create_profile(&json!({"name": "p", "extensionIds": [ext.id]})).unwrap();
    let r = env.core.update_extension_files(&ext.id, &file(&env, "b.zip", &zip_v("Ví A", "2.0", &[("new.js", "mới")]))).await.unwrap();
    assert_eq!(r.before.version, "1.0");
    assert_eq!((r.after.id.as_str(), r.after.name.as_str(), r.after.version.as_str()), (ext.id.as_str(), "Ví A", "2.0"));
    assert!(ext_path(&env, &ext.id).join("new.js").exists());
    assert!(!ext_path(&env, &ext.id).join("old.js").exists());
    assert_eq!(env.core.list_extensions().unwrap().len(), 1);
    assert_eq!(env.core.get_profile(&p.id).unwrap().extension_ids, vec![ext.id.clone()]);
    assert_eq!(env.core.list_group_extensions().unwrap()[&g.id], vec![ext.id.clone()]);
    env.core.launch(&p.id, None).await.unwrap();
    let spawned = env.launch.spawned.lock().unwrap().clone();
    assert_eq!(load_flag(&spawned[0]), vec![ext_path(&env, &ext.id).to_string_lossy().into_owned()]);
}

#[tokio::test]
async fn crx_then_zip_update_keeps_key() {
    let env = env().await;
    let key = fake_key(3);
    let ext = env.core.add_extension(&file(&env, "v1.crx", &make_crx3(&zip_v("A", "1.0", &[]), &key, &[]))).await.unwrap();
    let dir = ext_path(&env, &ext.id);
    let k1 = bf_core::extensions::files::read_manifest_key(&dir).unwrap();
    assert!(k1.is_some());
    let up = env.core.update_extension_files(&ext.id, &file(&env, "v2.zip", &zip_v("A", "2.0", &[]))).await.unwrap();
    assert_eq!((up.before.version.as_str(), up.after.version.as_str()), ("1.0", "2.0"));
    assert_eq!(bf_core::extensions::files::read_manifest_key(&dir).unwrap(), k1);
    assert_eq!(manifest_of(&env, &ext.id)["version"], "2.0");
    assert_eq!(names(&env.data().join("extensions")), vec![ext.id.clone()]);
}

#[tokio::test]
async fn same_key_accepted_other_key_rejected() {
    let env = env().await;
    let key = fake_key(3);
    let ext = env.core.add_extension(&file(&env, "a.crx", &make_crx3(&zip_v("Ví", "1.0", &[]), &key, &[]))).await.unwrap();
    env.core.update_extension_files(&ext.id, &file(&env, "b.crx", &make_crx3(&zip_v("Ví", "1.2", &[]), &key, &[]))).await.unwrap();
    assert_eq!(manifest_of(&env, &ext.id)["version"], "1.2");
    let e = err(env.core.update_extension_files(&ext.id, &file(&env, "c.crx", &make_crx3(&zip_v("Khác", "9.0", &[]), &fake_key(9), &[]))).await);
    assert!(e.contains("extension khác"), "{e}");
    assert_eq!(manifest_of(&env, &ext.id)["version"], "1.2");
    assert_eq!(env.core.list_extensions().unwrap()[0].version, "1.2");
}

#[tokio::test]
async fn zip_installed_then_crx_update_drops_key() {
    let env = env().await;
    let ext = env.core.add_extension(&file(&env, "a.zip", &zip_v("Ví", "1.0", &[]))).await.unwrap();
    env.core.update_extension_files(&ext.id, &file(&env, "b.crx", &make_crx3(&zip_v("Ví", "2.0", &[]), &fake_key(4), &[]))).await.unwrap();
    assert!(manifest_of(&env, &ext.id).get("key").is_none());
    assert_eq!(manifest_of(&env, &ext.id)["version"], "2.0");
}

#[tokio::test]
async fn corrupt_file_leaves_old_extension_and_no_temp_dirs() {
    let env = env().await;
    let ext = env.core.add_extension(&file(&env, "a.zip", &zip_v("Ví", "1.0", &[]))).await.unwrap();
    assert!(env.core.update_extension_files(&ext.id, &file(&env, "b.zip", "không phải zip".as_bytes())).await.is_err());
    assert_eq!(manifest_of(&env, &ext.id)["version"], "1.0");
    assert_eq!(names(&env.data().join("extensions")), vec![ext.id.clone()]);
}

#[tokio::test]
async fn running_profile_blocks_update() {
    let env = env().await;
    let ext = env.core.add_extension(&file(&env, "a.zip", &zip_v("Ví", "1.0", &[]))).await.unwrap();
    let p = env.core.create_profile(&json!({"name": "Đang chạy", "extensionIds": [ext.id]})).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    let e = err(env.core.update_extension_files(&ext.id, &file(&env, "b.zip", &zip_v("Ví", "2.0", &[]))).await);
    assert!(e.contains("Đang chạy"), "{e}");
    assert_eq!(manifest_of(&env, &ext.id)["version"], "1.0");
}

#[tokio::test]
async fn update_unknown_id_or_empty_source() {
    let env = env().await;
    let b = file(&env, "b.zip", &zip_v("Ví", "2.0", &[]));
    assert_eq!(err(env.core.update_extension_files("khong-co", &b).await), "Không tìm thấy extension");
    assert_eq!(err(env.core.update_extension_files("x", Path::new("")).await), "Tham số không hợp lệ");
}

#[tokio::test]
async fn update_survives_caller_cancellation() {
    let env = env().await;
    let ext = env.core.add_extension(&file(&env, "a.zip", &zip_v("Ví", "1.0", &[]))).await.unwrap();
    let src = file(&env, "b.zip", &zip_v("Ví", "2.0", &[("new.js", "mới")]));
    let (core, id) = (env.core.clone(), ext.id.clone());
    let h = tokio::spawn(async move { core.update_extension_files(&id, &src).await });
    tokio::task::yield_now().await;
    h.abort();
    for _ in 0..100 {
        if env.core.list_extensions().unwrap()[0].version == "2.0" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(env.core.list_extensions().unwrap()[0].version, "2.0");
    assert!(ext_path(&env, &ext.id).join("new.js").exists());
}
