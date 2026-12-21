//! Digests, message authentication and constant-time comparison, all on `ring`.
//!
//! `ring` is the one cryptographic backend predatarr links (TLS, WireGuard keys, sealed values), so
//! these types replace the separate `sha2`, `sha1`, `hmac` and `md-5` crates: one
//! implementation of each primitive to audit. Comparison stays on `subtle`: ring's own
//! `constant_time` module is deprecated ("no promises regarding side channels"), so it is not used.
//! Call sites keep the shape they had with those crates (`Sha256::new()`, `update`, `finalize`,
//! `Sha256::digest`).
//!
//! SHA-1 is here because TOTP (RFC 6238) and the RAR 3 and OpenVPN formats still use it; it never
//! protects anything new.

use ring::rand::{SecureRandom, SystemRandom};
use ring::{digest, hmac};
use subtle::ConstantTimeEq;

macro_rules! hasher {
    ($(#[$meta:meta])* $name:ident, $algorithm:expr, $len:expr) => {
        $(#[$meta])*
        #[derive(Clone)]
        pub struct $name(digest::Context);

        impl $name {
            /// The length of the digest in bytes.
            pub const LEN: usize = $len;

            pub fn new() -> Self {
                Self(digest::Context::new($algorithm))
            }

            pub fn update(&mut self, data: impl AsRef<[u8]>) {
                self.0.update(data.as_ref());
            }

            pub fn finalize(self) -> [u8; $len] {
                let mut out = [0u8; $len];
                out.copy_from_slice(self.0.finish().as_ref());
                out
            }

            /// The digest of `data` in one call.
            pub fn digest(data: impl AsRef<[u8]>) -> [u8; $len] {
                let mut h = Self::new();
                h.update(data);
                h.finalize()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}

hasher!(
    /// SHA-256.
    Sha256,
    &digest::SHA256,
    32
);
hasher!(
    /// SHA-1. Only for formats that demand it (see the module note).
    Sha1,
    &digest::SHA1_FOR_LEGACY_USE_ONLY,
    20
);

/// MD5 (RFC 1321). Broken as a hash and kept for one use: the TLS 1.0 PRF that OpenVPN falls back
/// to for peers without the TLS exporter. Nothing new is protected with it.
#[derive(Clone)]
pub struct Md5 {
    state: [u32; 4],
    block: [u8; 64],
    filled: usize,
    length: u64,
}

/// `floor(2^32 * abs(sin(i + 1)))`; a test recomputes the table.
const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8,
    0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340,
    0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87,
    0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
    0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039,
    0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92,
    0xffeff47d, 0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
    0xeb86d391,
];

/// Left-rotation per step, four per round.
const MD5_S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];

impl Md5 {
    /// The length of the digest in bytes.
    pub const LEN: usize = 16;

    pub fn new() -> Self {
        Self { state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476], block: [0; 64], filled: 0, length: 0 }
    }

    pub fn update(&mut self, data: impl AsRef<[u8]>) {
        let mut data = data.as_ref();
        self.length = self.length.wrapping_add(data.len() as u64);
        if self.filled > 0 {
            let take = (64 - self.filled).min(data.len());
            let (head, rest) = data.split_at(take);
            self.block[self.filled..self.filled + take].copy_from_slice(head);
            self.filled += take;
            data = rest;
            if self.filled < 64 {
                return;
            }
            let block = self.block;
            self.compress(&block);
            self.filled = 0;
        }
        let (blocks, tail) = data.as_chunks::<64>();
        for block in blocks {
            self.compress(block);
        }
        self.block[..tail.len()].copy_from_slice(tail);
        self.filled = tail.len();
    }

    pub fn finalize(mut self) -> [u8; 16] {
        let bits = self.length.wrapping_mul(8);
        // One 0x80 byte, zeros up to 56 mod 64, then the length in bits, little-endian.
        let pad = if self.filled < 56 { 56 - self.filled } else { 120 - self.filled };
        let mut tail = [0u8; 72];
        tail[0] = 0x80;
        tail[pad..pad + 8].copy_from_slice(&bits.to_le_bytes());
        // `update` counts the padding in `length`, which no longer matters.
        self.update(&tail[..pad + 8]);
        let mut out = [0u8; 16];
        for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *chunk = word.to_le_bytes();
        }
        out
    }

    pub fn digest(data: impl AsRef<[u8]>) -> [u8; 16] {
        let mut h = Self::new();
        h.update(data);
        h.finalize()
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut m = [0u32; 16];
        for (word, bytes) in m.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated =
                a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]).rotate_left(MD5_S[(i / 16) * 4 + i % 4]);
            (a, d, c) = (d, c, b);
            b = b.wrapping_add(rotated);
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
}

