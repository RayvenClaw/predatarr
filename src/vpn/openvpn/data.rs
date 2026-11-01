//! The data channel: AEAD only, as OpenVPN 2.4+ negotiates it, and the key material behind it.

use hmac::{Hmac, KeyInit, Mac};
use md5::Md5;
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use sha1::Sha1;
use zeroize::Zeroizing;

pub const OP_DATA_V1: u8 = 6;
pub const OP_DATA_V2: u8 = 9;
pub const KEY_MATERIAL: usize = 256;
const KEY_SLOT: usize = 64;
const IV_LEN: usize = 8;
const TAG_LEN: usize = 16;
const PID_LEN: usize = 4;
const HEAD_V2: usize = 4;
/// "No peer" on the wire; a server that assigned one would never send it back.
const NO_PEER: u32 = 0x00ff_ffff;
const NO_COMPRESS: u8 = 0xfa;
const NO_COMPRESS_SWAP: u8 = 0xfb;
const COMPRESS_V2_ESCAPE: u8 = 0x50;
/// Stops short of wrapping, where a nonce would repeat.
pub const PID_LIMIT: u32 = 0xff00_0000;
/// OpenVPN's keepalive payload: never an IP packet.
pub const PING: [u8; 16] =
    [0x2a, 0x18, 0x7b, 0xf3, 0x64, 0x1e, 0xb4, 0xcb, 0x07, 0xed, 0x2d, 0x0a, 0x98, 0x1f, 0xc7, 0x48];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cipher {
    Aes256Gcm,
    Aes128Gcm,
    Chacha20Poly1305,
}

impl Cipher {
    pub const ALL: [Self; 3] = [Self::Aes256Gcm, Self::Aes128Gcm, Self::Chacha20Poly1305];

    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_uppercase().as_str() {
            "AES-256-GCM" => Some(Self::Aes256Gcm),
            "AES-128-GCM" => Some(Self::Aes128Gcm),
            "CHACHA20-POLY1305" => Some(Self::Chacha20Poly1305),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Aes256Gcm => "AES-256-GCM",
            Self::Aes128Gcm => "AES-128-GCM",
            Self::Chacha20Poly1305 => "CHACHA20-POLY1305",
        }
    }

    fn algorithm(self) -> &'static aead::Algorithm {
        match self {
            Self::Aes256Gcm => &aead::AES_256_GCM,
            Self::Aes128Gcm => &aead::AES_128_GCM,
            Self::Chacha20Poly1305 => &aead::CHACHA20_POLY1305,
        }
    }
}

/// How packets are framed for a compression setting. predatarr tells the server it has only the
/// stubs, so nothing is ever compressed, but the framing stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    None,
    /// `comp-lzo`: one byte in front.
    Lzo,
    /// `compress`: that byte swapped with the packet's first.
    Swap,
    /// `compress stub-v2`: only packets that could be taken for a header are escaped.
    V2,
}

impl Framing {
    fn apply(self, packet: &[u8], out: &mut Vec<u8>) {
        match self {
            Self::None => out.extend_from_slice(packet),
            Self::Lzo => {
                out.push(NO_COMPRESS);
                out.extend_from_slice(packet);
            }
            Self::Swap => match packet.split_first() {
                Some((first, rest)) => {
                    out.push(NO_COMPRESS_SWAP);
                    out.extend_from_slice(rest);
                    out.push(*first);
                }
                None => out.push(NO_COMPRESS_SWAP),
            },
            Self::V2 => {
                if packet.first() == Some(&COMPRESS_V2_ESCAPE) {
                    out.extend_from_slice(&[COMPRESS_V2_ESCAPE, 0]);
                }
                out.extend_from_slice(packet);
            }
        }
    }

    /// The packet in `plain`. `None`: it is compressed, which this side never offered.
    fn remove(self, mut plain: Vec<u8>) -> Option<Vec<u8>> {
        match self {
            Self::None => {}
            Self::Lzo => {
                if plain.first() != Some(&NO_COMPRESS) {
                    return None;
                }
                plain.remove(0);
            }
            Self::Swap => {
                if plain.first() != Some(&NO_COMPRESS_SWAP) {
                    return None;
                }
                let last = plain.pop()?;
                *plain.first_mut()? = last;
            }
            Self::V2 => {
                if plain.first() == Some(&COMPRESS_V2_ESCAPE) {
                    if plain.get(1) != Some(&0) {
                        return None;
                    }
                    plain.drain(..2);
                }
            }
        }
        Some(plain)
    }
}

/// Packet ids seen, as a sliding window, so a replayed packet is dropped.
#[derive(Default)]
struct Replay {
    highest: u32,
    seen: u128,
}

