//! Dịch từ packages/core/test/crx.test.ts (Task 2) và extension-files.test.ts (Task 3).
mod ext_support;
use bf_core::extensions::crx::{extension_id_from_key, parse_crx};
use bf_core::extensions::files::*;
use ext_support::*;
use std::fs;
use std::path::{Path, PathBuf};
use sha2::{Digest, Sha256};

const BAD: &str = "File không phải .crx hoặc .zip hợp lệ";

fn sample_zip() -> Vec<u8> {
    zip_of(&[("manifest.json", b"{}")])
}

fn err_msg(buf: &[u8]) -> String {
    match parse_crx(buf) {
        Ok(_) => panic!("expected error"),
        Err(e) => e.to_string(),
    }
}

// 'file zip thường: trả nguyên, không có khoá'
#[test]
fn plain_zip_returned_as_is() {
    let zip = sample_zip();
    let r = parse_crx(&zip).unwrap();
    assert_eq!(r.zip, zip.as_slice());
    assert!(r.public_key.is_none());
}

// 'CRX3: tách zip và chọn đúng khoá khớp crx_id trong số nhiều khoá'
#[test]
fn crx3_picks_matching_key() {
    let zip = sample_zip();
    let key = fake_key(1);
    let crx = make_crx3(&zip, &key, &[fake_key(2)]);
    let parts = parse_crx(&crx).unwrap();
    assert_eq!(parts.zip, zip.as_slice());
    assert_eq!(parts.public_key.as_deref(), Some(key.as_slice()));
}

// 'CRX3 có phần đầu không đọc được: vẫn tách zip, khoá là null'
#[test]
fn crx3_broken_header_still_splits_zip() {
    let zip = sample_zip();
    let broken = [0xffu8, 0xff, 0xff];
    let mut buf = b"Cr24".to_vec();
    buf.extend(3u32.to_le_bytes());
    buf.extend((broken.len() as u32).to_le_bytes());
    buf.extend(broken);
    buf.extend_from_slice(&zip);
    let r = parse_crx(&buf).unwrap();
    assert_eq!(r.zip, zip.as_slice());
    assert!(r.public_key.is_none());
}

// 'CRX2: tách khoá và zip'
#[test]
fn crx2_splits_key_and_zip() {
    let zip = sample_zip();
    let key = fake_key(1);
    let crx = make_crx2(&zip, &key);
    let r = parse_crx(&crx).unwrap();
    assert_eq!(r.zip, zip.as_slice());
    assert_eq!(r.public_key.as_deref(), Some(key.as_slice()));
}

// 'CRX2 có độ dài khoá bằng 0: không có khoá (null, không phải buffer rỗng)'
#[test]
fn crx2_zero_key_len_has_no_key() {
    let zip = sample_zip();
    let mut buf = b"Cr24".to_vec();
    buf.extend(2u32.to_le_bytes());
    buf.extend([0u8; 8]);
    buf.extend_from_slice(&zip);
    let r = parse_crx(&buf).unwrap();
    assert_eq!(r.zip, zip.as_slice());
    assert!(r.public_key.is_none());
}

// 'từ chối file lạ, file cụt và phiên bản CRX không biết'
#[test]
fn rejects_garbage_truncated_and_unknown_version() {
    assert_eq!(err_msg("xin chào, đây không phải file nén".as_bytes()), BAD);
    assert_eq!(err_msg(&[]), BAD);
    let zip = sample_zip();
    let crx = make_crx3(&zip, &fake_key(1), &[]);
    assert_eq!(err_msg(&crx[..40]), BAD);
    let mut v9 = crx.clone();
    v9[4..8].copy_from_slice(&9u32.to_le_bytes());
    assert_eq!(err_msg(&v9), BAD);
}

