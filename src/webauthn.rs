//! Passkeys: the relying-party checks of WebAuthn Level 2 (SPEC §8.1), without a WebAuthn crate.
//!
//! What a browser hands over is checked here: the client data (a JSON text), the authenticator
//! data (a fixed layout with a CBOR key at its end) and the signature. Everything is input from
//! outside: every length is checked, CBOR is read with a depth limit and without indefinite
//! lengths (CTAP2 forbids them), and nothing here panics on a short or odd buffer.
//!
//! Attestation is not checked (the options ask for `none`): the statement inside the attestation
//! object is skipped, only the authenticator data is read.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{self, UnparsedPublicKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Random bytes in a challenge.
pub const CHALLENGE_LEN: usize = 32;
/// The longest credential id the specification allows.
pub const CREDENTIAL_ID_MAX: usize = 1023;
/// The most bytes taken for each part of an answer.
pub const CLIENT_DATA_MAX: usize = 4096;
pub const ATTESTATION_MAX: usize = 64 * 1024;
pub const AUTH_DATA_MAX: usize = 4096;
pub const SIGNATURE_MAX: usize = 1024;

/// COSE algorithm numbers offered to the authenticator, most wanted first.
pub const ALGORITHMS: [i64; 3] = [-7, -8, -257];

const FLAG_USER_PRESENT: u8 = 0x01;
const FLAG_USER_VERIFIED: u8 = 0x04;
const FLAG_BACKED_UP: u8 = 0x10;
const FLAG_ATTESTED: u8 = 0x40;
const FLAG_EXTENSIONS: u8 = 0x80;

/// Why an answer was refused. For the log and the tests; a client gets one generic message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The client data is not the JSON a browser writes.
    ClientData,
    /// Made for the other ceremony (`webauthn.create` against `webauthn.get`).
    Type,
    /// Signed for another site.
    Origin,
    /// Made inside a frame of another site.
    CrossOrigin,
    /// The authenticator data or the attestation object is malformed.
    AuthData,
    /// The authenticator answered for another relying party.
    RpId,
    /// Nobody touched the authenticator.
    NotPresent,
    /// The authenticator did not check who used it (PIN, fingerprint, face).
    NotVerified,
    /// No credential in a registration, or one with an id out of range.
    Credential,
    /// A public key of a kind predatarr does not take, or a malformed one.
    Key,
    /// The signature does not fit the key and the data.
    Signature,
}

/// Bytes as base64url without padding, the form WebAuthn's JSON uses.
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Base64url (padding tolerated) to at most `max` bytes.
pub fn unb64(text: &str, max: usize) -> Option<Vec<u8>> {
    // Four characters per three bytes: refuse before decoding anything too long.
    if text.len() > max.saturating_mul(4) / 3 + 4 {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()?;
    (bytes.len() <= max).then_some(bytes)
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

// ---- client data ----------------------------------------------------------------------------

#[derive(Deserialize)]
struct RawClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(rename = "crossOrigin", default)]
    cross_origin: bool,
}

/// Which ceremony an answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ceremony {
    Create,
    Get,
}

/// The client data of an answer: the browser's own account of what was signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientData {
    kind: String,
    /// The challenge the browser was given, decoded.
    pub challenge: Vec<u8>,
    origin: String,
    cross_origin: bool,
}

impl ClientData {
    /// Read the JSON. Unknown members are fine (browsers add some); the ones read must be there.
    pub fn parse(json: &[u8]) -> Result<Self, Error> {
        if json.len() > CLIENT_DATA_MAX {
            return Err(Error::ClientData);
        }
        let raw: RawClientData = serde_json::from_slice(json).map_err(|_| Error::ClientData)?;
        let challenge = unb64(&raw.challenge, 128).ok_or(Error::ClientData)?;
        Ok(Self { kind: raw.kind, challenge, origin: raw.origin, cross_origin: raw.cross_origin })
    }

    /// The ceremony and the site: made for `ceremony`, at `origin`, not inside another site's frame.
    pub fn check(&self, ceremony: Ceremony, origin: &str) -> Result<(), Error> {
        let want = match ceremony {
            Ceremony::Create => "webauthn.create",
            Ceremony::Get => "webauthn.get",
        };
        if self.kind != want {
            return Err(Error::Type);
        }
        if !self.origin.eq_ignore_ascii_case(origin) {
            return Err(Error::Origin);
        }
        if self.cross_origin {
            return Err(Error::CrossOrigin);
        }
        Ok(())
    }
}

