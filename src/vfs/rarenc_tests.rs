#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
//! Encrypted RAR archives made by RARLAB's own `rar` (tests/fixtures/rar-enc, see its README): every
//! archive decrypts to the original bytes, which `unrar` reproduced independently.

use std::sync::Arc;
use std::time::Duration;

use super::rar::{self, RarError};
use super::rarcrypt::KeyRing;
use super::read::{MemFile, ReadAt};
use crate::usenet::nzb::Password;

const FILM: &[u8] = include_bytes!("../../tests/fixtures/rar-enc/film.mkv");
const NOTES: &[u8] = include_bytes!("../../tests/fixtures/rar-enc/notes.txt");
/// The two passwords the fixtures use (the second has non-ASCII letters).
const PW_A: &str = "correct-horse-1";
const PW_B: &str = "Pässwört-ß1";

macro_rules! fx {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/fixtures/rar-enc/", $name)) as &[u8]
    };
}

fn passwords(list: &[&str]) -> Vec<Password> {
    list.iter().map(|p| Password::new(p).unwrap()).collect()
}

/// The files of an archive set read back with these passwords: name and all bytes.
async fn unpack(volumes: &[&[u8]], offered: &[&str]) -> Result<Vec<(String, Vec<u8>)>, RarError> {
    let ring = KeyRing::new(&passwords(offered));
    let srcs: Vec<Arc<dyn ReadAt>> = volumes.iter().map(|v| Arc::new(MemFile(v.to_vec())) as Arc<dyn ReadAt>).collect();
    let mut vols = Vec::new();
    for s in &srcs {
        vols.push(rar::read_volume_with(s.as_ref(), &ring).await?);
    }
    let files = rar::assemble(&vols)?;
    rar::choose_password(&files, &srcs, &ring).await?;
    let mut out = Vec::new();
    for f in &files {
        let r = f.open(&srcs, &ring)?;
        let mut b = vec![0u8; usize::try_from(r.len()).unwrap()];
        let got = r.read_at(0, &mut b).await?;
        assert_eq!(got, b.len(), "{}", f.name);
        out.push((f.name.clone(), b));
    }
    Ok(out)
}

fn check(what: &str, files: &[(String, Vec<u8>)]) {
    assert_eq!(files.len(), 2, "{what}: {:?}", files.iter().map(|f| &f.0).collect::<Vec<_>>());
    for (name, bytes) in files {
        let want = if name == "film.mkv" { FILM } else { NOTES };
        assert_eq!(bytes.len(), want.len(), "{what}: {name} length");
        assert!(bytes == want, "{what}: {name} bytes");
    }
}

/// (what it is, the volumes, the password)
fn sets() -> Vec<(&'static str, Vec<&'static [u8]>, &'static str)> {
    vec![
        ("RAR5 -p stored", vec![fx!("rar5_p_m0.rar")], PW_A),
        ("RAR5 -p compressed", vec![fx!("rar5_p_m3.rar")], PW_A),
        ("RAR5 -hp stored, non-ASCII password", vec![fx!("rar5_hp_m0.rar")], PW_B),
        ("RAR5 -hp compressed, non-ASCII password", vec![fx!("rar5_hp_m3.rar")], PW_B),
        (
            "RAR5 split stored",
            vec![fx!("rar5_split_m0.part1.rar"), fx!("rar5_split_m0.part2.rar"), fx!("rar5_split_m0.part3.rar")],
            PW_A,
        ),
        ("RAR5 split compressed", vec![fx!("rar5_split_m3.part1.rar"), fx!("rar5_split_m3.part2.rar")], PW_A),
        ("RAR4 -p stored", vec![fx!("rar4_p_m0.rar")], PW_A),
        ("RAR4 -p compressed, non-ASCII password", vec![fx!("rar4_p_m3.rar")], PW_B),
        ("RAR4 -hp stored", vec![fx!("rar4_hp_m0.rar")], PW_A),
        ("RAR4 split stored", vec![fx!("rar4_split_m0.rar"), fx!("rar4_split_m0.r00"), fx!("rar4_split_m0.r01")], PW_A),
        ("RAR4 split compressed", vec![fx!("rar4_split_m3.rar"), fx!("rar4_split_m3.r00")], PW_A),
        ("RAR4 -hp compressed", vec![fx!("rar4_hp_m3.rar")], PW_A),
    ]
}

#[tokio::test]
async fn every_archive_decrypts_to_the_original_bytes() {
    for (what, volumes, pw) in sets() {
        let files = unpack(&volumes, &[pw]).await.unwrap_or_else(|e| panic!("{what}: {e}"));
        check(what, &files);
    }
}