impl Replay {
    fn accept(&mut self, id: u32) -> bool {
        if id == 0 {
            return false;
        }
        match id.checked_sub(self.highest) {
            Some(0) => false,
            Some(ahead) => {
                self.seen = if ahead >= u128::BITS { 0 } else { self.seen << ahead };
                self.seen |= 1;
                self.highest = id;
                true
            }
            None => {
                let behind = self.highest.wrapping_sub(id);
                if behind >= u128::BITS {
                    return false;
                }
                let bit = 1u128 << behind;
                let fresh = self.seen & bit == 0;
                self.seen |= bit;
                fresh
            }
        }
    }
}

/// One key_id's keys.
pub struct DataKey {
    id: u8,
    seal: LessSafeKey,
    seal_iv: [u8; IV_LEN],
    open: LessSafeKey,
    open_iv: [u8; IV_LEN],
    next_id: u32,
    replay: Replay,
}

fn nonce(id: u32, iv: &[u8; IV_LEN]) -> Nonce {
    let mut bytes = [0u8; 12];
    let (head, tail) = bytes.split_at_mut(PID_LEN);
    head.copy_from_slice(&id.to_be_bytes());
    tail.copy_from_slice(iv);
    Nonce::assume_unique_for_key(bytes)
}

fn half(material: &[u8], slot: usize, cipher: Cipher) -> Option<(LessSafeKey, [u8; IV_LEN])> {
    let start = slot.checked_mul(KEY_SLOT * 2)?;
    let key = material.get(start..)?.get(..cipher.algorithm().key_len())?;
    let iv = material.get(start.checked_add(KEY_SLOT)?..)?.get(..IV_LEN)?;
    Some((LessSafeKey::new(UnboundKey::new(cipher.algorithm(), key).ok()?), iv.try_into().ok()?))
}

impl DataKey {
    /// From the key material both sides derived. The client sends with the first half.
    pub fn new(id: u8, material: &[u8], cipher: Cipher) -> Option<Self> {
        let (seal, seal_iv) = half(material, 0, cipher)?;
        let (open, open_iv) = half(material, 1, cipher)?;
        Some(Self { id, seal, seal_iv, open, open_iv, next_id: 1, replay: Replay::default() })
    }
}

/// Both of a session's keys: the one in use, and the one before it, for packets still arriving.
pub struct Data {
    current: DataKey,
    previous: Option<DataKey>,
    peer_id: Option<u32>,
    framing: Framing,
}

impl Data {
    pub fn new(key: DataKey, peer_id: Option<u32>, framing: Framing) -> Self {
        Self { current: key, previous: None, peer_id: peer_id.filter(|p| *p != NO_PEER), framing }
    }

    pub fn rotate(&mut self, key: DataKey) {
        self.previous = Some(std::mem::replace(&mut self.current, key));
    }

    pub fn packets_sent(&self) -> u32 {
        self.current.next_id
    }

    /// A packet as it goes on the wire. `None` when this key has sent all it may.
    pub fn seal(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        let key = &mut self.current;
        if key.next_id >= PID_LIMIT {
            return None;
        }
        let id = key.next_id;
        key.next_id = id.checked_add(1)?;
        let mut body = Vec::with_capacity(packet.len().checked_add(2)?);
        self.framing.apply(packet, &mut body);

        let mut wire = Vec::with_capacity(body.len().checked_add(HEAD_V2 + PID_LEN + TAG_LEN)?);
        if let Some(peer) = self.peer_id {
            wire.extend_from_slice(&((u32::from(OP_DATA_V2 << 3 | key.id) << 24) | (peer & NO_PEER)).to_be_bytes());
        } else {
            wire.push(OP_DATA_V1 << 3 | key.id);
        }
        let head = wire.len();
        wire.extend_from_slice(&id.to_be_bytes());
        let mut ad = [0u8; HEAD_V2 + PID_LEN];
        // V1 authenticates only the packet id.
        let ad_len = if self.peer_id.is_some() { HEAD_V2 + PID_LEN } else { PID_LEN };
        let from = if self.peer_id.is_some() { 0 } else { head };
        ad.get_mut(..ad_len)?.copy_from_slice(wire.get(from..)?.get(..ad_len)?);
        let tag = key
            .seal
            .seal_in_place_separate_tag(nonce(id, &key.seal_iv), Aad::from(ad.get(..ad_len)?), &mut body)
            .ok()?;
        wire.extend_from_slice(tag.as_ref());
        wire.extend_from_slice(&body);
        Some(wire)
    }