/// Whether `a` and `b` are the same challenge, compared in constant time.
pub fn same_challenge(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

// ---- CBOR -----------------------------------------------------------------------------------

/// Nesting allowed while skipping a CBOR item: an attestation statement holds certificate arrays
/// inside a map, nothing deeper.
const CBOR_DEPTH: u8 = 8;

/// A reader over CBOR with definite lengths only.
struct Cbor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cbor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let out = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(out)
    }

    /// The major type and argument of the next item's head.
    fn head(&mut self) -> Option<(u8, u64)> {
        let first = *self.take(1)?.first()?;
        let (major, info) = (first >> 5, first & 0x1f);
        let arg = match info {
            0..=23 => u64::from(info),
            24 => u64::from(*self.take(1)?.first()?),
            25 => u64::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?)),
            26 => u64::from(u32::from_be_bytes(self.take(4)?.try_into().ok()?)),
            27 => u64::from_be_bytes(self.take(8)?.try_into().ok()?),
            // Reserved, and 31: an indefinite length or a break.
            _ => return None,
        };
        Some((major, arg))
    }

    /// An integer, positive or negative.
    fn int(&mut self) -> Option<i64> {
        match self.head()? {
            (0, n) => i64::try_from(n).ok(),
            (1, n) => i64::try_from(n).ok().and_then(|n| (-1_i64).checked_sub(n)),
            _ => None,
        }
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        match self.head()? {
            (2, n) => self.take(usize::try_from(n).ok()?),
            _ => None,
        }
    }

    fn text(&mut self) -> Option<&'a str> {
        match self.head()? {
            (3, n) => std::str::from_utf8(self.take(usize::try_from(n).ok()?)?).ok(),
            _ => None,
        }
    }

    fn map(&mut self) -> Option<u64> {
        match self.head()? {
            (5, n) => Some(n),
            _ => None,
        }
    }

    /// Pass over one item of any kind.
    fn skip(&mut self, depth: u8) -> Option<()> {
        let (major, arg) = self.head()?;
        match major {
            0 | 1 => Some(()),
            2 | 3 => self.take(usize::try_from(arg).ok()?).map(|_| ()),
            4 | 5 => {
                let depth = depth.checked_sub(1)?;
                let items = if major == 5 { arg.checked_mul(2)? } else { arg };
                // Each item takes a byte at least: a count past the buffer is a lie.
                if items > (self.data.len() as u64).saturating_sub(self.pos as u64) {
                    return None;
                }
                for _ in 0..items {
                    self.skip(depth)?;
                }
                Some(())
            }
            6 => self.skip(depth.checked_sub(1)?),
            // Simple values and floats: the head held all of them.
            _ => Some(()),
        }
    }
}

// ---- public keys ----------------------------------------------------------------------------

/// A credential's public key, of the three kinds predatarr takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicKey {
    /// ECDSA on P-256 with SHA-256: the uncompressed point, `04 || x || y`.
    Es256([u8; 65]),
    /// Ed25519.
    Ed25519([u8; 32]),
    /// RSASSA-PKCS1-v1_5 with SHA-256: modulus and exponent, big-endian without leading zeros.
    Rs256 { n: Vec<u8>, e: Vec<u8> },
}

fn strip_zeros(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    bytes.get(start..).unwrap_or_default()
}

impl PublicKey {
    /// The COSE algorithm number.
    pub fn algorithm(&self) -> i64 {
        match self {
            PublicKey::Es256(_) => -7,
            PublicKey::Ed25519(_) => -8,
            PublicKey::Rs256 { .. } => -257,
        }
    }

    /// The key as stored beside its algorithm number.
    pub fn to_stored(&self) -> Vec<u8> {
        match self {
            PublicKey::Es256(point) => point.to_vec(),
            PublicKey::Ed25519(key) => key.to_vec(),
            PublicKey::Rs256 { n, e } => {
                let mut out = Vec::with_capacity(n.len() + e.len() + 2);
                out.extend_from_slice(&(n.len() as u16).to_be_bytes());
                out.extend_from_slice(n);
                out.extend_from_slice(e);
                out
            }
        }
    }