#[tokio::test]
async fn without_a_password_an_encrypted_archive_says_so() {
    for (what, volumes, _) in sets() {
        let e = unpack(&volumes, &[]).await.err().unwrap_or_else(|| panic!("{what}: opened without a password"));
        assert_eq!(e, RarError::NeedsPassword, "{what}");
    }
}

#[tokio::test]
async fn a_wrong_password_is_told_from_a_right_one() {
    for (what, volumes, _) in sets() {
        let e = unpack(&volumes, &["wrong-one", "another-wrong"]).await.err().unwrap_or_else(|| panic!("{what}"));
        assert_eq!(e, RarError::WrongPassword, "{what}");
    }
}

#[tokio::test]
async fn the_right_password_is_found_among_several() {
    for (what, volumes, pw) in sets() {
        let files =
            unpack(&volumes, &["wrong-one", "another-wrong", pw]).await.unwrap_or_else(|e| panic!("{what}: {e}"));
        check(what, &files);
    }
}

#[tokio::test]
async fn a_stored_encrypted_file_is_read_at_any_offset() {
    let ring = KeyRing::new(&passwords(&[PW_A]));
    let src: Arc<dyn ReadAt> = Arc::new(MemFile(fx!("rar5_p_m0.rar").to_vec()));
    let vols = vec![rar::read_volume_with(src.as_ref(), &ring).await.unwrap()];
    let files = rar::assemble(&vols).unwrap();
    let srcs = vec![src];
    rar::choose_password(&files, &srcs, &ring).await.unwrap();
    let film = files.iter().find(|f| f.name == "film.mkv").unwrap().open(&srcs, &ring).unwrap();
    for (off, n) in [(0u64, 100usize), (1, 17), (15, 2), (16, 16), (4095, 4097), (100_000, 5000), (103_100, 500)] {
        let mut b = vec![0u8; n];
        let got = film.read_at(off, &mut b).await.unwrap();
        let want = &FILM[off as usize..(off as usize + n).min(FILM.len())];
        assert_eq!(&b[..got], want, "{off} {n}");
    }
}

/// Cut and damaged encrypted archives are errors or wrong bytes, never a panic or a hang.
#[tokio::test]
async fn damaged_encrypted_archives_never_panic_or_hang() {
    let ring = KeyRing::new(&passwords(&[PW_A, PW_B]));
    for (what, volumes, _) in sets() {
        let Some(first) = volumes.first() else { continue };
        let mut cases: Vec<Vec<u8>> = Vec::new();
        for cut in [10, 40, 100, 200, 400, first.len() / 2, first.len().saturating_sub(7)] {
            cases.push(first[..cut.min(first.len())].to_vec());
        }
        for at in [8, 12, 20, 40, 60, 90, 130, 170, 250, 400, 1000, 50_000] {
            if at < first.len() {
                let mut v = first.to_vec();
                v[at] ^= 0x5A;
                cases.push(v);
            }
        }
        for v in cases {
            let srcs: Vec<Arc<dyn ReadAt>> = vec![Arc::new(MemFile(v))];
            let r = tokio::time::timeout(Duration::from_secs(30), async {
                let vol = rar::read_volume_with(srcs[0].as_ref(), &ring).await?;
                let files = rar::assemble(&[vol])?;
                rar::choose_password(&files, &srcs, &ring).await?;
                for f in &files {
                    let o = f.open(&srcs, &ring)?;
                    let mut b = vec![0u8; usize::try_from(o.len().min(100_000)).unwrap()];
                    let _ = o.read_at(0, &mut b).await;
                }
                Ok::<(), RarError>(())
            })
            .await;
            assert!(r.is_ok(), "{what}: hung");
        }
    }
}

fn first_volume_of(raw: &[u8]) -> Vec<&[u8]> {
    vec![raw]
}

