//! Dịch từ `Core: đo và đổi vân tay` (core-fingerprint.test.ts) và phần nạp extension của core.ts.
mod core_support;
use bf_core::store::NewExtension;
use core_support::*;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn sample_probe() -> bf_core::fingerprint_probe::ProbeResult {
    bf_core::fingerprint_probe::ProbeResult {
        user_agent: "UA".into(),
        platform: "MacIntel".into(),
        cores: Some(8),
        memory: Some(8.0),
        gpu_vendor: Some("V".into()),
        gpu_renderer: Some("R".into()),
        languages: vec!["vi-VN".into()],
        timezone: "Asia/Ho_Chi_Minh".into(),
    }
}

#[tokio::test]
async fn measure_saves_until_fingerprint_params_change() {
    let env = env().await;
    *env.hooks.probe.lock().unwrap() = Ok(sample_probe());
    let p = env.core.create_profile(&json!({ "name": "a", "platform": "windows" })).unwrap();
    assert!(env.core.get_profile(&p.id).unwrap().fingerprint.is_none());
    let snap = env.core.measure_fingerprint(&p.id).await.unwrap();
    assert_eq!(snap.engine_version, "1.2.3");
    assert_eq!(snap.user_agent, "UA");
    assert_eq!(snap.gpu_renderer.as_deref(), Some("R"));
    assert_eq!(env.core.get_profile(&p.id).unwrap().fingerprint.unwrap().gpu_renderer.as_deref(), Some("R"));
    env.core.update_profile(&p.id, &json!({ "notes": "ghi chú" })).unwrap();
    assert!(env.core.get_profile(&p.id).unwrap().fingerprint.is_some());
    env.core.update_profile(&p.id, &json!({ "hardwareConcurrency": 4 })).unwrap();
    assert!(env.core.get_profile(&p.id).unwrap().fingerprint.is_none());
}

#[tokio::test]
async fn regenerate_changes_seed_and_drops_snapshot() {
    let env = env().await;
    *env.hooks.probe.lock().unwrap() = Ok(sample_probe());
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    env.core.measure_fingerprint(&p.id).await.unwrap();
    let mut rx = env.core.subscribe();
    let next = env.core.regenerate_fingerprint(&p.id).unwrap();
    assert_ne!(next.seed, p.seed);
    assert!(env.core.get_profile(&p.id).unwrap().fingerprint.is_none());
    assert_eq!(drain(&mut rx), vec![p.id.clone()]);
    assert_eq!(env.core.regenerate_fingerprint("nope").unwrap_err().to_string(), "Không tìm thấy hồ sơ");
}

#[tokio::test]
async fn double_measure_runs_probe_once() {
    let env = env().await;
    *env.hooks.probe.lock().unwrap() = Ok(sample_probe());
    *env.hooks.probe_delay.lock().unwrap() = Duration::from_millis(100);
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let (a, b) = tokio::join!(env.core.measure_fingerprint(&p.id), env.core.measure_fingerprint(&p.id));
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(env.hooks.probes.load(Ordering::SeqCst), 1);
    // Xong rồi thì lần gọi sau đo lại.
    env.core.measure_fingerprint(&p.id).await.unwrap();
    assert_eq!(env.hooks.probes.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn edited_during_measure_is_not_saved() {
    let env = env().await;
    *env.hooks.probe.lock().unwrap() = Ok(sample_probe());
    *env.hooks.probe_delay.lock().unwrap() = Duration::from_millis(200);
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let core = env.core.clone();
    let id = p.id.clone();
    let pending = tokio::spawn(async move { core.measure_fingerprint(&id).await });
    while env.hooks.probes.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    env.core.regenerate_fingerprint(&p.id).unwrap();
    pending.await.unwrap().unwrap();
    assert!(env.core.get_profile(&p.id).unwrap().fingerprint.is_none());
}

#[tokio::test]
async fn measure_fails_without_engine() {
    let env = env_with(|o| o.engine = Some(Arc::new(Eng { installed: false }))).await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    assert!(env.core.measure_fingerprint(&p.id).await.unwrap_err().to_string().contains("Chưa cài nhân"));
}

/// Tạo extension giả: thư mục `data/extensions/<id>` kèm dòng DB, gắn vào hồ sơ.
fn add_ext(env: &Env, profile_id: &str, id: &str, name: &str, with_manifest: bool) {
    let dir = env.data().join("extensions").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    if with_manifest {
        std::fs::write(dir.join("manifest.json"), r#"{"name":"x","version":"1"}"#).unwrap();
    }
    let g = env.core.store().lock();
    g.create_extension(NewExtension { id: id.into(), name: name.into(), version: "1".into(), path: dir.to_string_lossy().into() }).unwrap();
    g.set_profile_extensions(profile_id, &[id.to_string()]).unwrap();
}

#[tokio::test]
async fn launch_fails_when_extension_files_missing() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    add_ext(&env, &p.id, "ext1", "X", true);
    std::fs::remove_file(env.data().join("extensions/ext1/manifest.json")).unwrap();
    let e = env.core.launch(&p.id, None).await.unwrap_err();
    assert_eq!(e.to_string(), "Thiếu file của extension \"X\". Hãy xoá rồi thêm lại extension này.");
    assert!(env.launch.spawned.lock().unwrap().is_empty());
}

#[tokio::test]
async fn launch_fails_when_extension_busy_and_works_after() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    add_ext(&env, &p.id, "ext1", "X", true);
    env.core.mark_extension_busy_for_test("ext1", true);
    let e = env.core.launch(&p.id, None).await.unwrap_err();
    assert_eq!(e.to_string(), "Đang cập nhật extension \"X\". Hãy mở lại hồ sơ sau giây lát.");
    assert!(env.launch.spawned.lock().unwrap().is_empty());
    env.core.mark_extension_busy_for_test("ext1", false);
    env.core.launch(&p.id, None).await.unwrap();
    let args = env.launch.spawned.lock().unwrap()[0].clone();
    assert!(args.iter().any(|a| a.starts_with("--load-extension=") && a.contains("ext1")), "{args:?}");
}