// 'cho 32 ký tự a-p, ổn định theo khoá'
#[test]
fn id_from_key_is_32_letters_a_to_p() {
    let key = fake_key(1);
    let id = extension_id_from_key(&key);
    assert_eq!(id.len(), 32);
    assert!(id.chars().all(|c| ('a'..='p').contains(&c)));
    assert_eq!(extension_id_from_key(&key), id);
    assert_ne!(extension_id_from_key(&fake_key(2)), id);
    let hex: String = Sha256::digest(&key)[..16].iter().map(|b| format!("{b:02x}")).collect();
    let expected: String = hex.chars().map(|h| (b'a' + h.to_digit(16).unwrap() as u8) as char).collect();
    assert_eq!(id, expected);
}

// ---- Task 3: extensions::files ----

const OK_META: (&str, &str) = ("Ví thử", "1.2.3");
const TOO_BIG: &str = "Extension quá lớn";

fn setup() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("dest");
    (tmp, dest)
}

fn file_of(tmp: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = tmp.join(name);
    fs::write(&p, data).unwrap();
    p
}

fn mf() -> Vec<u8> {
    manifest("Ví thử", "1.2.3")
}

fn manifest_json(extra: serde_json::Value) -> Vec<u8> {
    let mut m = serde_json::json!({ "manifest_version": 3, "name": "Ví thử", "version": "1.2.3" });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    serde_json::to_vec(&m).unwrap()
}

fn install_err(src: &Path, dest: &Path, limits: &ExtensionLimits) -> String {
    install_extension_files(src, dest, limits).unwrap_err().to_string()
}

// 'giải nén zip và trả tên, phiên bản từ manifest'
#[test]
fn zip_extracts_and_returns_meta() {
    let (tmp, dest) = setup();
    let src = file_of(tmp.path(), "a.zip", &zip_of(&[("manifest.json", &mf()), ("js/bg.js", b"console.log(1)")]));
    let meta = install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap();
    assert_eq!((meta.name.as_str(), meta.version.as_str()), OK_META);
    assert_eq!(fs::read_to_string(dest.join("js").join("bg.js")).unwrap(), "console.log(1)");
}

// 'zip bọc trong một thư mục gốc: lấy thư mục đó làm gốc, bỏ __MACOSX'
#[test]
fn zip_with_single_root_folder_is_unwrapped() {
    let (tmp, dest) = setup();
    let src = file_of(
        tmp.path(),
        "a.zip",
        &zip_of(&[
            ("my-ext/manifest.json", &mf()),
            ("my-ext/bg.js", b"x"),
            ("my-ext/_metadata/verified_contents.json", b"{}"),
            ("__MACOSX/my-ext/._bg.js", b"rac"),
        ]),
    );
    install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap();
    assert!(dest.join("manifest.json").exists());
    assert!(dest.join("bg.js").exists());
    assert!(!dest.join("__MACOSX").exists());
    assert!(!dest.join("my-ext").exists());
    assert!(!dest.join("_metadata").exists());
}

// 'từ chối đường dẫn không an toàn' (it.each)
#[test]
fn unsafe_paths_are_rejected() {
    for name in ["../evil.txt", "a/../../evil.txt", "/abs.txt", "C:\\evil.txt", "a/b:stream"] {
        let (tmp, dest) = setup();
        let src = file_of(tmp.path(), "a.zip", &zip_of(&[("manifest.json", &mf()), (name, b"x")]));
        assert_eq!(install_err(&src, &dest, &DEFAULT_EXTENSION_LIMITS), "File nén chứa đường dẫn không an toàn", "{name}");
        assert!(!tmp.path().join("evil.txt").exists(), "{name}");
    }
}

// 'crx: ghi khoá công khai vào manifest và bỏ thư mục _metadata'
#[test]
fn crx_key_is_written_into_manifest() {
    use base64::Engine;
    let (tmp, dest) = setup();
    let key = fake_key(7);
    let zip = zip_of(&[("manifest.json", &mf()), ("_metadata/verified_contents.json", b"[]")]);
    let src = file_of(tmp.path(), "a.crx", &make_crx3(&zip, &key, &[]));
    install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap();
    let text = fs::read_to_string(dest.join("manifest.json")).unwrap();
    let m: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(m["key"], base64::engine::general_purpose::STANDARD.encode(&key));
    assert!(text.starts_with("{\n  \"manifest_version\": 3,\n  \"name\""), "giữ thứ tự khoá và thụt lề 2: {text}");
    assert_eq!(read_manifest_key(&dest).unwrap().as_deref(), m["key"].as_str());
    assert!(!dest.join("_metadata").exists());
}

