//! The small part of X.509 predatarr needs (SPEC §8.3): ECDSA P-256 certificates for its own local
//! CA and server, and reading back the few fields that decide whether to reissue them.
//!
//! The writer emits one fixed shape. The reader is strict DER and answers `None` for anything else:
//! a file it cannot read is replaced or reported, never half understood. Signing and key handling
//! stay in `aws-lc-rs`.

use std::net::IpAddr;

use crate::hash::Sha256;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::pki_types::pem::PemObject;
use zeroize::Zeroizing;

use crate::date::{Date, DateTime};

const BOOLEAN: u8 = 0x01;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const OCTET_STRING: u8 = 0x04;
const OID: u8 = 0x06;
const UTF8_STRING: u8 = 0x0c;
const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;
/// Context tags: `[0]` constructed, as in a version or the permitted subtrees.
const CONTEXT_0: u8 = 0xa0;
const ISSUER_UID: u8 = 0x81;
const SUBJECT_UID: u8 = 0x82;
const CONTEXT_3: u8 = 0xa3;
/// `keyIdentifier [0]` of an authority key identifier.
const KEY_ID: u8 = 0x80;
const DNS_NAME: u8 = 0x82;
const IP_ADDRESS: u8 = 0x87;

/// The contents of an OBJECT IDENTIFIER, without tag and length.
const CN: &[u8] = &[0x55, 0x04, 0x03];
const SKI: &[u8] = &[0x55, 0x1d, 0x0e];
const KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const SAN: &[u8] = &[0x55, 0x1d, 0x11];
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
const NAME_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x1e];
const AKI: &[u8] = &[0x55, 0x1d, 0x23];
const EXT_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
const SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];

/// KeyUsage bit strings: the unused bits in the last byte, then the bits.
const USAGE_SIGNATURE: &[u8] = &[7, 0x80];
const USAGE_CERT_AND_CRL_SIGN: &[u8] = &[1, 0x06];

/// A certificate's serial number, in bytes. A reissue on the same key needs a new one: a client
/// refuses two certificates of one issuer with the same serial.
const SERIAL_LEN: usize = 16;
/// RFC 5280's length for a key identifier, the first bytes of the SHA-256 of the public key info.
const KEY_ID_LEN: usize = 20;
const PEM_WIDTH: usize = 64;

/// An element: `tag`, DER length, then `parts` in order.
fn tlv(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = Vec::with_capacity(len + 6);
    out.push(tag);
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let bytes = len.to_be_bytes();
        let skip = bytes.iter().take_while(|b| **b == 0).count();
        out.push(0x80 | (bytes.len() - skip) as u8);
        out.extend_from_slice(&bytes[skip..]);
    }
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

fn seq(parts: &[&[u8]]) -> Vec<u8> {
    tlv(SEQUENCE, parts)
}

fn oid(body: &[u8]) -> Vec<u8> {
    tlv(OID, &[body])
}

fn bit_string(bytes: &[u8]) -> Vec<u8> {
    tlv(BIT_STRING, &[&[0], bytes])
}

/// A positive INTEGER from big-endian bytes.
fn positive_integer(bytes: &[u8]) -> Vec<u8> {
    let start = bytes.iter().take_while(|b| **b == 0).count().min(bytes.len().saturating_sub(1));
    let bytes = &bytes[start..];
    if bytes.first().is_some_and(|b| b & 0x80 != 0) { tlv(INTEGER, &[&[0], bytes]) } else { tlv(INTEGER, &[bytes]) }
}

/// A distinguished name of one common name.
fn name(common_name: &str) -> Vec<u8> {
    let attribute = seq(&[&oid(CN), &tlv(UTF8_STRING, &[common_name.as_bytes()])]);
    seq(&[&tlv(SET, &[&attribute])])
}

