use bf_api::variant::{copy_from_main, main_app_running, Variant};
use std::fs;
use std::path::Path;

fn w(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn make_source(root: &Path) {
    w(root, "db.sqlite", "db");
    w(root, "profiles/p1/Default/Cookies", "ck");
    w(root, "extensions/e1/manifest.json", "{}");
    w(root, "api-token", "tok");
    w(root, "Local State", "ls");
    w(root, "engines/148/marker", "eng");
    w(root, "khac.txt", "x");
}

#[cfg(unix)]
fn set_tree_mode(dir: &Path, dir_mode: u32, file_mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if e.file_type().unwrap().is_dir() {
            // Đổi con trước, rồi mới đổi thư mục (để mở lại được khi khôi phục).
            if dir_mode & 0o200 != 0 {
                fs::set_permissions(&p, fs::Permissions::from_mode(dir_mode)).unwrap();
                set_tree_mode(&p, dir_mode, file_mode);
            } else {
                set_tree_mode(&p, dir_mode, file_mode);
                fs::set_permissions(&p, fs::Permissions::from_mode(dir_mode)).unwrap();
            }
        } else {
            fs::set_permissions(&p, fs::Permissions::from_mode(file_mode)).unwrap();
        }
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(dir_mode)).unwrap();
}

#[test]
fn identifiers_names_ports() {
    assert_eq!(Variant::from_identifier("local.browserfingerprint.beta"), Variant::Beta);
    assert_eq!(Variant::from_identifier("local.browserfingerprint.app"), Variant::Main);
    assert_eq!(Variant::Main.app_name(), "Browser Fingerprint");
    assert_eq!(Variant::Beta.app_name(), "Browser Fingerprint Beta");
    assert_eq!(Variant::Main.default_port(), 47800);
    assert_eq!(Variant::Beta.default_port(), 47801);
    assert!(Variant::Beta.data_dir().ends_with("Browser Fingerprint Beta"));
    assert!(Variant::Main.data_dir().ends_with("Browser Fingerprint"));
}

#[cfg(unix)]
#[test]
fn copies_expected_items_and_hard_links_engines() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let t = tempfile::tempdir().unwrap();
    let (src, dst) = (t.path().join("main"), t.path().join("beta"));
    make_source(&src);
    w(&dst, "db.sqlite.tmp", "stale");
    let r = copy_from_main(&src, &dst).unwrap();
    assert!(!dst.join("db.sqlite.tmp").exists(), "db.sqlite.tmp must not remain");
    for rel in ["db.sqlite", "profiles/p1/Default/Cookies", "extensions/e1/manifest.json", "api-token", "Local State", "engines/148/marker"] {
        assert_eq!(fs::read(src.join(rel)).unwrap(), fs::read(dst.join(rel)).unwrap(), "{rel}");
    }
    assert!(!dst.join("khac.txt").exists());
    assert_eq!(fs::metadata(src.join("engines/148/marker")).unwrap().ino(), fs::metadata(dst.join("engines/148/marker")).unwrap().ino());
    assert!(r.engines_linked);
    assert!(r.files >= 6 && r.bytes > 0);
    assert_eq!(fs::metadata(dst.join("api-token")).unwrap().permissions().mode() & 0o777, 0o600);
}

#[cfg(unix)]
#[test]
fn works_with_read_only_source() {
    let t = tempfile::tempdir().unwrap();
    let (src, dst) = (t.path().join("main"), t.path().join("beta"));
    make_source(&src);
    set_tree_mode(&src, 0o555, 0o444);
    let r = copy_from_main(&src, &dst);
    set_tree_mode(&src, 0o755, 0o644);
    r.unwrap();
    assert_eq!(fs::read(dst.join("db.sqlite")).unwrap(), b"db");
}

#[test]
fn refuses_when_destination_has_data() {
    let t = tempfile::tempdir().unwrap();
    let (src, dst) = (t.path().join("main"), t.path().join("beta"));
    make_source(&src);
    w(&dst, "db.sqlite", "mine");
    let e = copy_from_main(&src, &dst).unwrap_err();
    assert!(e.contains("đã có dữ liệu"), "{e}");
    assert_eq!(fs::read(dst.join("db.sqlite")).unwrap(), b"mine");
    assert!(!dst.join("api-token").exists());
}

#[tokio::test]
async fn detects_listener() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    assert!(main_app_running(port).await);
    drop(l);
    assert!(!main_app_running(port).await);
}

#[cfg(unix)]
#[test]
fn failed_copy_leaves_no_db_and_retry_succeeds() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let (src, dst) = (t.path().join("main"), t.path().join("beta"));
    make_source(&src);
    w(&src, "db.sqlite-wal", "wal");
    w(&src, "profiles/p2/Secret", "s");
    let bad = src.join("profiles/p2/Secret");
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).unwrap();
    let r = copy_from_main(&src, &dst);
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o644)).unwrap();
    let e = r.unwrap_err();
    assert!(e.contains("profiles") && e.contains("PermissionDenied"), "{e}");
    assert!(!dst.join("db.sqlite").exists());
    copy_from_main(&src, &dst).unwrap();
    assert_eq!(fs::read(dst.join("db.sqlite")).unwrap(), b"db");
    assert_eq!(fs::read(dst.join("db.sqlite-wal")).unwrap(), b"wal");
    assert_eq!(fs::read(dst.join("profiles/p2/Secret")).unwrap(), b"s");
}

#[cfg(unix)]
#[test]
fn symlinks_in_source_are_not_copied() {
    let t = tempfile::tempdir().unwrap();
    let (src, dst) = (t.path().join("main"), t.path().join("beta"));
    make_source(&src);
    std::os::unix::fs::symlink("/etc/hosts", src.join("profiles/p1/link")).unwrap();
    copy_from_main(&src, &dst).unwrap();
    assert!(dst.join("profiles/p1/Default/Cookies").exists());
    assert!(fs::symlink_metadata(dst.join("profiles/p1/link")).is_err());
}