    /// A stored key back. `None` for an algorithm or a length this code never stores.
    pub fn from_stored(algorithm: i64, bytes: &[u8]) -> Option<Self> {
        match algorithm {
            -7 => Some(PublicKey::Es256(bytes.try_into().ok()?)),
            -8 => Some(PublicKey::Ed25519(bytes.try_into().ok()?)),
            -257 => {
                let len = usize::from(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?));
                let rest = bytes.get(2..)?;
                let (n, e) = (rest.get(..len)?, rest.get(len..)?);
                Self::rsa(n, e)
            }
            _ => None,
        }
    }

    /// 2048 to 8192 bits, and an exponent that fits what any real key uses.
    fn rsa(n: &[u8], e: &[u8]) -> Option<Self> {
        let (n, e) = (strip_zeros(n), strip_zeros(e));
        ((256..=1024).contains(&n.len()) && (1..=8).contains(&e.len()))
            .then(|| PublicKey::Rs256 { n: n.to_vec(), e: e.to_vec() })
    }

    /// Read a COSE_Key map from the front of `cbor`.
    fn from_cose(cbor: &mut Cbor<'_>) -> Result<Self, Error> {
        let (mut kty, mut alg, mut crv) = (None, None, None);
        // The key's own members, by their labels -1, -2 and -3.
        type Part<'a> = Option<&'a [u8]>;
        let (mut p1, mut p2, mut p3): (Part, Part, Part) = (None, None, None);
        let pairs = cbor.map().ok_or(Error::Key)?;
        if pairs > 16 {
            return Err(Error::Key);
        }
        for _ in 0..pairs {
            // Labels of a COSE key are integers; a text label is something this code does not know.
            let Some(label) = cbor.int() else { return Err(Error::Key) };
            match label {
                1 => kty = Some(cbor.int().ok_or(Error::Key)?),
                3 => alg = Some(cbor.int().ok_or(Error::Key)?),
                // -1 is the curve of an EC or OKP key and the modulus of an RSA key.
                -1 => {
                    let mut probe = Cbor { data: cbor.data, pos: cbor.pos };
                    match probe.head() {
                        Some((2, _)) => p1 = Some(cbor.bytes().ok_or(Error::Key)?),
                        _ => crv = Some(cbor.int().ok_or(Error::Key)?),
                    }
                }
                -2 => p2 = Some(cbor.bytes().ok_or(Error::Key)?),
                -3 => p3 = Some(cbor.bytes().ok_or(Error::Key)?),
                _ => cbor.skip(CBOR_DEPTH).ok_or(Error::Key)?,
            }
        }
        match (kty, alg, crv) {
            // EC2, ES256, P-256: x and y.
            (Some(2), Some(-7), Some(1)) => {
                let (x, y) = (p2.ok_or(Error::Key)?, p3.ok_or(Error::Key)?);
                if x.len() != 32 || y.len() != 32 {
                    return Err(Error::Key);
                }
                let mut point = [0u8; 65];
                point[0] = 4;
                point[1..33].copy_from_slice(x);
                point[33..].copy_from_slice(y);
                Ok(PublicKey::Es256(point))
            }
            // OKP, EdDSA, Ed25519: x.
            (Some(1), Some(-8), Some(6)) => {
                let x = p2.ok_or(Error::Key)?;
                Ok(PublicKey::Ed25519(x.try_into().map_err(|_| Error::Key)?))
            }
            // RSA, RS256: n and e.
            (Some(3), Some(-257), None) => Self::rsa(p1.ok_or(Error::Key)?, p2.ok_or(Error::Key)?).ok_or(Error::Key),
            _ => Err(Error::Key),
        }
    }

    /// Whether `signature` is this key's over `message`.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        if signature.len() > SIGNATURE_MAX {
            return false;
        }
        match self {
            PublicKey::Es256(point) => {
                UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, point).verify(message, signature).is_ok()
            }
            PublicKey::Ed25519(key) => {
                UnparsedPublicKey::new(&signature::ED25519, key).verify(message, signature).is_ok()
            }
            PublicKey::Rs256 { n, e } => signature::RsaPublicKeyComponents { n, e }
                .verify(&signature::RSA_PKCS1_2048_8192_SHA256, message, signature)
                .is_ok(),
        }
    }
}

