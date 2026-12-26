//! Builders shared by the VFS tests: RAR volumes in both formats (written from the format
//! documents), and posting a file on the mock server as yEnc parts.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use aws_lc_rs::cipher::{AES_256, EncryptingKey, EncryptionContext, UnboundCipherKey};
use aws_lc_rs::iv::FixedLength;

use super::rar::{SIG4, SIG5};
use crate::usenet::crc32::crc32;

/// Whole blocks of `plain` under AES-256-CBC, without padding.
pub(crate) fn cbc_encrypt(key: &[u8], iv: [u8; 16], plain: &[u8]) -> Vec<u8> {
    let key = EncryptingKey::cbc(UnboundCipherKey::new(&AES_256, key).unwrap()).unwrap();
    let mut out = plain.to_vec();
    key.less_safe_encrypt(&mut out, EncryptionContext::Iv128(FixedLength::from(iv))).unwrap();
    out
}

// ---- a small RAR writer, following the format documents, to build test volumes ----

pub(crate) fn vint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let low = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(low);
            return out;
        }
        out.push(low | 0x80);
    }
}

pub(crate) fn block5(typ: u64, flags: u64, extra: &[u8], data_len: u64, fields: &[u8]) -> Vec<u8> {
    let mut body = vint(typ);
    let mut flags = flags;
    if !extra.is_empty() {
        flags |= 1;
    }
    if data_len > 0 {
        flags |= 2;
    }
    body.extend(vint(flags));
    if !extra.is_empty() {
        body.extend(vint(extra.len() as u64));
    }
    if data_len > 0 {
        body.extend(vint(data_len));
    }
    body.extend_from_slice(fields);
    body.extend_from_slice(extra);
    let mut header = vint(body.len() as u64);
    header.extend(body);
    let mut out = crc32(&header).to_le_bytes().to_vec();
    out.extend(header);
    out
}

pub(crate) struct Piece5<'a> {
    pub(crate) name: &'a str,
    pub(crate) unpacked: u64,
    pub(crate) data: &'a [u8],
    pub(crate) before: bool,
    pub(crate) after: bool,
    pub(crate) method: u64,
    pub(crate) encrypted: bool,
    pub(crate) solid: bool,
    /// The CRC32 of the unpacked file, as the header states it.
    pub(crate) crc: u32,
}

pub(crate) fn file5(p: &Piece5) -> Vec<u8> {
    let mut f = vint(4); // file flags: CRC present
    f.extend(vint(p.unpacked));
    f.extend(vint(0)); // attributes
    f.extend(p.crc.to_le_bytes()); // data CRC (only checked for compressed members)
    f.extend(vint((p.method << 7) | if p.solid { 0x40 } else { 0 }));
    f.extend(vint(0)); // host OS
    f.extend(vint(p.name.len() as u64));
    f.extend_from_slice(p.name.as_bytes());
    let mut extra = Vec::new();
    if p.encrypted {
        let rec = [vint(1), vint(0), vint(0), vec![15u8], vec![0u8; 32]].concat();
        extra = [vint(rec.len() as u64), rec].concat();
    }
    let flags = (if p.before { 8 } else { 0 }) | (if p.after { 0x10 } else { 0 });
    let mut out = block5(2, flags, &extra, p.data.len() as u64, &f);
    out.extend_from_slice(p.data);
    out
}

pub(crate) fn volume5(number: Option<u64>, pieces: &[Piece5], more: bool) -> Vec<u8> {
    let mut out = SIG5.to_vec();
    let mut main = vint(if number.is_some() { 3 } else { 1 });
    if let Some(n) = number {
        main.extend(vint(n));
    }
    out.extend(block5(1, 0, &[], 0, &main));
    for p in pieces {
        out.extend(file5(p));
    }
    out.extend(block5(5, 0, &[], 0, &vint(u64::from(more))));
    out
}

pub(crate) fn block4(typ: u8, flags: u16, fields: &[u8]) -> Vec<u8> {
    let size = (7 + fields.len()) as u16;
    let mut h = vec![typ];
    h.extend(flags.to_le_bytes());
    h.extend(size.to_le_bytes());
    h.extend_from_slice(fields);
    let mut out = ((crc32(&h) & 0xFFFF) as u16).to_le_bytes().to_vec();
    out.extend(h);
    out
}

pub(crate) fn file4(
    name: &str,
    unpacked: u32,
    data: &[u8],
    before: bool,
    after: bool,
    method: u8,
    flags_extra: u16,
) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend((data.len() as u32).to_le_bytes());
    f.extend(unpacked.to_le_bytes());
    f.push(3); // host OS
    f.extend(0u32.to_le_bytes()); // CRC
    f.extend(0u32.to_le_bytes()); // time
    f.push(29); // version needed
    f.push(method);
    f.extend((name.len() as u16).to_le_bytes());
    f.extend(0u32.to_le_bytes()); // attributes
    f.extend_from_slice(name.as_bytes());
    let salted = flags_extra & 0x04 != 0;
    if salted {
        f.extend([0u8; 8]); // the salt of an encrypted file
    }
    let flags = 0x8000 | (u16::from(before)) | (u16::from(after) << 1) | flags_extra | if salted { 0x400 } else { 0 };
    let mut out = block4(0x74, flags, &f);
    out.extend_from_slice(data);
    out
}

pub(crate) fn volume4(files: &[Vec<u8>], more: bool, main_flags: u16) -> Vec<u8> {
    let mut out = SIG4.to_vec();
    out.extend(block4(0x73, main_flags, &[0u8; 6]));
    for f in files {
        out.extend_from_slice(f);
    }
    out.extend(block4(0x7B, u16::from(more), &[]));
    out
}

pub(crate) fn payload(n: usize) -> Vec<u8> {
    (0..n as u32).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect()
}

pub(crate) fn piece<'a>(name: &'a str, unpacked: u64, data: &'a [u8], before: bool, after: bool) -> Piece5<'a> {
    Piece5 { name, unpacked, data, before, after, method: 0, encrypted: false, solid: false, crc: 0 }
}

use std::sync::Arc;

use crate::usenet::mock::MockServer;
use crate::usenet::nzb::{NzbFile, Segment};

/// Posts `data` on the mock server as yEnc parts of `part_size` bytes with ids `{prefix}{n}@t`.
pub(crate) fn post_file(s: &Arc<MockServer>, prefix: &str, name: &str, data: &[u8], part_size: usize) -> NzbFile {
    let total = data.len().div_ceil(part_size);
    let mut segments = Vec::new();
    for n in 1..=total {
        let start = (n - 1) * part_size;
        let end = (start + part_size).min(data.len());
        let id = format!("{prefix}{n}@t");
        s.add_part(&id, name, data.len() as u64, (n as u32, total as u32), start as u64, &data[start..end]);
        segments.push(Segment { number: n as u32, bytes: 1, id });
    }
    NzbFile { subject: format!("[1/1] - \"{name}\" yEnc (1/{total})"), poster: "p@t".into(), groups: vec![], segments }
}

/// Bytes that start like a Matroska file, then deterministic filler.
pub(crate) fn fake_mkv(n: usize) -> Vec<u8> {
    let mut v = vec![0x1A, 0x45, 0xDF, 0xA3];
    v.extend(payload(n.saturating_sub(4)));
    v
}
