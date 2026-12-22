//! Random-access AES-CBC decryption, the layer every encrypted archive format here sits on
//! (docs/specs/streaming.md §18). CBC lets any block be decrypted from the ciphertext block before
//! it, so a seek costs one extra block, not a decryption from the start. Key derivation (which
//! differs per format) and the formats themselves are in `rar*` and `sevenz`.
//!
//! The ciphertext comes from untrusted uploaders; nothing here panics on it.

use std::sync::Arc;

use aes::{Aes128, Aes256};
use cipher::{BlockCipherDecrypt, KeyInit};
use futures_util::future::BoxFuture;

use super::read::{ReadAt, ReadError, clamp_read};

const BLOCK: usize = 16;
/// The most ciphertext one read may need (a read of this size decrypts about as much).
const MAX_READ: usize = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CryptError {
    #[error("the key must be 16 or 32 bytes")]
    BadKey,
    #[error("more plaintext was asked for than the ciphertext holds")]
    TooLong,
}

enum Cipher {
    Aes128(Box<Aes128>),
    Aes256(Box<Aes256>),
}

impl Cipher {
    fn decrypt(&self, block: &mut [u8; BLOCK]) {
        let mut b = aes::Block::from(*block);
        match self {
            Cipher::Aes128(c) => c.decrypt_block(&mut b),
            Cipher::Aes256(c) => c.decrypt_block(&mut b),
        }
        block.copy_from_slice(b.as_slice());
    }
}

/// The plaintext of an AES-CBC encrypted region (AES-128 for a 16-byte key, AES-256 for 32),
/// readable at any offset. `len` is the plaintext length: at most the ciphertext's, without the
/// final partial block; any padding past it is never returned.
pub struct CbcRead {
    inner: Arc<dyn ReadAt>,
    cipher: Cipher,
    iv: [u8; BLOCK],
    len: u64,
}

impl CbcRead {
    pub fn new(inner: Arc<dyn ReadAt>, key: &[u8], iv: [u8; BLOCK], len: u64) -> Result<Self, CryptError> {
        let cipher = match key.len() {
            16 => Cipher::Aes128(Box::new(Aes128::new_from_slice(key).map_err(|_| CryptError::BadKey)?)),
            32 => Cipher::Aes256(Box::new(Aes256::new_from_slice(key).map_err(|_| CryptError::BadKey)?)),
            _ => return Err(CryptError::BadKey),
        };
        let whole = (inner.len() / 16).saturating_mul(16);
        if len > whole {
            return Err(CryptError::TooLong);
        }
        Ok(CbcRead { inner, cipher, iv, len })
    }
}