/// RFC 5280: UTCTime for 1950–2049, GeneralizedTime otherwise.
fn time(ts: i64) -> Result<Vec<u8>, String> {
    let t = DateTime::from_unix(ts).ok_or("a certificate date is out of range")?;
    let year = t.date.year();
    if !(0..=9999).contains(&year) {
        return Err("a certificate date is out of range".to_owned());
    }
    let rest = format!("{:02}{:02}{:02}{:02}{:02}Z", t.date.month(), t.date.day(), t.hour, t.minute, t.second);
    Ok(if (1950..2050).contains(&year) {
        tlv(UTC_TIME, &[format!("{:02}{rest}", year % 100).as_bytes()])
    } else {
        tlv(GENERALIZED_TIME, &[format!("{year:04}{rest}").as_bytes()])
    })
}

fn extension(id: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let value = tlv(OCTET_STRING, &[value]);
    if critical { seq(&[&oid(id), &tlv(BOOLEAN, &[&[0xff]]), &value]) } else { seq(&[&oid(id), &value]) }
}

/// A host in a certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    Dns(String),
    Ip(IpAddr),
}

impl Host {
    /// A general name: the bytes of an address, or the DNS name.
    fn general_name(&self) -> Vec<u8> {
        match self {
            Self::Dns(name) => tlv(DNS_NAME, &[name.as_bytes()]),
            Self::Ip(IpAddr::V4(ip)) => tlv(IP_ADDRESS, &[&ip.octets()]),
            Self::Ip(IpAddr::V6(ip)) => tlv(IP_ADDRESS, &[&ip.octets()]),
        }
    }

    /// A name constraint's base: an address carries its mask, here the whole address.
    fn subtree(&self) -> Vec<u8> {
        match self {
            Self::Dns(_) => seq(&[&self.general_name()]),
            Self::Ip(IpAddr::V4(ip)) => seq(&[&tlv(IP_ADDRESS, &[&ip.octets(), &[0xff; 4]])]),
            Self::Ip(IpAddr::V6(ip)) => seq(&[&tlv(IP_ADDRESS, &[&ip.octets(), &[0xff; 16]])]),
        }
    }
}

/// An ECDSA P-256 key pair.
pub struct Key {
    pair: EcdsaKeyPair,
    pkcs8: Zeroizing<Vec<u8>>,
}

impl Key {
    pub fn generate() -> Result<Self, String> {
        let rng = SystemRandom::new();
        let document = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
            .map_err(|_| "the key could not be generated")?;
        Self::from_pkcs8(document.as_ref()).ok_or_else(|| "the key could not be generated".to_owned())
    }

    fn from_pkcs8(pkcs8: &[u8]) -> Option<Self> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8).ok()?;
        Some(Self { pair, pkcs8: Zeroizing::new(pkcs8.to_vec()) })
    }

    /// A PKCS#8 P-256 key; `None` for anything else.
    pub fn from_pem(pem: &str) -> Option<Self> {
        let der = PrivatePkcs8KeyDer::from_pem_slice(pem.as_bytes()).ok()?;
        Self::from_pkcs8(der.secret_pkcs8_der())
    }

    pub fn pem(&self) -> String {
        pem("PRIVATE KEY", &self.pkcs8)
    }

    /// The SubjectPublicKeyInfo.
    fn spki(&self) -> Vec<u8> {
        let algorithm = seq(&[&oid(EC_PUBLIC_KEY), &oid(P256)]);
        seq(&[&algorithm, &bit_string(self.pair.public_key().as_ref())])
    }

    fn id(&self) -> Vec<u8> {
        key_id(&self.spki())
    }
}

fn key_id(spki: &[u8]) -> Vec<u8> {
    Sha256::digest(spki)[..KEY_ID_LEN].to_vec()
}