#[tokio::test]
async fn an_iteration_count_above_the_limit_is_refused_by_name() {
    use crate::vfs::testkit::{block5, vint};
    // A RAR 5 file whose encryption record asks for 2^23 iterations (a hostile archive's way to hold a
    // CPU for minutes), and one at the limit (2^22), which is accepted and derived only when needed.
    let make = |kdf: u8| {
        let rec = [vint(1), vint(0), vint(0), vec![kdf], vec![0u8; 32]].concat();
        let extra = [vint(rec.len() as u64), rec].concat();
        let mut f = vint(4);
        f.extend(vint(32));
        f.extend(vint(0));
        f.extend(0u32.to_le_bytes());
        f.extend(vint(0));
        f.extend(vint(0));
        f.extend(vint(5));
        f.extend_from_slice(b"m.mkv");
        let mut out = super::rar::SIG5.to_vec();
        out.extend(block5(1, 0, &[], 0, &vint(0)));
        out.extend(block5(2, 0, &extra, 32, &f));
        out.extend_from_slice(&[0u8; 32]);
        out.extend(block5(5, 0, &[], 0, &vint(0)));
        out
    };
    let src = MemFile(make(23));
    assert_eq!(
        rar::read_volume(&src).await.unwrap_err(),
        RarError::Unsupported("encrypted archive with a key derivation above 2^22 iterations")
    );
    assert!(rar::read_volume(&MemFile(make(22))).await.is_ok());
    // The same for the encryption header of an archive with encrypted headers.
    let mut hdr = super::rar::SIG5.to_vec();
    hdr.extend(block5(4, 0, &[], 0, &[vint(0), vint(0), vec![23u8], vec![0u8; 16]].concat()));
    assert!(matches!(rar::read_volume(&MemFile(hdr)).await, Err(RarError::Unsupported(_))));
}

#[tokio::test]
async fn encrypted_data_cut_inside_a_block_is_corrupt_not_a_panic() {
    use crate::vfs::testkit::{piece, volume5};
    let data = vec![7u8; 100]; // not a multiple of 16
    let mut p = piece("m.mkv", 100, &data, false, false);
    p.encrypted = true;
    let vol = rar::read_volume(&MemFile(volume5(None, &[p], false))).await.unwrap();
    assert_eq!(rar::assemble(&[vol]).unwrap_err(), RarError::Corrupt("encrypted data is not whole blocks"));
}

#[tokio::test]
async fn an_encryption_version_this_player_does_not_know_is_refused_by_name() {
    use crate::vfs::testkit::{block5, vint};
    let mut hdr = super::rar::SIG5.to_vec();
    hdr.extend(block5(4, 0, &[], 0, &[vint(1), vint(0), vec![15u8], vec![0u8; 16]].concat()));
    assert_eq!(
        rar::read_volume(&MemFile(hdr)).await.unwrap_err(),
        RarError::Unsupported("encrypted archive of a RAR version this player does not know")
    );
    let _ = first_volume_of(FILM);
}

/// A RAR 5 archive with encrypted headers but no password check value (the format allows it; `rar`
/// never writes it), made here with the same AES as the reader: the right password is found by
/// whether the next header decrypts to one whose CRC32 holds.
#[tokio::test]
async fn encrypted_headers_without_a_check_value_are_told_by_the_next_header() {
    use aes::Aes256;
    use cipher::{BlockCipherEncrypt, KeyInit};

    use crate::vfs::rarcrypt::derive5;
    use crate::vfs::testkit::{block5, vint};
    let salt = [3u8; 16];
    let key = derive5(b"s3cret-pw", &salt, 4).unwrap();
    let iv = [9u8; 16];
    let enc = |plain: &[u8]| {
        let mut p = plain.to_vec();
        while !p.len().is_multiple_of(16) {
            p.push(0);
        }
        let c = Aes256::new_from_slice(key.key.as_slice()).unwrap();
        let mut prev = iv;
        let mut out = iv.to_vec();
        for chunk in p.chunks(16) {
            let mut b = [0u8; 16];
            for i in 0..16 {
                b[i] = chunk[i] ^ prev[i];
            }
            let mut blk = aes::Block::from(b);
            c.encrypt_block(&mut blk);
            prev.copy_from_slice(blk.as_slice());
            out.extend_from_slice(blk.as_slice());
        }
        out
    };
    let mut raw = super::rar::SIG5.to_vec();
    // The encryption header: version 0, no flags (no check value), 2^4 iterations, the salt.
    raw.extend(block5(4, 0, &[], 0, &[vint(0), vint(0), vec![4u8], salt.to_vec()].concat()));
    raw.extend(enc(&block5(1, 0, &[], 0, &vint(0))));
    raw.extend(enc(&block5(5, 0, &[], 0, &vint(0))));
    let src = MemFile(raw);
    let right = Password::new("s3cret-pw").unwrap();
    let two = KeyRing::new(&[Password::new("wrong").unwrap(), right.clone()]);
    let vol = rar::read_volume_with(&src, &two).await.unwrap();
    assert!(!vol.headers_encrypted && vol.header_crypt.is_some());
    assert_eq!(two.chosen(), Some(1));
    let wrong = KeyRing::new(&[Password::new("wrong").unwrap(), Password::new("worse").unwrap()]);
    assert_eq!(rar::read_volume_with(&src, &wrong).await.unwrap_err(), RarError::WrongPassword);
}