impl ReadAt for CbcRead {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let n = clamp_read(off, buf.len(), self.len);
            if n == 0 {
                return Ok(0);
            }
            let first = off / 16;
            let end = off.checked_add(n as u64).ok_or(ReadError::Corrupt("offset"))?;
            let last = end.saturating_sub(1) / 16;
            // The block before the first one is its IV (the file's own IV for block 0).
            let from = first.saturating_sub(1);
            let blocks = last.checked_sub(from).and_then(|b| b.checked_add(1)).ok_or(ReadError::Corrupt("range"))?;
            let bytes = usize::try_from(blocks.checked_mul(16).ok_or(ReadError::Corrupt("range"))?)
                .map_err(|_| ReadError::Corrupt("range"))?;
            if bytes > MAX_READ {
                return Err(ReadError::Corrupt("read too large"));
            }
            let mut ct = vec![0u8; bytes];
            let got = self.inner.read_at(from.checked_mul(16).ok_or(ReadError::Corrupt("range"))?, &mut ct).await?;
            if got != bytes {
                return Err(ReadError::Corrupt("ciphertext ends early"));
            }
            let skip = usize::try_from(off % 16).map_err(|_| ReadError::Corrupt("offset"))?;
            let mut out = Vec::with_capacity(skip.saturating_add(n));
            let mut prev: [u8; BLOCK] = if first == 0 { self.iv } else { [0; BLOCK] };
            let mut chunks = ct.as_chunks::<BLOCK>().0.iter();
            if first != 0 {
                prev = *chunks.next().ok_or(ReadError::Corrupt("ciphertext ends early"))?;
            }
            for c in chunks {
                let mut b = *c;
                self.cipher.decrypt(&mut b);
                for (x, p) in b.iter_mut().zip(prev.iter()) {
                    *x ^= *p;
                }
                out.extend_from_slice(&b);
                prev = *c;
            }
            let plain = out.get(skip..skip.saturating_add(n)).ok_or(ReadError::Corrupt("range"))?;
            buf.get_mut(..n).ok_or(ReadError::Corrupt("range"))?.copy_from_slice(plain);
            Ok(n)
        })
    }

    fn warm(&self, off: u64, len: u64) -> BoxFuture<'_, ()> {
        self.inner.warm(off, len)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use cipher::BlockCipherEncrypt;

    use super::*;
    use crate::vfs::read::MemFile;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    /// NIST SP 800-38A, F.2.1 and F.2.5: the same four plaintext blocks under AES-128 and AES-256.
    const IV: &str = "000102030405060708090a0b0c0d0e0f";
    const PLAIN: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";
    const KEY128: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    const CT128: &str = "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b273bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7";
    const KEY256: &str = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
    const CT256: &str = "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d39f23369a9d9bacfa530e26304231461b2eb05e2c39be9fcda6c19078c6a9d1b";

    fn read(c: &CbcRead, off: u64, n: usize) -> Vec<u8> {
        let mut b = vec![0u8; n];
        let got = futures_executor_block(c.read_at(off, &mut b)).unwrap();
        b.truncate(got);
        b
    }

    fn futures_executor_block<T>(f: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
    }

    fn iv() -> [u8; 16] {
        hex(IV).try_into().unwrap()
    }

    #[test]
    fn the_nist_vectors_decrypt_under_aes_128_and_aes_256() {
        for (key, ct) in [(KEY128, CT128), (KEY256, CT256)] {
            let c = CbcRead::new(Arc::new(MemFile(hex(ct))), &hex(key), iv(), 64).unwrap();
            assert_eq!(read(&c, 0, 64), hex(PLAIN), "{key}");
        }
    }

    #[test]
    fn any_range_reads_the_same_bytes_as_the_whole() {
        let plain = hex(PLAIN);
        let c = CbcRead::new(Arc::new(MemFile(hex(CT256))), &hex(KEY256), iv(), 64).unwrap();
        for off in 0..64u64 {
            for n in [1usize, 2, 15, 16, 17, 33, 64] {
                let want = &plain[off as usize..(off as usize + n).min(64)];
                assert_eq!(read(&c, off, n), want, "off {off} n {n}");
            }
        }
        assert!(read(&c, 64, 8).is_empty(), "nothing past the end");
    }

    #[test]
    fn the_plaintext_length_hides_the_padding_and_cannot_exceed_the_ciphertext() {
        let c = CbcRead::new(Arc::new(MemFile(hex(CT128))), &hex(KEY128), iv(), 37).unwrap();
        assert_eq!(c.len(), 37);
        assert_eq!(read(&c, 30, 100), hex(PLAIN)[30..37].to_vec());
        assert_eq!(
            CbcRead::new(Arc::new(MemFile(hex(CT128))), &hex(KEY128), iv(), 65).err(),
            Some(CryptError::TooLong)
        );
        // A final partial block is not readable.
        let mut odd = hex(CT128);
        odd.extend_from_slice(&[1, 2, 3]);
        assert_eq!(
            CbcRead::new(Arc::new(MemFile(odd.clone())), &hex(KEY128), iv(), 67).err(),
            Some(CryptError::TooLong)
        );
        assert!(CbcRead::new(Arc::new(MemFile(odd)), &hex(KEY128), iv(), 64).is_ok());
        assert_eq!(CbcRead::new(Arc::new(MemFile(hex(CT128))), &[0u8; 24], iv(), 16).err(), Some(CryptError::BadKey));
    }

    #[test]
    fn a_short_source_is_an_error_not_a_panic() {
        // The source reports 64 bytes but delivers less once read through a truncating wrapper.
        struct Liar(MemFile);
        impl ReadAt for Liar {
            fn len(&self) -> u64 {
                64
            }
            fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
                Box::pin(async move { self.0.read_at(off, buf).await })
            }
        }
        let c = CbcRead::new(Arc::new(Liar(MemFile(hex(CT128)[..40].to_vec()))), &hex(KEY128), iv(), 64).unwrap();
        let mut b = [0u8; 16];
        assert!(futures_executor_block(c.read_at(32, &mut b)).is_err());
    }

    #[test]
    fn random_data_round_trips_through_an_encrypt_written_here_for_the_test() {
        // Encrypt with the same crate (CBC by hand) and read it back at odd offsets.
        let key = [7u8; 32];
        let plain: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let enc = Aes256::new_from_slice(&key).unwrap();
        let mut prev = iv();
        let mut ct = Vec::new();
        for chunk in plain.chunks(16) {
            let mut b = [0u8; 16];
            for i in 0..16 {
                b[i] = chunk[i] ^ prev[i];
            }
            let mut blk = aes::Block::from(b);
            enc.encrypt_block(&mut blk);
            prev.copy_from_slice(blk.as_slice());
            ct.extend_from_slice(blk.as_slice());
        }
        let c = CbcRead::new(Arc::new(MemFile(ct)), &key, iv(), 4096).unwrap();
        for (off, n) in [(0u64, 4096usize), (1, 4095), (17, 100), (4000, 96), (2047, 3), (16, 16)] {
            assert_eq!(read(&c, off, n), plain[off as usize..off as usize + n], "{off} {n}");
        }
    }
}