/// What sets a certificate apart.
pub enum Role<'a> {
    /// Stands alone, signed by its own key.
    SelfSigned,
    /// A CA that signs end certificates and may vouch for `permitted` only.
    Ca { permitted: &'a [Host] },
    /// A server certificate signed by `issuer`, whose key is `issuer_key`.
    Server { issuer: &'a Certificate<'a>, issuer_key: &'a Key },
}

/// One certificate to write.
pub struct Params<'a> {
    pub common_name: &'a str,
    /// Empty for a CA.
    pub hosts: &'a [Host],
    pub not_before: i64,
    pub not_after: i64,
    pub role: Role<'a>,
}

/// The authority's key, the names, the usages, then what makes a CA one.
fn extensions(params: &Params<'_>, key: &Key) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if let Role::Server { issuer, issuer_key } = &params.role {
        let id = issuer.subject_key_id().map_or_else(|| issuer_key.id(), <[u8]>::to_vec);
        out.push(extension(AKI, false, &seq(&[&tlv(KEY_ID, &[&id])])));
    }
    if !params.hosts.is_empty() {
        let names: Vec<Vec<u8>> = params.hosts.iter().map(Host::general_name).collect();
        let parts: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
        out.push(extension(SAN, false, &seq(&parts)));
    }
    match &params.role {
        Role::SelfSigned => {}
        Role::Server { .. } => {
            out.push(extension(KEY_USAGE, true, &tlv(BIT_STRING, &[USAGE_SIGNATURE])));
            out.push(extension(EXT_KEY_USAGE, false, &seq(&[&oid(SERVER_AUTH)])));
        }
        Role::Ca { permitted } => {
            out.push(extension(KEY_USAGE, true, &tlv(BIT_STRING, &[USAGE_CERT_AND_CRL_SIGN])));
            let subtrees: Vec<Vec<u8>> = permitted.iter().map(Host::subtree).collect();
            let parts: Vec<&[u8]> = subtrees.iter().map(Vec::as_slice).collect();
            out.push(extension(NAME_CONSTRAINTS, true, &seq(&[&tlv(CONTEXT_0, &parts)])));
            out.push(extension(SKI, false, &tlv(OCTET_STRING, &[&key.id()])));
            // cA, and no CA may sit below this one.
            let constraints = seq(&[&tlv(BOOLEAN, &[&[0xff]]), &tlv(INTEGER, &[&[0]])]);
            out.push(extension(BASIC_CONSTRAINTS, true, &constraints));
        }
    }
    out
}

/// A new certificate for `key`, DER.
pub fn issue(params: &Params<'_>, key: &Key) -> Result<Vec<u8>, String> {
    let (signer, issuer_name) = match &params.role {
        Role::Server { issuer, issuer_key } => (*issuer_key, issuer.subject.to_vec()),
        Role::SelfSigned | Role::Ca { .. } => (key, name(params.common_name)),
    };
    let algorithm = seq(&[&oid(ECDSA_SHA256)]);
    let mut serial = crate::secrets::random_bytes::<SERIAL_LEN>();
    // Positive, and with its top byte in use: a serial always takes all its bytes.
    serial[0] = (serial[0] & 0x7f) | 0x40;
    let extensions = extensions(params, key);
    let extension_parts: Vec<&[u8]> = extensions.iter().map(Vec::as_slice).collect();
    let tbs = seq(&[
        &tlv(CONTEXT_0, &[&tlv(INTEGER, &[&[2]])]),
        &positive_integer(&serial),
        &algorithm,
        &issuer_name,
        &seq(&[&time(params.not_before)?, &time(params.not_after)?]),
        &name(params.common_name),
        &key.spki(),
        &tlv(CONTEXT_3, &[&seq(&extension_parts)]),
    ]);
    let signature = signer.pair.sign(&SystemRandom::new(), &tbs).map_err(|_| "the certificate could not be signed")?;
    Ok(seq(&[&tbs, &algorithm, &bit_string(signature.as_ref())]))
}