// ---- authenticator data ---------------------------------------------------------------------

/// The credential an authenticator made, from the end of its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attested {
    pub credential_id: Vec<u8>,
    pub key: PublicKey,
}

/// The authenticator's own account: for whom, with which checks, how often.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthData {
    rp_id_hash: [u8; 32],
    flags: u8,
    pub sign_count: u32,
    pub attested: Option<Attested>,
}

impl AuthData {
    /// Read the layout: 32 bytes RP ID hash, flags, counter, then the credential when the flags
    /// say so, then extensions when they say so, and nothing after.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > ATTESTATION_MAX {
            return Err(Error::AuthData);
        }
        let rp_id_hash: [u8; 32] = bytes.get(..32).and_then(|b| b.try_into().ok()).ok_or(Error::AuthData)?;
        let flags = *bytes.get(32).ok_or(Error::AuthData)?;
        let count: [u8; 4] = bytes.get(33..37).and_then(|b| b.try_into().ok()).ok_or(Error::AuthData)?;
        let mut rest = bytes.get(37..).ok_or(Error::AuthData)?;
        let attested = if flags & FLAG_ATTESTED != 0 {
            // 16 bytes AAGUID (the authenticator's model, not kept), the id's length, the id, the key.
            let len: [u8; 2] = rest.get(16..18).and_then(|b| b.try_into().ok()).ok_or(Error::AuthData)?;
            let len = usize::from(u16::from_be_bytes(len));
            if len == 0 || len > CREDENTIAL_ID_MAX {
                return Err(Error::Credential);
            }
            let id_end = 18_usize.checked_add(len).ok_or(Error::AuthData)?;
            let credential_id = rest.get(18..id_end).ok_or(Error::AuthData)?.to_vec();
            let mut cbor = Cbor::new(rest.get(id_end..).ok_or(Error::AuthData)?);
            let key = PublicKey::from_cose(&mut cbor)?;
            rest = cbor.data.get(cbor.pos..).ok_or(Error::AuthData)?;
            Some(Attested { credential_id, key })
        } else {
            None
        };
        if flags & FLAG_EXTENSIONS != 0 {
            let mut cbor = Cbor::new(rest);
            cbor.skip(CBOR_DEPTH).ok_or(Error::AuthData)?;
            rest = cbor.data.get(cbor.pos..).ok_or(Error::AuthData)?;
        }
        if !rest.is_empty() {
            return Err(Error::AuthData);
        }
        Ok(Self { rp_id_hash, flags, sign_count: u32::from_be_bytes(count), attested })
    }

    /// For this relying party, with someone present who was verified.
    fn check(&self, rp_id: &str) -> Result<(), Error> {
        if !bool::from(self.rp_id_hash.ct_eq(&sha256(rp_id.as_bytes()))) {
            return Err(Error::RpId);
        }
        if self.flags & FLAG_USER_PRESENT == 0 {
            return Err(Error::NotPresent);
        }
        if self.flags & FLAG_USER_VERIFIED == 0 {
            return Err(Error::NotVerified);
        }
        Ok(())
    }

    /// The authenticator says the credential is kept somewhere besides this device (a synced passkey).
    pub fn backed_up(&self) -> bool {
        self.flags & FLAG_BACKED_UP != 0
    }
}

/// The authenticator data inside an attestation object (`{"fmt", "attStmt", "authData"}`).
fn attested_auth_data(attestation_object: &[u8]) -> Result<&[u8], Error> {
    if attestation_object.len() > ATTESTATION_MAX {
        return Err(Error::AuthData);
    }
    let mut cbor = Cbor::new(attestation_object);
    let pairs = cbor.map().ok_or(Error::AuthData)?;
    if pairs > 8 {
        return Err(Error::AuthData);
    }
    let mut auth_data = None;
    for _ in 0..pairs {
        match cbor.text().ok_or(Error::AuthData)? {
            "authData" => auth_data = Some(cbor.bytes().ok_or(Error::AuthData)?),
            _ => cbor.skip(CBOR_DEPTH).ok_or(Error::AuthData)?,
        }
    }
    if cbor.pos != attestation_object.len() {
        return Err(Error::AuthData);
    }
    auth_data.ok_or(Error::AuthData)
}

/// What a registration brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub credential_id: Vec<u8>,
    pub key: PublicKey,
    pub sign_count: u32,
    pub backed_up: bool,
}

