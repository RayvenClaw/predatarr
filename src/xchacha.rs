//! XChaCha20-Poly1305 (draft-irtf-cfrg-xchacha) on `aws-lc-rs`'s ChaCha20-Poly1305.
//!
//! aws-lc-rs has the 12-byte-nonce cipher only. The extended-nonce form needs one extra step: HChaCha20
//! turns the key and the first 16 bytes of the 24-byte nonce into a subkey, and the cipher then runs
//! with that subkey and the nonce `00 00 00 00 ‖ last 8 bytes`. Sealed values on disk are in this
//! format, so a test holds the output byte-for-byte against the `chacha20poly1305` crate (a
//! dev-dependency) on random inputs.

use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use zeroize::Zeroizing;

pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// HChaCha20: twenty ChaCha rounds over the constants, the key and a 16-byte nonce; the output is
/// the first and last rows of the state, without the final addition.
fn hchacha20(key: &[u8; KEY_LEN], nonce: &[u8; 16]) -> Zeroizing<[u8; 32]> {
    let mut s = Zeroizing::new([0u32; 16]);
    s[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
    for (word, bytes) in s[4..12].iter_mut().zip(key.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    for (word, bytes) in s[12..16].iter_mut().zip(nonce.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    let mut out = Zeroizing::new([0u8; 32]);
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(s[..4].iter().chain(&s[12..16])) {
        *chunk = word.to_le_bytes();
    }
    out
}

/// The cipher key and 12-byte nonce for an extended nonce. `None` only if aws-lc-rs refuses the key size,
/// which a 32-byte subkey never does.
fn derive(key: &[u8; KEY_LEN], nonce: &[u8; NONCE_LEN]) -> Option<(LessSafeKey, Nonce)> {
    let (head, tail) = nonce.split_at(16);
    let subkey = hchacha20(key, head.try_into().ok()?);
    let mut short = [0u8; 12];
    short[4..].copy_from_slice(tail);
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &subkey[..]).ok()?;
    Some((LessSafeKey::new(unbound), Nonce::assume_unique_for_key(short)))
}

/// `plaintext` encrypted and authenticated together with `aad`: ciphertext followed by the 16-byte tag.
pub fn seal(key: &[u8; KEY_LEN], nonce: &[u8; NONCE_LEN], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let (cipher, nonce) = derive(key, nonce).expect("a 32-byte subkey is a valid ChaCha20-Poly1305 key");
    let mut out = Vec::with_capacity(plaintext.len() + TAG_LEN);
    out.extend_from_slice(plaintext);
    cipher
        .seal_in_place_append_tag(nonce, Aad::from(aad), &mut out)
        .expect("ChaCha20-Poly1305 encryption cannot fail for in-memory input");
    out
}

/// The plaintext of `sealed` (ciphertext and tag), or `None` when the tag does not match: a wrong
/// key, nonce or `aad`, or a changed byte.
pub fn open(key: &[u8; KEY_LEN], nonce: &[u8; NONCE_LEN], aad: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if sealed.len() < TAG_LEN {
        return None;
    }
    let (cipher, nonce) = derive(key, nonce)?;
    let mut buf = Zeroizing::new(sealed.to_vec());
    let len = cipher.open_in_place(nonce, Aad::from(aad), &mut buf).ok()?.len();
    buf.truncate(len);
    Some(buf)
}

#[cfg(test)]
mod tests {
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn hchacha20_matches_the_draft_vector() {
        // draft-irtf-cfrg-xchacha, section 2.2.1.
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let nonce = [0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x4a, 0x00, 0x00, 0x00, 0x00, 0x31, 0x41, 0x59, 0x27];
        assert_eq!(
            crate::hex::encode(&hchacha20(&key, &nonce)[..]),
            "82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc"
        );
    }

    #[test]
    fn a_sealed_value_opens_and_nothing_else_does() {
        let (key, nonce) = ([7u8; 32], [9u8; 24]);
        let sealed = seal(&key, &nonce, b"instance:3:api_key", b"the plaintext");
        assert_eq!(sealed.len(), 13 + 16);
        assert_eq!(open(&key, &nonce, b"instance:3:api_key", &sealed).unwrap().as_slice(), b"the plaintext");
        assert!(open(&key, &nonce, b"instance:4:api_key", &sealed).is_none(), "another use");
        assert!(open(&[8u8; 32], &nonce, b"instance:3:api_key", &sealed).is_none(), "another key");
        assert!(open(&key, &[1u8; 24], b"instance:3:api_key", &sealed).is_none(), "another nonce");
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(open(&key, &nonce, b"instance:3:api_key", &bad).is_none(), "byte {i}");
        }
        assert!(open(&key, &nonce, b"", &sealed[..15]).is_none(), "shorter than a tag");
        assert!(open(&key, &nonce, b"", b"").is_none());
        let empty = seal(&key, &nonce, b"", b"");
        assert_eq!(open(&key, &nonce, b"", &empty).unwrap().len(), 0);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(3000))]

        /// The format on disk: byte-identical to the crate this replaced, in both directions.
        #[test]
        fn ciphertext_is_identical_to_the_chacha20poly1305_crate(
            key in proptest::array::uniform32(any::<u8>()),
            nonce in proptest::array::uniform24(any::<u8>()),
            aad in proptest::collection::vec(any::<u8>(), 0..80),
            plaintext in proptest::collection::vec(any::<u8>(), 0..300),
        ) {
            let theirs = XChaCha20Poly1305::new((&key).into());
            let want = theirs.encrypt(&XNonce::from(nonce), Payload { msg: &plaintext, aad: &aad }).unwrap();
            prop_assert_eq!(&seal(&key, &nonce, &aad, &plaintext), &want);
            let opened = open(&key, &nonce, &aad, &want).unwrap();
            prop_assert_eq!(opened.as_slice(), plaintext.as_slice());
            let from_us = seal(&key, &nonce, &aad, &plaintext);
            let theirs_open = theirs.decrypt(&XNonce::from(nonce), Payload { msg: &from_us, aad: &aad }).unwrap();
            prop_assert_eq!(theirs_open, plaintext);
        }
    }
}
