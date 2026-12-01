#![allow(dead_code)]
use sha2::{Digest, Sha256};
use std::io::Write;

pub fn fake_key(seed: u8) -> Vec<u8> {
    (0..294u32).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

pub fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in files {
        w.start_file(*name, opt).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

pub fn manifest(name: &str, version: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({ "manifest_version": 3, "name": name, "version": version })).unwrap()
}

fn varint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while n > 127 {
        out.push((n % 128) as u8 | 0x80);
        n /= 128;
    }
    out.push(n as u8);
    out
}

fn field(no: u64, data: &[u8]) -> Vec<u8> {
    let mut v = varint(no * 8 + 2);
    v.extend(varint(data.len() as u64));
    v.extend_from_slice(data);
    v
}

/// CRX3: "Cr24", phiên bản 3, độ dài phần đầu, phần đầu protobuf, rồi zip.
pub fn make_crx3(zip: &[u8], key: &[u8], other_keys: &[Vec<u8>]) -> Vec<u8> {
    let crx_id = &Sha256::digest(key)[..16];
    let mut header = Vec::new();
    for k in other_keys.iter().map(Vec::as_slice).chain(std::iter::once(key)) {
        let mut proof = field(1, k);
        proof.extend(field(2, "chữ ký giả".as_bytes()));
        header.extend(field(2, &proof));
    }
    header.extend(field(10000, &field(1, crx_id)));
    let mut out = b"Cr24".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(header);
    out.extend_from_slice(zip);
    out
}

/// CRX2: "Cr24", phiên bản 2, độ dài khoá, độ dài chữ ký, khoá, chữ ký, rồi zip.
pub fn make_crx2(zip: &[u8], key: &[u8]) -> Vec<u8> {
    let sig = "chữ ký giả".as_bytes();
    let mut out = b"Cr24".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((key.len() as u32).to_le_bytes());
    out.extend((sig.len() as u32).to_le_bytes());
    out.extend_from_slice(key);
    out.extend_from_slice(sig);
    out.extend_from_slice(zip);
    out
}
