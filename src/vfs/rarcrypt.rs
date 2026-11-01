//! RAR encryption (docs/specs/streaming.md §18): the key derivations of RAR 5 (PBKDF2-HMAC-SHA256)
//! and RAR 3/4 (SHA-1 over the password and a salt), and the ring of candidate passwords with the
//! keys derived from them. The archive is untrusted: every cost is bounded and nothing panics.
//!
//! RAR 5 stores a password check value, so a right password is told from a wrong one by the
//! header alone. RAR 3/4 stores none: the caller decides by what the decrypted bytes look like.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use hmac::{Hmac, KeyInit, Mac};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::usenet::nzb::Password;

/// The largest RAR 5 iteration count accepted, as a power of two. WinRAR writes 15 (32768
/// iterations, about 10 ms); 2^22 is four million, a few seconds: a hostile archive cannot ask for more.
pub const MAX_KDF_LOG2: u8 = 22;
/// RAR 3/4 runs a fixed number of rounds.
const ROUNDS4: u32 = 0x40000;

/// A RAR 5 key: the AES-256 key and the 8-byte password check value derived with it.
pub struct Key5 {
    pub key: Zeroizing<[u8; 32]>,
    pub check: [u8; 8],
}

/// A RAR 3/4 key: the AES-128 key and the IV the schedule produces.
pub struct Key4 {
    pub key: Zeroizing<[u8; 16]>,
    pub iv: [u8; 16],
}

/// RAR 5: PBKDF2-HMAC-SHA256 of the password and the 16-byte salt with `2^log2` iterations is the
/// key; the same chain 16 iterations further is the hash key (for the tweaked checksums, not used
/// here), and 32 further the password check value, XOR-folded from 32 to 8 bytes.
pub fn derive5(password: &[u8], salt: &[u8; 16], log2: u8) -> Option<Key5> {
    if log2 > MAX_KDF_LOG2 {
        return None;
    }
    let mac = Hmac::<Sha256>::new_from_slice(password).ok()?;
    let mut first = mac.clone();
    first.update(salt);
    first.update(&[0, 0, 0, 1]);
    let mut u: Zeroizing<[u8; 32]> = Zeroizing::new(first.finalize().into_bytes().into());
    let mut t: Zeroizing<[u8; 32]> = Zeroizing::new(*u);
    let n = 1u64 << log2;
    let mut key: Zeroizing<[u8; 32]> = Zeroizing::new([0; 32]);
    let mut check_raw: Zeroizing<[u8; 32]> = Zeroizing::new([0; 32]);
    let last = n.checked_add(32)?;
    let mut i = 1u64;
    loop {
        if i == n {
            *key = *t;
        }
        if i == last {
            *check_raw = *t;
            break;
        }
        let mut m = mac.clone();
        m.update(&*u);
        *u = m.finalize().into_bytes().into();
        for (a, b) in t.iter_mut().zip(u.iter()) {
            *a ^= *b;
        }
        i = i.checked_add(1)?;
    }
    let mut check = [0u8; 8];
    for (j, b) in check_raw.iter().enumerate() {
        if let Some(c) = check.get_mut(j % 8) {
            *c ^= *b;
        }
    }
    Some(Key5 { key, check })
}

/// The 4-byte checksum stored after a RAR 5 password check value: the start of its SHA-256.
pub fn check_sum(check: &[u8; 8]) -> [u8; 4] {
    let d = Sha256::digest(check);
    let mut out = [0u8; 4];
    out.copy_from_slice(d.get(..4).unwrap_or(&[0; 4]));
    out
}