// 'crx: manifest đã có key thì giữ nguyên'
#[test]
fn crx_existing_key_is_kept() {
    let (tmp, dest) = setup();
    let zip = zip_of(&[("manifest.json", &manifest_json(serde_json::json!({ "key": "KHOA-CO-SAN" })))]);
    let src = file_of(tmp.path(), "a.crx", &make_crx3(&zip, &fake_key(7), &[]));
    install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap();
    assert_eq!(read_manifest_key(&dest).unwrap().as_deref(), Some("KHOA-CO-SAN"));
}

// 'tên dạng __MSG_ được tra trong _locales theo default_locale, không phân biệt hoa thường'
#[test]
fn msg_name_is_looked_up_case_insensitively() {
    let (tmp, dest) = setup();
    let m = manifest_json(serde_json::json!({ "name": "__MSG_appName__", "default_locale": "en" }));
    let msgs = serde_json::to_vec(&serde_json::json!({ "appname": { "message": "Ví Thật" } })).unwrap();
    let src = file_of(tmp.path(), "a.zip", &zip_of(&[("manifest.json", &m), ("_locales/en/messages.json", &msgs)]));
    assert_eq!(install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap().name, "Ví Thật");
}

// 'tên dạng __MSG_ không tra được thì giữ nguyên'
#[test]
fn msg_name_unresolvable_is_kept() {
    let (tmp, dest) = setup();
    let m = manifest_json(serde_json::json!({ "name": "__MSG_appName__", "default_locale": "../x" }));
    let src = file_of(tmp.path(), "a.zip", &zip_of(&[("manifest.json", &m)]));
    assert_eq!(install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap().name, "__MSG_appName__");
}

// 'vượt giới hạn số file thì từ chối' (zip)
#[test]
fn zip_file_count_limit() {
    let (tmp, dest) = setup();
    let src = file_of(tmp.path(), "a.zip", &zip_of(&[("manifest.json", &mf()), ("a.js", b"1"), ("b.js", b"2")]));
    let limits = ExtensionLimits { max_files: 2, ..DEFAULT_EXTENSION_LIMITS };
    assert_eq!(install_err(&src, &dest, &limits), TOO_BIG);
}

// 'vượt giới hạn dung lượng file nén hoặc dung lượng sau giải nén thì từ chối'
#[test]
fn zip_size_limits() {
    let (tmp, dest) = setup();
    let big = "x".repeat(5000);
    let src = file_of(tmp.path(), "a.zip", &zip_of(&[("manifest.json", &mf()), ("big.js", big.as_bytes())]));
    let a = ExtensionLimits { max_archive_bytes: 10, ..DEFAULT_EXTENSION_LIMITS };
    assert_eq!(install_err(&src, &dest, &a), TOO_BIG);
    let t = ExtensionLimits { max_total_bytes: 1000, ..DEFAULT_EXTENSION_LIMITS };
    assert_eq!(install_err(&src, &dest, &t), TOO_BIG);
}