/// PEM with the usual 64-column lines.
pub fn pem(label: &str, der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in body.as_bytes().chunks(PEM_WIDTH) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// The DER of a PEM certificate.
pub fn der_of_pem(pem: &str) -> Option<CertificateDer<'static>> {
    CertificateDer::from_pem_slice(pem.as_bytes()).ok()
}

/// Reads DER elements one after the other.
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    fn peek_tag(self) -> Option<u8> {
        self.0.first().copied()
    }

    /// The next element's tag, contents and whole encoding. Only short tags and the shortest
    /// definite length are DER.
    fn element(&mut self) -> Option<(u8, &'a [u8], &'a [u8])> {
        let input = self.0;
        let (&tag, rest) = input.split_first()?;
        if tag & 0x1f == 0x1f {
            return None;
        }
        let (&first, rest) = rest.split_first()?;
        let (len, rest) = if first < 0x80 {
            (usize::from(first), rest)
        } else {
            let count = usize::from(first & 0x7f);
            if count == 0 || count > size_of::<u32>() || rest.len() < count {
                return None;
            }
            let (bytes, rest) = rest.split_at(count);
            if bytes[0] == 0 {
                return None;
            }
            let len = bytes.iter().fold(0usize, |len, b| len << 8 | usize::from(*b));
            if len < 0x80 {
                return None;
            }
            (len, rest)
        };
        if rest.len() < len {
            return None;
        }
        let (contents, rest) = rest.split_at(len);
        self.0 = rest;
        Some((tag, contents, &input[..input.len() - rest.len()]))
    }

    fn expect(&mut self, tag: u8) -> Option<&'a [u8]> {
        let (found, contents, _) = self.element()?;
        (found == tag).then_some(contents)
    }

    /// The next element when it has this tag.
    fn optional(&mut self, tag: u8) -> Option<&'a [u8]> {
        if self.peek_tag() == Some(tag) { self.expect(tag) } else { None }
    }
}

fn two_digits(pair: &[u8]) -> Option<u32> {
    match pair {
        [a @ b'0'..=b'9', b @ b'0'..=b'9'] => Some(u32::from(a - b'0') * 10 + u32::from(b - b'0')),
        _ => None,
    }
}

/// A validity time as Unix seconds. Only the `Z` forms are DER.
fn read_time(tag: u8, contents: &[u8]) -> Option<i64> {
    let (year, rest) = match (tag, contents.len()) {
        (UTC_TIME, 13) => {
            let year = two_digits(&contents[..2])?;
            (if year < 50 { 2000 + year } else { 1900 + year }, &contents[2..])
        }
        (GENERALIZED_TIME, 15) => (two_digits(&contents[..2])? * 100 + two_digits(&contents[2..4])?, &contents[4..]),
        _ => return None,
    };
    if rest[10] != b'Z' {
        return None;
    }
    let field = |at: usize| two_digits(&rest[at..at + 2]);
    let (month, day, hour, minute, second) = (field(0)?, field(2)?, field(4)?, field(6)?, field(8)?);
    let date = Date::new(year as i32, month as u8, day as u8)?;
    (hour <= 23 && minute <= 59 && second <= 59).then(|| date.at(hour as u8, minute as u8, second as u8))
}

/// One extension of a parsed certificate.
struct Extension<'a> {
    id: &'a [u8],
    value: &'a [u8],
}

/// A parsed certificate: what predatarr looks at, borrowed from its DER.
pub struct Certificate<'a> {
    /// The subject's whole encoding.
    subject: &'a [u8],
    pub not_before: i64,
    pub not_after: i64,
    extensions: Vec<Extension<'a>>,
}