/// RAR 3/4: SHA-1 over (password in UTF-16LE, salt, a 3-byte round counter) for 0x40000 rounds. The key
/// is the first 16 bytes of the final digest with the bytes of each 32-bit word reversed (the
/// reference implementation reads the state words little-endian); the IV takes the last byte of the
/// digest after every 0x4000th round.
pub fn derive4(password: &str, salt: &[u8; 8]) -> Key4 {
    let mut raw: Zeroizing<Vec<u8>> =
        Zeroizing::new(Vec::with_capacity(password.len().saturating_mul(2).saturating_add(8)));
    for unit in password.encode_utf16() {
        raw.extend_from_slice(&unit.to_le_bytes());
    }
    raw.extend_from_slice(salt);
    let mut h = Sha1::new();
    let mut iv = [0u8; 16];
    for i in 0..ROUNDS4 {
        h.update(&*raw);
        h.update([i.to_le_bytes()[0], i.to_le_bytes()[1], i.to_le_bytes()[2]]);
        if i % 0x4000 == 0
            && let Some(slot) = iv.get_mut((i / 0x4000) as usize)
        {
            *slot = h.clone().finalize().last().copied().unwrap_or(0);
        }
    }
    let d = h.finalize();
    let mut key: Zeroizing<[u8; 16]> = Zeroizing::new([0; 16]);
    for (w, word) in d.as_chunks::<4>().0.iter().take(4).enumerate() {
        for (j, b) in word.iter().rev().enumerate() {
            if let Some(k) = key.get_mut(w.saturating_mul(4).saturating_add(j)) {
                *k = *b;
            }
        }
    }
    Key4 { key, iv }
}

/// The passwords the indexer offered and everything derived from them. Which password is the right
/// one is found once (`choose`); later keys use it. Derivation is CPU work: callers run it on the
/// blocking pool.
pub struct KeyRing {
    passwords: Vec<Password>,
    /// Hash rounds spent on keys so far, against [`MAX_ROUNDS_SPENT`].
    spent: AtomicU64,
    chosen: Mutex<Option<usize>>,
    cache5: Mutex<HashMap<Id5, Arc<Key5>>>,
    cache4: Mutex<HashMap<Id4, Arc<Key4>>>,
}

/// Hash rounds one release may spend on keys: eight keys at the highest cost, or thousands at the
/// usual one. A real archive has one salt; thousands of files each with their own and the highest
/// cost would pin a core for hours.
const MAX_ROUNDS_SPENT: u64 = 1 << 25;

/// What a derived key depends on: the password (by index), the salt, and for RAR 5 the iteration count.
type Id5 = (usize, [u8; 16], u8);
type Id4 = (usize, [u8; 8]);