    /// The plain packet of a data packet from the wire, or `None`: forged, replayed or unknown.
    pub fn open(&mut self, wire: &[u8]) -> Option<Vec<u8>> {
        let first = *wire.first()?;
        let (op, key_id) = (first >> 3, first & 7);
        let head = match op {
            OP_DATA_V2 => HEAD_V2,
            OP_DATA_V1 => 1,
            _ => return None,
        };
        let key = if self.current.id == key_id {
            &mut self.current
        } else {
            self.previous.as_mut().filter(|k| k.id == key_id)?
        };
        let rest = wire.get(head..)?;
        let (pid, rest) = rest.split_at_checked(PID_LEN)?;
        let (tag, ciphertext) = rest.split_at_checked(TAG_LEN)?;
        let id = u32::from_be_bytes(pid.try_into().ok()?);
        let mut ad = [0u8; HEAD_V2 + PID_LEN];
        let ad_len = if op == OP_DATA_V2 { HEAD_V2 + PID_LEN } else { PID_LEN };
        let from = if op == OP_DATA_V2 { 0 } else { head };
        ad.get_mut(..ad_len)?.copy_from_slice(wire.get(from..)?.get(..ad_len)?);
        let mut plain = Vec::with_capacity(wire.len());
        plain.extend_from_slice(ciphertext);
        plain.extend_from_slice(tag);
        let opened =
            key.open.open_in_place(nonce(id, &key.open_iv), Aad::from(ad.get(..ad_len)?), &mut plain).ok()?.len();
        // Only an authentic packet may move the window.
        if !key.replay.accept(id) {
            return None;
        }
        plain.truncate(opened);
        self.framing.remove(plain)
    }
}

/// The TLS 1.0 PRF OpenVPN keeps for peers without the TLS exporter: P_MD5 of half the secret XOR
/// P_SHA1 of the other half. Weak hashes, used as the protocol defines; the secret stays inside TLS.
pub fn tls1_prf(secret: &[u8], seed: &[u8], out: &mut [u8]) {
    let half = secret.len().div_ceil(2);
    let (first, _) = secret.split_at(half);
    let (_, second) = secret.split_at(secret.len().saturating_sub(half));
    out.fill(0);
    p_hash::<Hmac<Md5>>(first, seed, out);
    p_hash::<Hmac<Sha1>>(second, seed, out);
}

fn p_hash<M: Mac + KeyInit + Clone>(secret: &[u8], seed: &[u8], out: &mut [u8]) {
    let Ok(base) = <M as KeyInit>::new_from_slice(secret) else { return };
    let mut a = {
        let mut mac = base.clone();
        mac.update(seed);
        mac.finalize().into_bytes().to_vec()
    };
    let mut filled = 0;
    while let Some(rest) = out.get_mut(filled..).filter(|r| !r.is_empty()) {
        let mut mac = base.clone();
        mac.update(&a);
        mac.update(seed);
        let block = mac.finalize().into_bytes();
        for (o, b) in rest.iter_mut().zip(block.iter()) {
            *o ^= *b;
        }
        filled = filled.saturating_add(block.len());
        let mut next = base.clone();
        next.update(&a);
        a = next.finalize().into_bytes().to_vec();
    }
}

/// What a client and server each contribute to the key material without the TLS exporter.
pub struct KeySource {
    pub pre_master: Zeroizing<[u8; 48]>,
    pub client: Zeroizing<[u8; 64]>,
    pub server: Zeroizing<[u8; 64]>,
}