impl<'a> Certificate<'a> {
    pub fn parse(der: &'a [u8]) -> Option<Self> {
        let mut outer = Reader(der);
        let mut certificate = Reader(outer.expect(SEQUENCE)?);
        if !outer.is_empty() {
            return None;
        }
        let mut tbs = Reader(certificate.expect(SEQUENCE)?);
        certificate.expect(SEQUENCE)?;
        certificate.expect(BIT_STRING)?;
        if !certificate.is_empty() {
            return None;
        }
        tbs.optional(CONTEXT_0);
        tbs.expect(INTEGER)?;
        tbs.expect(SEQUENCE)?;
        tbs.expect(SEQUENCE)?;
        let mut validity = Reader(tbs.expect(SEQUENCE)?);
        let (tag, contents, _) = validity.element()?;
        let not_before = read_time(tag, contents)?;
        let (tag, contents, _) = validity.element()?;
        let not_after = read_time(tag, contents)?;
        if !validity.is_empty() {
            return None;
        }
        let (tag, _, subject) = tbs.element()?;
        if tag != SEQUENCE {
            return None;
        }
        tbs.expect(SEQUENCE)?;
        tbs.optional(ISSUER_UID);
        tbs.optional(SUBJECT_UID);
        let extensions = match tbs.optional(CONTEXT_3) {
            Some(wrapped) => Self::extensions(wrapped)?,
            None => Vec::new(),
        };
        tbs.is_empty().then_some(Self { subject, not_before, not_after, extensions })
    }

    /// Each extension once: two of a kind have no agreed meaning.
    fn extensions(wrapped: &'a [u8]) -> Option<Vec<Extension<'a>>> {
        let mut wrapper = Reader(wrapped);
        let mut list = Reader(wrapper.expect(SEQUENCE)?);
        if !wrapper.is_empty() {
            return None;
        }
        let mut out: Vec<Extension<'a>> = Vec::new();
        while !list.is_empty() {
            let mut one = Reader(list.expect(SEQUENCE)?);
            let id = one.expect(OID)?;
            one.optional(BOOLEAN);
            let value = one.expect(OCTET_STRING)?;
            if !one.is_empty() || out.iter().any(|e| e.id == id) {
                return None;
            }
            out.push(Extension { id, value });
        }
        Some(out)
    }

    fn extension(&self, id: &[u8]) -> Option<&'a [u8]> {
        self.extensions.iter().find(|e| e.id == id).map(|e| e.value)
    }

    /// Whether basic constraints call this a CA.
    pub fn is_ca(&self) -> bool {
        let read = |value: &'a [u8]| {
            let mut outer = Reader(value);
            let mut constraints = Reader(outer.expect(SEQUENCE)?);
            (constraints.optional(BOOLEAN)? == [0xff]).then_some(())
        };
        self.extension(BASIC_CONSTRAINTS).and_then(read).is_some()
    }

    /// Whether extended key usage allows serving TLS.
    pub fn server_auth(&self) -> bool {
        let read = |value: &'a [u8]| {
            let mut outer = Reader(value);
            let mut usages = Reader(outer.expect(SEQUENCE)?);
            while !usages.is_empty() {
                if usages.expect(OID)? == SERVER_AUTH {
                    return Some(());
                }
            }
            None
        };
        self.extension(EXT_KEY_USAGE).and_then(read).is_some()
    }

    /// The subject alternative names that are hosts, in the spelling of [`host_of`]. `None` without
    /// the extension or when it cannot be read.
    pub fn hosts(&self) -> Option<Vec<String>> {
        let mut outer = Reader(self.extension(SAN)?);
        let mut names = Reader(outer.expect(SEQUENCE)?);
        let mut out = Vec::new();
        while !names.is_empty() {
            let (tag, contents, _) = names.element()?;
            out.extend(host_of(tag, contents)?);
        }
        Some(out)
    }

    /// The hosts in the permitted subtrees of the name constraints, each without its mask.
    pub fn permitted(&self) -> Option<Vec<String>> {
        let mut outer = Reader(self.extension(NAME_CONSTRAINTS)?);
        let mut constraints = Reader(outer.expect(SEQUENCE)?);
        let mut subtrees = Reader(constraints.expect(CONTEXT_0)?);
        let mut out = Vec::new();
        while !subtrees.is_empty() {
            let mut subtree = Reader(subtrees.expect(SEQUENCE)?);
            let (tag, contents, _) = subtree.element()?;
            let contents = match (tag, contents.len()) {
                (IP_ADDRESS, 8 | 32) => &contents[..contents.len() / 2],
                _ => contents,
            };
            out.extend(host_of(tag, contents)?);
        }
        Some(out)
    }

    /// The subject's common name, when it has one that is text.
    pub fn common_name(&self) -> Option<String> {
        const COMMON_NAME: [u8; 3] = [0x55, 0x04, 0x03];
        let mut names = Reader(Reader(self.subject).expect(SEQUENCE)?);
        while !names.is_empty() {
            let (_, set, _) = names.element()?;
            let mut pair = Reader(Reader(set).expect(SEQUENCE)?);
            let id = pair.expect(OID)?;
            let (_, value, _) = pair.element()?;
            if id == COMMON_NAME {
                return String::from_utf8(value.to_vec()).ok();
            }
        }
        None
    }

    fn subject_key_id(&self) -> Option<&'a [u8]> {
        let mut outer = Reader(self.extension(SKI)?);
        outer.expect(OCTET_STRING)
    }
}