impl KeyRing {
    pub fn new(passwords: &[Password]) -> Arc<KeyRing> {
        Arc::new(KeyRing {
            passwords: passwords.to_vec(),
            spent: AtomicU64::new(0),
            chosen: Mutex::new(None),
            cache5: Mutex::new(HashMap::new()),
            cache4: Mutex::new(HashMap::new()),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.passwords.is_empty()
    }

    /// Books `rounds` hash rounds; false when that goes over the release's budget.
    fn spend(&self, rounds: u64) -> bool {
        self.spent
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |s| {
                s.checked_add(rounds).filter(|t| *t <= MAX_ROUNDS_SPENT)
            })
            .is_ok()
    }

    pub fn len(&self) -> usize {
        self.passwords.len()
    }

    pub fn chosen(&self) -> Option<usize> {
        *self.chosen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn choose(&self, index: usize) {
        *self.chosen.lock().unwrap_or_else(PoisonError::into_inner) = Some(index);
    }

    /// Forgets the choice (a candidate that was tried and did not fit).
    pub fn clear_choice(&self) {
        *self.chosen.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub fn key5(&self, index: usize, salt: &[u8; 16], log2: u8) -> Option<Arc<Key5>> {
        let id = (index, *salt, log2);
        if let Some(k) = self.cache5.lock().unwrap_or_else(PoisonError::into_inner).get(&id) {
            return Some(Arc::clone(k));
        }
        let pw = self.passwords.get(index)?;
        if !self.spend(1u64.checked_shl(u32::from(log2))?) {
            return None;
        }
        let k = Arc::new(derive5(pw.as_str().as_bytes(), salt, log2)?);
        self.cache5.lock().unwrap_or_else(PoisonError::into_inner).insert(id, Arc::clone(&k));
        Some(k)
    }

    pub fn key4(&self, index: usize, salt: &[u8; 8]) -> Option<Arc<Key4>> {
        let id = (index, *salt);
        if let Some(k) = self.cache4.lock().unwrap_or_else(PoisonError::into_inner).get(&id) {
            return Some(Arc::clone(k));
        }
        let pw = self.passwords.get(index)?;
        if !self.spend(u64::from(ROUNDS4)) {
            return None;
        }
        let k = Arc::new(derive4(pw.as_str(), salt));
        self.cache4.lock().unwrap_or_else(PoisonError::into_inner).insert(id, Arc::clone(&k));
        Some(k)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn the_keys_of_a_release_share_one_budget() {
        let ring = KeyRing::new(&[Password::new("pw").unwrap()]);
        assert!(ring.key5(0, &[1; 16], 10).is_some());
        ring.spent.store(MAX_ROUNDS_SPENT - 1024, Ordering::Relaxed);
        assert!(ring.key5(0, &[1; 16], 10).is_some(), "a known key costs nothing");
        assert!(ring.key5(0, &[2; 16], 10).is_some(), "the last rounds are spent");
        assert!(ring.key5(0, &[3; 16], 1).is_none());
        assert!(ring.key4(0, &[3; 8]).is_none());
    }

    // Salt and stored check value of tests/fixtures/rar-enc/rar5_p_m0.rar (`rar` 7.23, password
    // "correct-horse-1", 2^15 iterations).
    const SALT5: [u8; 16] =
        [0x51, 0x18, 0x50, 0x8f, 0x24, 0x79, 0x67, 0x8d, 0x2e, 0x5c, 0x12, 0x18, 0x54, 0xd6, 0xa7, 0x74];
    const CHECK5: [u8; 12] = [0xb7, 0x0e, 0x08, 0x38, 0x90, 0x01, 0x24, 0xf1, 0x59, 0xc6, 0x9f, 0x5f];

    #[test]
    fn the_rar5_key_derivation_reproduces_the_check_value_rar_wrote() {
        let t = Instant::now();
        let k = derive5(b"correct-horse-1", &SALT5, 15).unwrap();
        eprintln!("RAR5 derivation at 2^15: {:?}", t.elapsed());
        assert_eq!(k.check, CHECK5[..8]);
        assert_eq!(check_sum(&k.check), CHECK5[8..]);
        let wrong = derive5(b"correct-horse-2", &SALT5, 15).unwrap();
        assert_ne!(wrong.check, k.check);
    }

    #[test]
    fn an_iteration_count_above_the_limit_is_refused() {
        assert!(derive5(b"x", &SALT5, MAX_KDF_LOG2 + 1).is_none());
        assert!(derive5(b"x", &SALT5, 0).is_some());
        assert!(derive5(b"x", &SALT5, 1).is_some());
    }

    #[test]
    fn a_rar3_key_is_deterministic_and_depends_on_password_and_salt() {
        let salt = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let t = Instant::now();
        let a = derive4("pw", &salt);
        eprintln!("RAR3 derivation: {:?}", t.elapsed());
        assert_eq!(a.key.as_slice(), derive4("pw", &salt).key.as_slice());
        assert_ne!(a.key.as_slice(), derive4("pw2", &salt).key.as_slice());
        assert_ne!(a.key.as_slice(), derive4("pw", &[9; 8]).key.as_slice());
    }

    #[test]
    fn the_ring_caches_keys_and_remembers_the_chosen_password() {
        let ring = KeyRing::new(&[Password::new("a").unwrap(), Password::new("b").unwrap()]);
        assert_eq!((ring.len(), ring.chosen()), (2, None));
        let k1 = ring.key5(1, &SALT5, 4).unwrap();
        let k2 = ring.key5(1, &SALT5, 4).unwrap();
        assert!(Arc::ptr_eq(&k1, &k2));
        assert!(ring.key5(5, &SALT5, 4).is_none(), "no such candidate");
        ring.choose(1);
        assert_eq!(ring.chosen(), Some(1));
    }
}