impl KeySource {
    pub fn material(&self, client_sid: &[u8; 8], server_sid: &[u8; 8]) -> Zeroizing<[u8; KEY_MATERIAL]> {
        let (client1, client2) = self.client.split_at(32);
        let (server1, server2) = self.server.split_at(32);
        let mut master = Zeroizing::new([0u8; 48]);
        let seed: Vec<u8> = [b"OpenVPN master secret".as_slice(), client1, server1].concat();
        tls1_prf(self.pre_master.as_slice(), &seed, master.as_mut_slice());
        let seed: Vec<u8> =
            [b"OpenVPN key expansion".as_slice(), client2, server2, client_sid.as_slice(), server_sid.as_slice()]
                .concat();
        let mut material = Zeroizing::new([0u8; KEY_MATERIAL]);
        tls1_prf(master.as_slice(), &seed, material.as_mut_slice());
        material
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    const fn material() -> [u8; KEY_MATERIAL] {
        let mut m = [0u8; KEY_MATERIAL];
        let mut i = 0;
        while i < KEY_MATERIAL {
            m[i] = i as u8;
            i += 1;
        }
        m
    }

    /// The server's view: its halves swapped, so what one seals the other opens.
    fn mirrored() -> [u8; KEY_MATERIAL] {
        let m = material();
        let mut out = [0u8; KEY_MATERIAL];
        out[..128].copy_from_slice(&m[128..]);
        out[128..].copy_from_slice(&m[..128]);
        out
    }

    fn pair(cipher: Cipher, peer: Option<u32>, framing: Framing) -> (Data, Data) {
        (
            Data::new(DataKey::new(0, &material(), cipher).unwrap(), peer, framing),
            Data::new(DataKey::new(0, &mirrored(), cipher).unwrap(), peer, framing),
        )
    }

    #[test]
    fn every_cipher_and_framing_round_trips() {
        for cipher in Cipher::ALL {
            for peer in [None, Some(7)] {
                for framing in [Framing::None, Framing::Lzo, Framing::Swap, Framing::V2] {
                    let (mut a, mut b) = pair(cipher, peer, framing);
                    for packet in [&b"\x45ip packet"[..], b"\x50starts like a header", b"x"] {
                        let wire = a.seal(packet).unwrap();
                        assert_eq!(b.open(&wire).as_deref(), Some(packet), "{cipher:?} {peer:?} {framing:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_wire_format_is_openvpns() {
        let (mut a, _) = pair(Cipher::Aes256Gcm, Some(0x0a0b0c), Framing::None);
        let wire = a.seal(b"abcd").unwrap();
        assert_eq!(wire[..8], [OP_DATA_V2 << 3, 0x0a, 0x0b, 0x0c, 0, 0, 0, 1], "op, peer id, packet id");
        assert_eq!(wire.len(), 4 + 4 + 16 + 4);
        let (mut v1, _) = pair(Cipher::Aes256Gcm, None, Framing::None);
        let wire = v1.seal(b"abcd").unwrap();
        assert_eq!(wire[..5], [OP_DATA_V1 << 3, 0, 0, 0, 1]);
    }

    #[test]
    fn forged_replayed_and_stale_packets_are_dropped() {
        let (mut a, mut b) = pair(Cipher::Aes256Gcm, Some(1), Framing::None);
        let first = a.seal(b"one").unwrap();
        let second = a.seal(b"two").unwrap();
        assert!(b.open(&second).is_some());
        assert!(b.open(&first).is_some(), "out of order is fine");
        assert!(b.open(&first).is_none(), "twice is not");
        let mut forged = a.seal(b"three").unwrap();
        *forged.last_mut().unwrap() ^= 1;
        assert!(b.open(&forged).is_none());
        let mut retagged = a.seal(b"four").unwrap();
        retagged[3] ^= 1;
        assert!(b.open(&retagged).is_none(), "the header is authenticated");
        assert!(b.open(&[]).is_none());
        assert!(b.open(&[OP_DATA_V2 << 3, 0, 0]).is_none());
    }

    #[test]
    fn a_rekey_keeps_the_old_key_for_late_packets() {
        let (mut a, mut b) = pair(Cipher::Aes128Gcm, None, Framing::None);
        let late = a.seal(b"late").unwrap();
        a.rotate(DataKey::new(1, &mirrored(), Cipher::Aes128Gcm).unwrap());
        b.rotate(DataKey::new(1, &material(), Cipher::Aes128Gcm).unwrap());
        let fresh = a.seal(b"fresh").unwrap();
        assert_eq!(fresh[0] & 7, 1);
        assert_eq!(b.open(&fresh).as_deref(), Some(&b"fresh"[..]));
        assert_eq!(b.open(&late).as_deref(), Some(&b"late"[..]));
    }

    #[test]
    fn a_key_stops_before_its_ids_run_out() {
        let (mut a, _) = pair(Cipher::Aes256Gcm, None, Framing::None);
        a.current.next_id = PID_LIMIT;
        assert!(a.seal(b"x").is_none());
    }

    #[test]
    fn replay_window() {
        let mut r = Replay::default();
        assert!(!r.accept(0));
        assert!(r.accept(5));
        assert!(!r.accept(5));
        assert!(r.accept(3));
        assert!(!r.accept(3));
        assert!(r.accept(1000));
        assert!(!r.accept(5), "fell out of the window");
        assert!(r.accept(999));
    }

    /// RFC 2246's PRF over the published vector from the TLS working group's test set.
    #[test]
    fn the_prf_matches_a_known_answer() {
        let secret = [0xabu8; 48];
        let seed: Vec<u8> = [b"PRF Testvector".as_slice(), &[0xcd; 64]].concat();
        let mut out = [0u8; 104];
        tls1_prf(&secret, &seed, &mut out);
        assert_eq!(crate::hex::encode(&out[..16]), "d3d4d1e349b5d515044666d51de32bab",);
    }
}