// 'báo lỗi rõ khi file hỏng hoặc manifest thiếu, sai'
#[test]
fn clear_errors_for_broken_input() {
    let (tmp, dest) = setup();
    let t = tmp.path();
    let l = &DEFAULT_EXTENSION_LIMITS;
    let x = file_of(t, "x.zip", "không phải zip".as_bytes());
    assert_eq!(install_err(&x, &dest, l), "File không phải .crx hoặc .zip hợp lệ");
    let b = file_of(t, "b.zip", &zip_of(&[("bg.js", b"x")]));
    assert_eq!(install_err(&b, &dest, l), "Không tìm thấy manifest.json trong extension");
    let c = file_of(t, "c.zip", &zip_of(&[("manifest.json", "{hỏng".as_bytes())]));
    assert_eq!(install_err(&c, &t.join("d2"), l), "manifest.json không hợp lệ");
    let d = file_of(t, "d.zip", &zip_of(&[("manifest.json", br#"{"version":"1"}"#)]));
    assert_eq!(install_err(&d, &t.join("d3"), l), "manifest.json thiếu tên hoặc phiên bản");
    assert_eq!(install_err(&t.join("không-có"), &t.join("d4"), l), "Không tìm thấy file hoặc thư mục extension");
}

// 'sao chép thư mục, bỏ symlink, _metadata và .git'
#[cfg(unix)]
#[test]
fn folder_copy_skips_symlink_metadata_and_git() {
    let (tmp, dest) = setup();
    let src = tmp.path().join("src");
    fs::create_dir_all(src.join("js")).unwrap();
    fs::create_dir(src.join("_metadata")).unwrap();
    fs::create_dir(src.join(".git")).unwrap();
    fs::write(src.join("manifest.json"), mf()).unwrap();
    fs::write(src.join("js").join("bg.js"), "x").unwrap();
    fs::write(src.join("_metadata").join("a.json"), "[]").unwrap();
    fs::write(src.join(".git").join("HEAD"), "ref").unwrap();
    fs::write(tmp.path().join("secret.txt"), "bí mật").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("secret.txt"), src.join("link.txt")).unwrap();
    let meta = install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap();
    assert_eq!((meta.name.as_str(), meta.version.as_str()), OK_META);
    assert!(dest.join("js").join("bg.js").exists());
    assert!(!dest.join("link.txt").exists());
    assert!(!dest.join("_metadata").exists());
    assert!(!dest.join(".git").exists());
}

// 'không ghi khoá vào manifest khi nguồn là thư mục'
#[test]
fn folder_source_gets_no_key() {
    let (tmp, dest) = setup();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("manifest.json"), mf()).unwrap();
    install_extension_files(&src, &dest, &DEFAULT_EXTENSION_LIMITS).unwrap();
    assert_eq!(read_manifest_key(&dest).unwrap(), None);
}

// 'từ chối khi thư mục nguồn chứa thư mục đích'
#[test]
fn folder_containing_dest_is_rejected() {
    let (tmp, dest) = setup();
    fs::write(tmp.path().join("manifest.json"), mf()).unwrap();
    assert_eq!(
        install_err(tmp.path(), &dest, &DEFAULT_EXTENSION_LIMITS),
        "Không thể thêm thư mục đang chứa dữ liệu của ứng dụng"
    );
}

// 'vượt giới hạn số file thì từ chối' (thư mục)
#[test]
fn folder_file_count_limit() {
    let (tmp, dest) = setup();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("manifest.json"), mf()).unwrap();
    fs::write(src.join("a.js"), "1").unwrap();
    fs::write(src.join("b.js"), "2").unwrap();
    let limits = ExtensionLimits { max_files: 2, ..DEFAULT_EXTENSION_LIMITS };
    assert_eq!(install_err(&src, &dest, &limits), TOO_BIG);
}

// thêm: set_manifest_key đặt, đổi và bỏ khoá, giữ thứ tự khoá
#[test]
fn set_manifest_key_roundtrip() {
    let (tmp, _) = setup();
    let dir = tmp.path().join("m");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("manifest.json"), mf()).unwrap();
    assert_eq!(read_manifest_key(&dir).unwrap(), None);
    set_manifest_key(&dir, Some("K1")).unwrap();
    assert_eq!(read_manifest_key(&dir).unwrap().as_deref(), Some("K1"));
    set_manifest_key(&dir, None).unwrap();
    assert_eq!(read_manifest_key(&dir).unwrap(), None);
    let text = fs::read_to_string(dir.join("manifest.json")).unwrap();
    assert!(text.starts_with("{\n  \"manifest_version\": 3,\n  \"name\""), "{text}");
}
