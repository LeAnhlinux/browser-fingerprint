//! Dịch từ packages/core/src/crx.ts.
use crate::error::{CoreError, Result};
use sha2::{Digest, Sha256};

const BAD: &str = "File không phải .crx hoặc .zip hợp lệ";
const ZIP_MAGIC: u32 = 0x04034b50;

pub struct CrxParts<'a> {
    pub zip: &'a [u8],
    /// Khoá công khai (DER) để giữ ID gốc; None nếu file không mang khoá.
    pub public_key: Option<Vec<u8>>,
}

fn bad() -> CoreError {
    CoreError::user(BAD)
}

fn read_varint(buf: &[u8], start: usize) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    let mut pos = start;
    for i in 0..10 {
        let b = *buf.get(pos)?;
        pos += 1;
        value = value.wrapping_add(((b & 0x7f) as u64).wrapping_shl(7 * i));
        if b & 0x80 == 0 {
            return Some((value, pos));
        }
    }
    None
}

/// Các trường length-delimited của một thông điệp protobuf (đủ cho phần đầu CRX3).
fn length_delimited(buf: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let (tag, next) = read_varint(buf, pos)?;
        pos = next;
        match tag % 8 {
            0 => pos = read_varint(buf, pos)?.1,
            1 => pos = pos.checked_add(8)?,
            5 => pos = pos.checked_add(4)?,
            2 => {
                let (len, next) = read_varint(buf, pos)?;
                let end = next.checked_add(usize::try_from(len).ok()?)?;
                if end > buf.len() {
                    return None;
                }
                out.push((tag / 8, &buf[next..end]));
                pos = end;
            }
            _ => return None,
        }
    }
    (pos == buf.len()).then_some(out)
}

/// Trường 2 và 3 là AsymmetricKeyProof { 1: public_key }; trường 10000 là SignedData { 1: crx_id }.
fn key_from_header(header: &[u8]) -> Option<Vec<u8>> {
    let top = length_delimited(header)?;
    let signed = top.iter().find(|(no, _)| *no == 10000)?;
    let inner = length_delimited(signed.1)?;
    let crx_id = inner.iter().find(|(no, _)| *no == 1)?.1;
    if crx_id.len() != 16 {
        return None;
    }
    for (_, proof) in top.iter().filter(|(no, _)| *no == 2 || *no == 3) {
        let Some(fields) = length_delimited(proof) else { continue };
        if let Some((_, key)) = fields.iter().find(|(no, _)| *no == 1) {
            if &Sha256::digest(key)[..16] == crx_id {
                return Some(key.to_vec());
            }
        }
    }
    None
}

pub fn extension_id_from_key(key: &[u8]) -> String {
    Sha256::digest(key)[..16].iter().flat_map(|b| [(b'a' + (b >> 4)) as char, (b'a' + (b & 15)) as char]).collect()
}

fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

pub fn parse_crx(buf: &[u8]) -> Result<CrxParts<'_>> {
    if buf.len() >= 4 && u32_at(buf, 0) == ZIP_MAGIC {
        return Ok(CrxParts { zip: buf, public_key: None });
    }
    if buf.len() < 16 || &buf[0..4] != b"Cr24" {
        return Err(bad());
    }
    match u32_at(buf, 4) {
        3 => {
            let end = 12u64 + u32_at(buf, 8) as u64;
            if end > buf.len() as u64 {
                return Err(bad());
            }
            let end = end as usize;
            // Không đọc được phần đầu: vẫn cài được, chỉ là ID không giữ theo khoá.
            Ok(CrxParts { zip: &buf[end..], public_key: key_from_header(&buf[12..end]) })
        }
        2 => {
            let key_len = u32_at(buf, 8) as u64;
            let start = 16 + key_len + u32_at(buf, 12) as u64;
            if start > buf.len() as u64 {
                return Err(bad());
            }
            let key = (key_len > 0).then(|| buf[16..16 + key_len as usize].to_vec());
            Ok(CrxParts { zip: &buf[start as usize..], public_key: key })
        }
        _ => Err(bad()),
    }
}