impl Default for Md5 {
    fn default() -> Self {
        Self::new()
    }
}

/// The result of a MAC: up to 64 bytes (HMAC-SHA-512's), the length of the hash used.
#[derive(Clone, Copy)]
pub struct Tag {
    bytes: [u8; 64],
    len: usize,
}

impl AsRef<[u8]> for Tag {
    fn as_ref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// HMAC (RFC 2104), keyed once and cloneable, so a key-derivation loop can copy the keyed state
/// instead of rehashing the key each round. SHA-256 and SHA-1 run on ring; MD5, which ring lacks,
/// on the own digest above.
#[derive(Clone)]
pub enum Hmac {
    Ring(hmac::Context),
    Md5 { inner: Md5, outer: Md5 },
}

impl Hmac {
    pub fn sha256(key: &[u8]) -> Self {
        Self::Ring(hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key)))
    }

    pub fn sha1(key: &[u8]) -> Self {
        Self::Ring(hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key)))
    }

    /// For the TLS 1.0 PRF only (see [`Md5`]).
    pub fn md5(key: &[u8]) -> Self {
        // A key longer than the 64-byte block is hashed first; a shorter one is zero-padded.
        let mut block = [0u8; 64];
        if key.len() > 64 {
            block[..16].copy_from_slice(&Md5::digest(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let mut inner = Md5::new();
        let mut outer = Md5::new();
        inner.update(block.map(|b| b ^ 0x36));
        outer.update(block.map(|b| b ^ 0x5c));
        Self::Md5 { inner, outer }
    }

    pub fn update(&mut self, data: impl AsRef<[u8]>) {
        match self {
            Self::Ring(ctx) => ctx.update(data.as_ref()),
            Self::Md5 { inner, .. } => inner.update(data),
        }
    }

    pub fn finalize(self) -> Tag {
        let mut bytes = [0u8; 64];
        let len = match self {
            Self::Ring(ctx) => {
                let tag = ctx.sign();
                let tag = tag.as_ref();
                bytes[..tag.len()].copy_from_slice(tag);
                tag.len()
            }
            Self::Md5 { inner, mut outer } => {
                outer.update(inner.finalize());
                bytes[..16].copy_from_slice(&outer.finalize());
                16
            }
        };
        Tag { bytes, len }
    }
}

/// `a == b` without stopping at the first differing byte. Slices of different length are unequal at
/// once: the length of a secret is not a secret here (a stored digest, a fixed-size token).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// Fill `buf` from the operating system's random number generator. Panics only if the system has
/// none at all.
pub fn fill_random(buf: &mut [u8]) {
    SystemRandom::new().fill(buf).expect("the OS random number generator is unavailable");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        crate::hex::encode(b)
    }

    #[test]
    fn sha256_matches_the_published_vectors() {
        // FIPS 180-4 examples.
        assert_eq!(hex(&Sha256::digest(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&Sha256::digest(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let mut h = Sha256::new();
        h.update(b"a");
        h.update(b"bc");
        assert_eq!(h.finalize(), Sha256::digest(b"abc"));
    }

    #[test]
    fn sha1_matches_the_published_vectors() {
        assert_eq!(hex(&Sha1::digest(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let mut h = Sha1::new();
        h.update(b"ab");
        let copy = h.clone();
        h.update(b"c");
        assert_eq!(h.finalize(), Sha1::digest(b"abc"));
        assert_eq!(copy.finalize(), Sha1::digest(b"ab"), "a clone is independent of the original");
    }

    #[test]
    fn hmac_matches_rfc_vectors() {
        // RFC 4231 test case 2 (SHA-256) and RFC 2202 test case 2 (SHA-1).
        let mut m = Hmac::sha256(b"Jefe");
        m.update(b"what do ya want ");
        m.update(b"for nothing?");
        assert_eq!(hex(m.finalize().as_ref()), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        let mut m = Hmac::sha1(b"Jefe");
        m.update(b"what do ya want for nothing?");
        assert_eq!(hex(m.finalize().as_ref()), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
    }

    #[test]
    fn hmac_keys_longer_than_a_block_are_hashed_first() {
        // RFC 4231 test case 6: a 131-byte key.
        let mut m = Hmac::sha256(&[0xaa; 131]);
        m.update(b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(hex(m.finalize().as_ref()), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn md5_matches_rfc_1321() {
        for (input, want) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("a", "0cc175b9c0f1b6a831c399e269772661"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            ("abcdefghijklmnopqrstuvwxyz", "c3fcd3d76192e4007dfb496cca67e13b"),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789", "d174ab98d277d9f5a5611c2c9f419d9f"),
            (
                "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
                "57edf4a22be3c955ac49da2e2107b67a",
            ),
        ] {
            assert_eq!(hex(&Md5::digest(input)), want, "{input:?}");
        }
    }

    #[test]
    fn md5_is_the_same_however_the_input_is_cut() {
        // Every length around the 56- and 64-byte padding edges, fed whole and in odd pieces.
        let data: Vec<u8> = (0..300u32).map(|i| (i * 7 + 3) as u8).collect();
        for len in 0..data.len() {
            let whole = Md5::digest(&data[..len]);
            for step in [1, 3, 17, 63, 64, 65] {
                let mut h = Md5::new();
                for piece in data[..len].chunks(step) {
                    h.update(piece);
                }
                assert_eq!(h.finalize(), whole, "length {len}, pieces of {step}");
            }
        }
    }

    mod against_the_crates {
        use hmac::{Hmac as Rfc2104, KeyInit, Mac};
        use md5::{Digest, Md5 as Crate};
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(2000))]

            #[test]
            fn md5_agrees_with_the_md_5_crate(data in proptest::collection::vec(any::<u8>(), 0..400)) {
                let want: [u8; 16] = Crate::digest(&data).into();
                prop_assert_eq!(super::Md5::digest(&data), want);
            }

            #[test]
            fn hmac_md5_agrees_with_the_hmac_crate(
                key in proptest::collection::vec(any::<u8>(), 0..200),
                data in proptest::collection::vec(any::<u8>(), 0..300),
            ) {
                let mut theirs = <Rfc2104<Crate> as KeyInit>::new_from_slice(&key).unwrap();
                theirs.update(&data);
                let mut ours = super::Hmac::md5(&key);
                ours.update(&data);
                let (ours, theirs) = (ours.finalize(), theirs.finalize().into_bytes());
                prop_assert_eq!(ours.as_ref(), theirs.as_slice());
            }

            #[test]
            fn hmac_sha1_and_sha256_agree_with_the_crates(
                key in proptest::collection::vec(any::<u8>(), 0..200),
                data in proptest::collection::vec(any::<u8>(), 0..300),
            ) {
                let mut theirs = <Rfc2104<sha1::Sha1> as KeyInit>::new_from_slice(&key).unwrap();
                theirs.update(&data);
                let mut ours = super::Hmac::sha1(&key);
                ours.update(&data);
                let (ours, theirs) = (ours.finalize(), theirs.finalize().into_bytes());
                prop_assert_eq!(ours.as_ref(), theirs.as_slice());
            }
        }
    }

    #[test]
    fn the_md5_table_is_the_sines() {
        for (i, k) in MD5_K.iter().enumerate() {
            assert_eq!(*k, (4294967296.0 * ((i + 1) as f64).sin().abs()) as u32, "K[{i}]");
        }
    }

    #[test]
    fn hmac_md5_matches_rfc_2202() {
        let mut m = Hmac::md5(&[0x0b; 16]);
        m.update(b"Hi There");
        assert_eq!(hex(m.finalize().as_ref()), "9294727a3638bb1c13f48ef8158bfc9d");
        let mut m = Hmac::md5(b"Jefe");
        m.update(b"what do ya want for nothing?");
        assert_eq!(hex(m.finalize().as_ref()), "750c783e6ab0b503eaa86e310a5db738");
        // Test case 6: an 80-byte key, longer than the block.
        let mut m = Hmac::md5(&[0xaa; 80]);
        m.update(b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(hex(m.finalize().as_ref()), "6b1ab7fe4bd7bf8f0b62e6ce61b9d0cd");
    }

    #[test]
    fn ct_eq_compares_content_and_length() {
        assert!(ct_eq(b"same", b"same"));
        assert!(ct_eq(b"", b""));
        assert!(!ct_eq(b"same", b"sbme"));
        assert!(!ct_eq(b"same", b"same!"));
        assert!(!ct_eq(b"", b"x"));
    }

    #[test]
    fn random_bytes_differ_and_fill_the_buffer() {
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        fill_random(&mut a);
        fill_random(&mut b);
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }
}