/// Check the answer to `navigator.credentials.create()`. The caller has matched and used up the
/// challenge in `client`.
pub fn verify_registration(
    client: &ClientData,
    attestation_object: &[u8],
    origin: &str,
    rp_id: &str,
) -> Result<Registered, Error> {
    client.check(Ceremony::Create, origin)?;
    let auth = AuthData::parse(attested_auth_data(attestation_object)?)?;
    auth.check(rp_id)?;
    let backed_up = auth.backed_up();
    let sign_count = auth.sign_count;
    let Attested { credential_id, key } = auth.attested.ok_or(Error::Credential)?;
    Ok(Registered { credential_id, key, sign_count, backed_up })
}

/// What a sign-in brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asserted {
    pub sign_count: u32,
    pub backed_up: bool,
}

/// Check the answer to `navigator.credentials.get()`: the client data, the authenticator data and
/// `signature` over `authenticator_data || SHA-256(client_data_json)` with the stored `key`. The
/// caller has matched and used up the challenge in `client`.
pub fn verify_assertion(
    client: &ClientData,
    client_data_json: &[u8],
    authenticator_data: &[u8],
    signature: &[u8],
    key: &PublicKey,
    origin: &str,
    rp_id: &str,
) -> Result<Asserted, Error> {
    client.check(Ceremony::Get, origin)?;
    if authenticator_data.len() > AUTH_DATA_MAX {
        return Err(Error::AuthData);
    }
    let auth = AuthData::parse(authenticator_data)?;
    auth.check(rp_id)?;
    let mut signed = Vec::with_capacity(authenticator_data.len() + 32);
    signed.extend_from_slice(authenticator_data);
    signed.extend_from_slice(&sha256(client_data_json));
    if !key.verify(&signed, signature) {
        return Err(Error::Signature);
    }
    Ok(Asserted { sign_count: auth.sign_count, backed_up: auth.backed_up() })
}

/// Whether a signature counter is in order: both zero (the authenticator does not count, as
/// synced passkeys do not), or risen. Anything else is a copy of the authenticator answering.
pub fn counter_in_order(stored: u32, new: u32) -> bool {
    (stored == 0 && new == 0) || new > stored
}