/// A host in one spelling, for comparing with what a certificate holds.
pub fn canonical(host: &str) -> String {
    host.parse::<IpAddr>().map_or_else(|_| host.to_owned(), |ip| ip.to_string())
}

/// A general name as a host: `Some(None)` for a kind of name that is none, `None` for one that
/// cannot be read.
fn host_of(tag: u8, contents: &[u8]) -> Option<Option<String>> {
    match tag {
        DNS_NAME => Some(Some(canonical(std::str::from_utf8(contents).ok()?))),
        IP_ADDRESS => Some(match contents.len() {
            4 => Some(IpAddr::from(<[u8; 4]>::try_from(contents).ok()?).to_string()),
            16 => Some(IpAddr::from(<[u8; 16]>::try_from(contents).ok()?).to_string()),
            _ => None,
        }),
        _ => Some(None),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn hosts() -> Vec<Host> {
        vec![
            Host::Dns("predatarr.lan".into()),
            Host::Ip("192.0.2.10".parse().unwrap()),
            Host::Ip("::1".parse().unwrap()),
        ]
    }

    fn ca(key: &Key, permitted: &[Host]) -> Vec<u8> {
        let role = Role::Ca { permitted };
        let params = Params { common_name: "a CA", hosts: &[], not_before: 1000, not_after: 2_000_000_000, role };
        issue(&params, key).unwrap()
    }

    /// Installs from before aws-lc-rs hold a CA key that `ring` wrote. One that no longer read would
    /// be replaced, and every device that trusts the CA would have to be set up again.
    #[test]
    fn a_key_written_by_ring_is_read_and_signs() {
        use ring::signature::KeyPair as _;
        let rng = ring::rand::SystemRandom::new();
        let algorithm = &ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING;
        let old = ring::signature::EcdsaKeyPair::generate_pkcs8(algorithm, &rng).unwrap();
        let theirs = ring::signature::EcdsaKeyPair::from_pkcs8(algorithm, old.as_ref(), &rng).unwrap();
        let key = Key::from_pem(&pem("PRIVATE KEY", old.as_ref())).expect("the key reads");
        assert_eq!(key.pair.public_key().as_ref(), theirs.public_key().as_ref());
        let signature = key.pair.sign(&SystemRandom::new(), b"a certificate").unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, theirs.public_key().as_ref())
            .verify(b"a certificate", signature.as_ref())
            .unwrap();
    }

    #[test]
    fn lengths_use_the_shortest_form() {
        assert_eq!(tlv(OCTET_STRING, &[&[0; 0x7f]])[..2], [OCTET_STRING, 0x7f]);
        assert_eq!(tlv(OCTET_STRING, &[&[0; 0x80]])[..3], [OCTET_STRING, 0x81, 0x80]);
        assert_eq!(tlv(OCTET_STRING, &[&[0; 0xff]])[..3], [OCTET_STRING, 0x81, 0xff]);
        assert_eq!(tlv(OCTET_STRING, &[&[0; 0x100]])[..4], [OCTET_STRING, 0x82, 0x01, 0x00]);
    }

    #[test]
    fn integers_stay_positive_and_minimal() {
        assert_eq!(positive_integer(&[0x7f]), [INTEGER, 1, 0x7f]);
        assert_eq!(positive_integer(&[0x80]), [INTEGER, 2, 0, 0x80]);
        assert_eq!(positive_integer(&[0, 0, 5]), [INTEGER, 1, 5]);
        assert_eq!(positive_integer(&[0]), [INTEGER, 1, 0]);
    }

    #[test]
    fn times_switch_form_at_2050_and_round_trip() {
        for (ts, tag) in [
            (Date::new(1975, 1, 1).unwrap().at(0, 0, 0), UTC_TIME),
            (Date::new(2049, 12, 31).unwrap().at(23, 59, 59), UTC_TIME),
            (Date::new(2050, 1, 1).unwrap().at(0, 0, 0), GENERALIZED_TIME),
            (Date::new(1949, 12, 31).unwrap().at(23, 59, 59), GENERALIZED_TIME),
            (Date::new(4096, 1, 1).unwrap().at(0, 0, 0), GENERALIZED_TIME),
        ] {
            let encoded = time(ts).unwrap();
            assert_eq!(encoded[0], tag);
            assert_eq!(read_time(encoded[0], &encoded[2..]), Some(ts));
        }
        assert!(time(i64::MAX).is_err());
    }

    #[test]
    fn times_refuse_what_der_does_not_allow() {
        for (tag, text) in [
            (UTC_TIME, "2601011200+0100"),
            (UTC_TIME, "260101120000"),
            (UTC_TIME, "261301120000Z"),
            (UTC_TIME, "260230120000Z"),
            (UTC_TIME, "260101240000Z"),
            (UTC_TIME, "260101126000Z"),
            (UTC_TIME, "260101120060Z"),
            (UTC_TIME, "26010112000Z"),
            (UTC_TIME, "2601a1120000Z"),
            (GENERALIZED_TIME, "20260101120000.5Z"),
            (GENERALIZED_TIME, "20260101120000"),
            (BOOLEAN, "260101120000Z"),
        ] {
            assert_eq!(read_time(tag, text.as_bytes()), None, "{text}");
        }
    }

    #[test]
    fn a_ca_reads_back() {
        let key = Key::generate().unwrap();
        let der = ca(&key, &hosts());
        let cert = Certificate::parse(&der).unwrap();
        assert!(cert.is_ca());
        assert!(!cert.server_auth());
        assert_eq!(cert.permitted().unwrap(), ["predatarr.lan", "192.0.2.10", "::1"]);
        assert_eq!(cert.hosts(), None);
        assert_eq!((cert.not_before, cert.not_after), (1000, 2_000_000_000));
        assert_eq!(cert.subject_key_id().unwrap(), key.id());
    }

    #[test]
    fn a_server_certificate_reads_back_and_names_its_issuer() {
        let (ca_key, key) = (Key::generate().unwrap(), Key::generate().unwrap());
        let ca_der = ca(&ca_key, &hosts());
        let issuer = Certificate::parse(&ca_der).unwrap();
        let hosts = hosts();
        let role = Role::Server { issuer: &issuer, issuer_key: &ca_key };
        let params = Params { common_name: "predatarr.lan", hosts: &hosts, not_before: 1000, not_after: 2000, role };
        let (first, second) = (issue(&params, &key).unwrap(), issue(&params, &key).unwrap());
        let cert = Certificate::parse(&first).unwrap();
        assert!(!cert.is_ca());
        assert!(cert.server_auth());
        assert_eq!(cert.hosts().unwrap(), ["predatarr.lan", "192.0.2.10", "::1"]);
        assert_eq!(cert.permitted(), None);
        assert_ne!(first, second);
        let serial = |der: &[u8]| {
            let mut outer = Reader(der);
            let mut certificate = Reader(outer.expect(SEQUENCE).unwrap());
            let mut tbs = Reader(certificate.expect(SEQUENCE).unwrap());
            tbs.expect(CONTEXT_0).unwrap();
            tbs.expect(INTEGER).unwrap().to_vec()
        };
        assert_ne!(serial(&first), serial(&second), "a reissue on one key needs its own serial");
        assert_eq!(serial(&first).len(), SERIAL_LEN);
    }

    #[test]
    fn the_key_round_trips_through_pem() {
        let key = Key::generate().unwrap();
        let again = Key::from_pem(&key.pem()).unwrap();
        assert_eq!(again.spki(), key.spki());
        assert!(key.pem().starts_with("-----BEGIN PRIVATE KEY-----\n"));
        assert!(key.pem().ends_with("-----END PRIVATE KEY-----\n"));
        assert!(key.pem().lines().all(|line| line.len() <= PEM_WIDTH || line.starts_with("-----")));
        assert!(Key::from_pem("not a key").is_none());
    }

    #[test]
    fn the_reader_refuses_loose_der() {
        for bad in [
            &[0x30, 0x80, 0, 0][..],
            &[0x30, 0x81, 0x01, 0],
            &[0x30, 0x82, 0x00, 0x80],
            &[0x30, 0x85, 1, 0, 0, 0, 0],
            &[0x30, 0x05, 0],
            &[0x1f, 0x01, 0],
            &[0x30],
            &[],
        ] {
            assert!(Reader(bad).element().is_none(), "{bad:?}");
        }
        let mut two = Reader(&[0x01, 0x01, 0xff, 0x02]);
        assert_eq!(two.element().unwrap(), (0x01, &[0xff][..], &[0x01, 0x01, 0xff][..]));
        assert!(two.element().is_none());
    }

    #[test]
    fn trailing_bytes_and_repeated_extensions_are_refused() {
        let der = ca(&Key::generate().unwrap(), &hosts());
        let mut longer = der.clone();
        longer.push(0);
        assert!(Certificate::parse(&longer).is_none());
        let one = extension(SKI, false, &[]);
        assert!(Certificate::extensions(&seq(&[&one, &one])).is_none());
        assert!(Certificate::extensions(&seq(&[&one])).is_some());
    }

    #[test]
    fn a_bare_certificate_has_none_of_the_optional_parts() {
        let key = Key::generate().unwrap();
        let params = Params { common_name: "x", hosts: &[], not_before: 0, not_after: 1, role: Role::SelfSigned };
        let der = issue(&params, &key).unwrap();
        let cert = Certificate::parse(&der).unwrap();
        assert!(!cert.is_ca() && !cert.server_auth());
        assert_eq!(cert.hosts(), None);
        assert_eq!(cert.permitted(), None);
    }

    proptest! {
        #[test]
        fn no_input_panics(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            if let Some(cert) = Certificate::parse(&bytes) {
                let _ = (cert.is_ca(), cert.server_auth(), cert.hosts(), cert.permitted());
            }
        }

        #[test]
        fn a_damaged_certificate_never_panics(at in 0usize..600, value in any::<u8>(), cut in 0usize..600) {
            let mut der = ca(&Key::generate().unwrap(), &hosts());
            let i = at % der.len();
            der[i] = value;
            der.truncate(der.len() - cut % der.len());
            if let Some(cert) = Certificate::parse(&der) {
                let _ = (cert.is_ca(), cert.server_auth(), cert.hosts(), cert.permitted());
            }
        }
    }
}
