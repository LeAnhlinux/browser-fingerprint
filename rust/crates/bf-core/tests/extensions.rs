//! Dịch từ packages/core/test/crx.test.ts (Task 2) và extension-files.test.ts (Task 3).
mod ext_support;
use bf_core::extensions::crx::{extension_id_from_key, parse_crx};
use ext_support::*;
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