/// Whether `host` can be an RP ID: a DNS name, not an address (browsers refuse those), and not empty.
pub fn valid_rp_id(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.parse::<std::net::IpAddr>().is_err()
        && !host.starts_with('[')
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
        && host.bytes().any(|b| b.is_ascii_lowercase())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::testutil::passkey::{Authenticator, Kind, cbor};

    const ORIGIN: &str = "https://predatarr.example:9797";
    const RP: &str = "predatarr.example";

    fn register(a: &Authenticator, challenge: &[u8]) -> Result<Registered, Error> {
        let made = a.create(challenge, ORIGIN, RP);
        let client = ClientData::parse(&made.client_data_json)?;
        assert!(same_challenge(&client.challenge, challenge));
        verify_registration(&client, &made.attestation_object, ORIGIN, RP)
    }

    #[test]
    fn a_registration_and_a_sign_in_check_out_for_each_kind_of_key() {
        for kind in [Kind::Es256, Kind::Ed25519] {
            let mut a = Authenticator::new(kind);
            let reg = register(&a, &[7; 32]).unwrap();
            assert_eq!(reg.credential_id, a.credential_id);
            assert_eq!(PublicKey::from_stored(reg.key.algorithm(), &reg.key.to_stored()), Some(reg.key.clone()));
            let got = a.get(&[9; 32], ORIGIN, RP);
            let client = ClientData::parse(&got.client_data_json).unwrap();
            let ok = verify_assertion(
                &client,
                &got.client_data_json,
                &got.authenticator_data,
                &got.signature,
                &reg.key,
                ORIGIN,
                RP,
            )
            .unwrap();
            assert!(counter_in_order(reg.sign_count, ok.sign_count));
        }
    }

    #[test]
    fn an_rsa_key_is_read_from_cose_and_verifies() {
        // A public key and a signature made outside this code (tests/fixtures/webauthn/rs256.json).
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/webauthn/rs256.json")).unwrap();
        let part = |name: &str| unb64(fixture[name].as_str().unwrap(), 1024).unwrap();
        let (n, e, sig) = (part("n"), part("e"), part("signature"));
        let message = fixture["message"].as_str().unwrap().as_bytes();
        let mut cose = cbor::map(4);
        cose.extend(cbor::int(1));
        cose.extend(cbor::int(3));
        cose.extend(cbor::int(3));
        cose.extend(cbor::int(-257));
        cose.extend(cbor::int(-1));
        cose.extend(cbor::bytes(&n));
        cose.extend(cbor::int(-2));
        cose.extend(cbor::bytes(&e));
        let key = PublicKey::from_cose(&mut Cbor::new(&cose)).unwrap();
        assert_eq!(key.algorithm(), -257);
        let stored = PublicKey::from_stored(-257, &key.to_stored()).unwrap();
        assert_eq!(stored, key);
        assert!(stored.verify(message, &sig));
        assert!(!stored.verify(b"other", &sig));
        let mut bent = sig.clone();
        bent[0] ^= 1;
        assert!(!stored.verify(message, &bent));
        // A 1024-bit modulus is no key to take.
        assert_eq!(PublicKey::rsa(&[0xff; 128], &[1, 0, 1]), None);
    }

    #[test]
    fn what_was_signed_for_something_else_is_refused() {
        let mut a = Authenticator::new(Kind::Es256);
        let reg = register(&a, &[7; 32]).unwrap();
        let check = |got: &crate::testutil::passkey::Got, origin: &str, rp: &str, key: &PublicKey| {
            let client = ClientData::parse(&got.client_data_json)?;
            verify_assertion(&client, &got.client_data_json, &got.authenticator_data, &got.signature, key, origin, rp)
        };
        let good = a.get(&[1; 32], ORIGIN, RP);
        assert!(check(&good, ORIGIN, RP, &reg.key).is_ok());
        assert_eq!(check(&good, "https://evil.example", RP, &reg.key), Err(Error::Origin));
        assert_eq!(check(&good, ORIGIN, "other.example", &reg.key), Err(Error::RpId));
        // Another authenticator's key, a flipped bit in the data, a flipped bit in the signature.
        let other = register(&Authenticator::new(Kind::Es256), &[7; 32]).unwrap();
        assert_eq!(check(&good, ORIGIN, RP, &other.key), Err(Error::Signature));
        let mut bent = a.get(&[1; 32], ORIGIN, RP);
        bent.authenticator_data[36] ^= 1;
        assert_eq!(check(&bent, ORIGIN, RP, &reg.key), Err(Error::Signature));
        let mut bent = a.get(&[1; 32], ORIGIN, RP);
        let last = bent.signature.len() - 1;
        bent.signature[last] ^= 1;
        assert_eq!(check(&bent, ORIGIN, RP, &reg.key), Err(Error::Signature));
        // A registration answer is no sign-in, and the other way round.
        let made = a.create(&[1; 32], ORIGIN, RP);
        let client = ClientData::parse(&made.client_data_json).unwrap();
        assert_eq!(client.check(Ceremony::Get, ORIGIN), Err(Error::Type));
        let client = ClientData::parse(&good.client_data_json).unwrap();
        assert_eq!(verify_registration(&client, &made.attestation_object, ORIGIN, RP), Err(Error::Type));
    }

    #[test]
    fn an_authenticator_that_did_not_verify_its_user_is_refused() {
        let mut a = Authenticator::new(Kind::Es256);
        let reg = register(&a, &[7; 32]).unwrap();
        for (flags, want) in [(0x01, Error::NotVerified), (0x04, Error::NotPresent)] {
            a.flags = flags;
            assert_eq!(register(&a, &[7; 32]), Err(want));
            let got = a.get(&[1; 32], ORIGIN, RP);
            let client = ClientData::parse(&got.client_data_json).unwrap();
            let r = verify_assertion(
                &client,
                &got.client_data_json,
                &got.authenticator_data,
                &got.signature,
                &reg.key,
                ORIGIN,
                RP,
            );
            assert_eq!(r, Err(want));
        }
    }

    #[test]
    fn client_data_is_read_strictly_enough() {
        let ok = br#"{"type":"webauthn.get","challenge":"AQID","origin":"https://a.example","crossOrigin":false,"other_keys_can_be_added_here":"x"}"#;
        let c = ClientData::parse(ok).unwrap();
        assert_eq!(c.challenge, [1, 2, 3]);
        assert!(c.check(Ceremony::Get, "https://A.example").is_ok(), "an origin compares without case");
        let framed = br#"{"type":"webauthn.get","challenge":"AQID","origin":"https://a.example","crossOrigin":true}"#;
        assert_eq!(
            ClientData::parse(framed).unwrap().check(Ceremony::Get, "https://a.example"),
            Err(Error::CrossOrigin)
        );
        for bad in [
            &b"not json"[..],
            br#"{"type":"webauthn.get","origin":"https://a.example"}"#,
            br#"{"type":"webauthn.get","challenge":"***","origin":"https://a.example"}"#,
            br#"["webauthn.get"]"#,
        ] {
            assert_eq!(ClientData::parse(bad), Err(Error::ClientData));
        }
        assert_eq!(ClientData::parse(&vec![b' '; CLIENT_DATA_MAX + 1]), Err(Error::ClientData));
        assert!(
            same_challenge(&[1, 2], &[1, 2]) && !same_challenge(&[1, 2], &[1, 2, 3]) && !same_challenge(&[1], &[2])
        );
    }

    #[test]
    fn broken_authenticator_data_and_cbor_are_errors_never_panics() {
        let a = Authenticator::new(Kind::Es256);
        let made = a.create(&[7; 32], ORIGIN, RP);
        let auth = attested_auth_data(&made.attestation_object).unwrap().to_vec();
        assert!(AuthData::parse(&auth).unwrap().attested.is_some());
        // Every truncation, and every single flipped byte, parses or errs.
        for cut in 0..auth.len() {
            assert!(AuthData::parse(&auth[..cut]).is_err(), "cut at {cut}");
        }
        for i in 0..auth.len() {
            let mut bent = auth.clone();
            bent[i] ^= 0xff;
            let _ = AuthData::parse(&bent);
        }
        for cut in 0..made.attestation_object.len() {
            assert!(attested_auth_data(&made.attestation_object[..cut]).is_err(), "cut at {cut}");
        }
        // Bytes after the data, an indefinite length, a map that claims more than is there, deep nesting.
        let mut longer = auth.clone();
        longer.push(0);
        assert_eq!(AuthData::parse(&longer), Err(Error::AuthData));
        assert!(Cbor::new(&[0x5f, 0x41, 0x00, 0xff]).skip(CBOR_DEPTH).is_none());
        assert!(Cbor::new(&[0xbb, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).skip(CBOR_DEPTH).is_none());
        assert!(Cbor::new(&[0x81; 64]).skip(CBOR_DEPTH).is_none());
        // An id of 1024 bytes is one too long.
        let mut long_id = auth[..53].to_vec();
        long_id.extend_from_slice(&1024u16.to_be_bytes());
        long_id.extend_from_slice(&[1; 1024]);
        assert_eq!(AuthData::parse(&long_id), Err(Error::Credential));
        // An unknown curve or algorithm is no key.
        let mut cose = cbor::map(3);
        for (k, v) in [(1, 2), (3, -35), (-1, 2)] {
            cose.extend(cbor::int(k));
            cose.extend(cbor::int(v));
        }
        assert_eq!(PublicKey::from_cose(&mut Cbor::new(&cose)), Err(Error::Key));
    }

    #[test]
    fn counters_bases_and_rp_ids() {
        assert!(counter_in_order(0, 0) && counter_in_order(0, 1) && counter_in_order(5, 6));
        assert!(!counter_in_order(5, 5) && !counter_in_order(5, 0) && !counter_in_order(5, 4));
        assert_eq!(unb64(&b64(&[1, 2, 3, 250]), 4), Some(vec![1, 2, 3, 250]));
        assert_eq!(unb64("AQID+w==", 4), None, "the URL alphabet only");
        assert_eq!(unb64("AQID-w==", 4), Some(vec![1, 2, 3, 251]), "padding is tolerated");
        assert_eq!(unb64(&b64(&[0; 9]), 8), None);
        for ok in ["localhost", "predatarr.lan", "nas-1.home.example"] {
            assert!(valid_rp_id(ok), "{ok}");
        }
        for bad in ["", "192.168.1.100", "[::1]", "::1", "Host.example", "a b", "123.456"] {
            assert!(!valid_rp_id(bad), "{bad}");
        }
    }
}
