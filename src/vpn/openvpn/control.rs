//! The control channel: its wrapping (tls-auth, tls-crypt), the small reliable layer under TLS, and
//! TLS itself, which here is an ordinary rustls client fed by hand. No sockets: bytes go in and out,
//! so a whole handshake can be tested in memory.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aws_lc_rs::cipher::{AES_256, EncryptingKey, EncryptionContext, UnboundCipherKey};
use aws_lc_rs::hmac;
use aws_lc_rs::iv::FixedLength;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer, ServerName, UnixTime,
};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};
use zeroize::Zeroizing;

use super::config::{Config, ControlKey, Digest, Direction, NameCheck};
use super::data::{Cipher, DataKey, KEY_MATERIAL, KeySource};
use crate::vpn::VpnError;

pub const OP_SOFT_RESET: u8 = 3;
pub const OP_CONTROL: u8 = 4;
pub const OP_ACK: u8 = 5;
pub const OP_HARD_RESET_CLIENT: u8 = 7;
pub const OP_HARD_RESET_SERVER: u8 = 8;

const SID_LEN: usize = 8;
const ID_LEN: usize = 4;
const CRYPT_TAG: usize = 32;
const KEY_SLOT: usize = 64;
/// Payload of one control packet; with its headers it stays under the usual `tls-mtu`.
const CHUNK: usize = 1100;
/// Unacknowledged control packets on the way.
const WINDOW: usize = 6;
const MAX_ACKS: usize = 8;
const MAX_PENDING: usize = 512;
const RESEND_MIN: Duration = Duration::from_secs(2);
const RESEND_MAX: Duration = Duration::from_secs(16);
const KEY_METHOD: u8 = 2;
/// Key source of a client: 48-byte secret and two 32-byte randoms.
const SERVER_RANDOMS: usize = 64;
const EXPORTER_LABEL: &[u8] = b"EXPORTER-OpenVPN-datakeys";
const SERVER_AUTH: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 1];
/// Bits of IV_PROTO: DATA_V2, REQUEST_PUSH, TLS_KEY_EXPORT.
const IV_PROTO: u32 = 2 | 4 | 8;
/// What a real client of the same abilities says, so servers treat this one as modern.
const IV_VER: &str = "2.6.0";

/// Keys of one direction pair before TLS: what tls-auth signs with and tls-crypt seals with.
pub enum Wrap {
    Plain,
    Auth {
        seal: hmac::Key,
        open: hmac::Key,
        len: usize,
        id: u32,
        time: u32,
    },
    Crypt {
        seal_cipher: EncryptingKey,
        seal: hmac::Key,
        open_cipher: EncryptingKey,
        open: hmac::Key,
        id: u32,
        time: u32,
    },
}

fn slot(key: &[u8], index: usize, part: usize) -> Option<&[u8]> {
    let start = index.checked_mul(KEY_SLOT * 2)?.checked_add(part.checked_mul(KEY_SLOT)?)?;
    key.get(start..)?.get(..KEY_SLOT)
}

fn ctr_key(key: &[u8]) -> Option<EncryptingKey> {
    EncryptingKey::ctr(UnboundCipherKey::new(&AES_256, key).ok()?).ok()
}

/// AES-256-CTR from the first 16 bytes of `iv`, which is its own inverse. On `None` `data` must not
/// be sent: it may still be plaintext.
fn ctr(cipher: &EncryptingKey, iv: &[u8], data: &mut [u8]) -> Option<()> {
    let counter = FixedLength::from(*iv.first_chunk::<16>()?);
    cipher.less_safe_encrypt(data, EncryptionContext::Iv128(counter)).ok()?;
    Some(())
}

impl Wrap {
    pub fn new(key: &ControlKey) -> Option<Self> {
        let time = u32::try_from(crate::now()).unwrap_or(1);
        Some(match key {
            ControlKey::None => Self::Plain,
            ControlKey::Auth { key, direction, digest } => {
                let (algorithm, len) = match digest {
                    Digest::Sha1 => (hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, 20),
                    Digest::Sha256 => (hmac::HMAC_SHA256, 32),
                    Digest::Sha384 => (hmac::HMAC_SHA384, 48),
                    Digest::Sha512 => (hmac::HMAC_SHA512, 64),
                };
                let (out, inn) = match direction {
                    Direction::Both => (0, 0),
                    Direction::Normal => (0, 1),
                    Direction::Inverse => (1, 0),
                };
                let part = |index| Some(hmac::Key::new(algorithm, slot(key, index, 1)?.get(..len)?));
                Self::Auth { seal: part(out)?, open: part(inn)?, len, id: 1, time }
            }
            // A client always takes the second half of a tls-crypt key to send.
            ControlKey::Crypt { key } => {
                let cipher = |index| ctr_key(slot(key, index, 0)?.get(..32)?);
                let mac = |index| Some(hmac::Key::new(hmac::HMAC_SHA256, slot(key, index, 1)?.get(..32)?));
                Self::Crypt {
                    seal_cipher: cipher(1)?,
                    seal: mac(1)?,
                    open_cipher: cipher(0)?,
                    open: mac(0)?,
                    id: 1,
                    time,
                }
            }
        })
    }

    /// `head` is the opcode and session id; `body` the rest of a control packet. `None` only when
    /// the cipher fails.
    fn seal(&mut self, head: &[u8], body: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(head.len().saturating_add(body.len()).saturating_add(64));
        out.extend_from_slice(head);
        match self {
            Self::Plain => out.extend_from_slice(body),
            Self::Auth { seal, id, time, .. } => {
                let pid = [id.to_be_bytes(), time.to_be_bytes()].concat();
                *id = id.wrapping_add(1);
                let mut ctx = hmac::Context::with_key(seal);
                ctx.update(&pid);
                ctx.update(head);
                ctx.update(body);
                out.extend_from_slice(ctx.sign().as_ref());
                out.extend_from_slice(&pid);
                out.extend_from_slice(body);
            }
            Self::Crypt { seal_cipher, seal, id, time, .. } => {
                let pid = [id.to_be_bytes(), time.to_be_bytes()].concat();
                *id = id.wrapping_add(1);
                out.extend_from_slice(&pid);
                let mut ctx = hmac::Context::with_key(seal);
                ctx.update(&out);
                ctx.update(body);
                let tag = ctx.sign();
                out.extend_from_slice(tag.as_ref());
                let mut sealed = body.to_vec();
                ctr(seal_cipher, tag.as_ref(), &mut sealed)?;
                out.extend_from_slice(&sealed);
            }
        }
        Some(out)
    }

    /// The body of a wrapped packet, or `None`: it does not come from a holder of the key.
    fn open(&self, packet: &[u8]) -> Option<Vec<u8>> {
        let head_len = 1 + SID_LEN;
        let (head, rest) = packet.split_at_checked(head_len)?;
        match self {
            Self::Plain => Some(rest.to_vec()),
            Self::Auth { open, len, .. } => {
                let (mac, rest) = rest.split_at_checked(*len)?;
                let (pid, body) = rest.split_at_checked(2 * ID_LEN)?;
                let mut ctx = hmac::Context::with_key(open);
                ctx.update(pid);
                ctx.update(head);
                ctx.update(body);
                crate::hash::ct_eq(ctx.sign().as_ref(), mac).then_some(())?;
                Some(body.to_vec())
            }
            Self::Crypt { open_cipher, open, .. } => {
                let (pid, rest) = rest.split_at_checked(2 * ID_LEN)?;
                let (tag, sealed) = rest.split_at_checked(CRYPT_TAG)?;
                let mut body = sealed.to_vec();
                ctr(open_cipher, tag, &mut body)?;
                let mut ctx = hmac::Context::with_key(open);
                ctx.update(head);
                ctx.update(pid);
                ctx.update(&body);
                crate::hash::ct_eq(ctx.sign().as_ref(), tag).then_some(())?;
                Some(body)
            }
        }
    }
}

/// OpenVPN checks a server against its config's CA, not against a host name: providers put many
/// names behind one CA. A `remote` is not what is being verified, so rustls' own name check goes;
/// the chain, validity and `serverAuth` stay, and `verify-x509-name` is the name check.
#[derive(Debug)]
struct Verifier {
    roots: Vec<CertificateDer<'static>>,
    name: Option<NameCheck>,
    provider: Arc<CryptoProvider>,
}

fn name_matches(check: &NameCheck, der: &[u8]) -> bool {
    let Some(name) = crate::x509::Certificate::parse(der).and_then(|c| c.common_name()) else { return false };
    match check {
        NameCheck::Exact(want) => name == *want,
        NameCheck::Prefix(want) => name.starts_with(want.as_str()),
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let refused = || rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure);
        let anchors: Vec<_> =
            self.roots.iter().map(webpki::anchor_from_trusted_cert).collect::<Result<_, _>>().map_err(|_| refused())?;
        let cert = webpki::EndEntityCert::try_from(end_entity).map_err(|_| refused())?;
        // Absent is fine on old provider certificates; a client's own certificate says clientAuth.
        let usage = webpki::KeyUsage::required_if_present(SERVER_AUTH);
        cert.verify_for_usage(webpki::ALL_VERIFICATION_ALGS, &anchors, intermediates, now, usage, None, None)
            .map_err(|_| refused())?;
        if let Some(check) = &self.name
            && !name_matches(check, end_entity)
        {
            return Err(refused());
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn private_key(der: &[u8]) -> Option<PrivateKeyDer<'static>> {
    // The stored form lost its label; try the three kinds a PEM block can hold.
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let kinds: [PrivateKeyDer<'static>; 3] = [
        PrivatePkcs8KeyDer::from(der.to_vec()).into(),
        PrivatePkcs1KeyDer::from(der.to_vec()).into(),
        PrivateSec1KeyDer::from(der.to_vec()).into(),
    ];
    kinds.into_iter().find(|k| provider.key_provider.load_private_key(k.clone_key()).is_ok())
}

pub fn tls_config(config: &Config) -> Result<Arc<ClientConfig>, VpnError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(Verifier {
        roots: config.ca.clone(),
        name: config.name_check.clone(),
        provider: Arc::clone(&provider),
    });
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| VpnError::Local)?
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    let mut tls = match &config.key {
        Some(key) => {
            let key = private_key(key).ok_or(VpnError::Protocol)?;
            builder.with_client_auth_cert(config.cert.clone(), key).map_err(|_| VpnError::Protocol)?
        }
        None => builder.with_no_client_auth(),
    };
    tls.enable_sni = false;
    tls.resumption = rustls::client::Resumption::disabled();
    Ok(Arc::new(tls))
}

fn peer_info(config: &Config) -> String {
    let ciphers: Vec<&str> = config.ciphers.iter().map(|c| c.name()).collect();
    format!(
        "IV_VER={IV_VER}\nIV_PLAT=linux\nIV_PROTO={IV_PROTO}\nIV_NCP=2\nIV_CIPHERS={}\nIV_LZO_STUB=1\nIV_COMP_STUB=1\nIV_COMP_STUBv2=1\nIV_TCPNL=1\nIV_GUI_VER=predatarr\n",
        ciphers.join(":")
    )
}

fn string_field(out: &mut Vec<u8>, value: &str) {
    if value.is_empty() {
        out.extend_from_slice(&0u16.to_be_bytes());
        return;
    }
    // A length that fits comes from the config checks: logins are at most 255 bytes.
    let len = u16::try_from(value.len().saturating_add(1)).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(value.as_bytes());
    out.push(0);
}

/// One packet the reliable layer is responsible for.
struct Pending {
    id: u32,
    op: u8,
    payload: Vec<u8>,
    due: Option<Instant>,
    wait: Duration,
}

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    /// Waiting for the first answer before TLS starts.
    Reset,
    Handshake,
    /// Our keys are sent; the server's are due.
    KeysSent,
    Ready,
}

/// What finished happening.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// The first key exchange is done: ask for the configuration.
    Ready,
    /// A later key exchange is done, keys derived.
    Rekeyed(u8),
    Pushed(String),
    /// The server ended it.
    AuthFailed,
    Restart,
}

/// One key_id's TLS session and what it has exchanged.
struct KeyState {
    id: u8,
    tls: ClientConnection,
    phase: Phase,
    next_send: u32,
    pending: VecDeque<Pending>,
    next_recv: u32,
    held: BTreeMap<u32, Vec<u8>>,
    acks: Vec<u32>,
    text: Vec<u8>,
    source: KeySource,
    started: Instant,
}

impl KeyState {
    fn new(id: u8, tls: &Arc<ClientConfig>, now: Instant) -> Result<Self, VpnError> {
        let name = ServerName::try_from("openvpn").map_err(|_| VpnError::Local)?;
        Ok(Self {
            id,
            tls: ClientConnection::new(Arc::clone(tls), name).map_err(|_| VpnError::Local)?,
            phase: Phase::Reset,
            next_send: 0,
            pending: VecDeque::new(),
            next_recv: 0,
            held: BTreeMap::new(),
            acks: Vec::new(),
            text: Vec::new(),
            source: KeySource {
                pre_master: Zeroizing::new(crate::secrets::random_bytes()),
                client: Zeroizing::new(crate::secrets::random_bytes()),
                server: Zeroizing::new([0; SERVER_RANDOMS]),
            },
            started: now,
        })
    }

    fn queue(&mut self, op: u8, payload: Vec<u8>) {
        let id = self.next_send;
        self.next_send = id.wrapping_add(1);
        self.pending.push_back(Pending { id, op, payload, due: None, wait: RESEND_MIN });
    }

    /// Hand what TLS wants sent to the reliable layer.
    fn pump_tls(&mut self) -> Result<(), VpnError> {
        let mut out = Vec::new();
        while self.tls.wants_write() {
            self.tls.write_tls(&mut out).map_err(|_| VpnError::Protocol)?;
        }
        for chunk in out.chunks(CHUNK) {
            self.queue(OP_CONTROL, chunk.to_vec());
        }
        if self.pending.len() > MAX_PENDING {
            return Err(VpnError::Protocol);
        }
        Ok(())
    }

    fn take_ack(&mut self, ids: &[u32]) {
        self.pending.retain(|p| !ids.contains(&p.id));
    }

    /// Accept control packet `id` for delivery in order.
    fn accept(&mut self, id: u32, payload: Vec<u8>) -> Result<(), VpnError> {
        self.acks.push(id);
        if id >= self.next_recv && id.wrapping_sub(self.next_recv) < MAX_PENDING as u32 {
            self.held.entry(id).or_insert(payload);
        }
        while let Some(payload) = self.held.remove(&self.next_recv) {
            self.next_recv = self.next_recv.wrapping_add(1);
            if !payload.is_empty() {
                self.tls_input(&payload)?;
            }
        }
        Ok(())
    }

    fn tls_input(&mut self, mut bytes: &[u8]) -> Result<(), VpnError> {
        while !bytes.is_empty() {
            self.tls.read_tls(&mut bytes).map_err(|_| VpnError::Protocol)?;
            let state = self.tls.process_new_packets().map_err(|e| match e {
                rustls::Error::InvalidCertificate(_) => VpnError::Certificate,
                rustls::Error::AlertReceived(_) => VpnError::Auth,
                _ => VpnError::Protocol,
            })?;
            if state.plaintext_bytes_to_read() > 0 {
                let mut plain = vec![0u8; state.plaintext_bytes_to_read()];
                self.tls.reader().read_exact(&mut plain).map_err(|_| VpnError::Protocol)?;
                self.text.extend_from_slice(&plain);
            }
        }
        Ok(())
    }

    fn write_text(&mut self, text: &[u8]) -> Result<(), VpnError> {
        self.tls.writer().write_all(text).map_err(|_| VpnError::Protocol)?;
        self.pump_tls()
    }

    /// Key method 2: what a client sends once TLS is up.
    fn send_keys(&mut self, config: &Config, token: Option<&str>) -> Result<(), VpnError> {
        let mut out = Zeroizing::new(Vec::with_capacity(1024));
        out.extend_from_slice(&[0, 0, 0, 0, KEY_METHOD]);
        out.extend_from_slice(self.source.pre_master.as_slice());
        out.extend_from_slice(self.source.client.as_slice());
        // Only for logs on the far side, since negotiation came in.
        string_field(
            &mut out,
            "V4,dev-type tun,link-mtu 1500,tun-mtu 1500,proto UDPv4,keysize 256,key-method 2,tls-client",
        );
        match &config.login {
            Some((user, pass)) => {
                string_field(&mut out, user.expose_secret());
                string_field(&mut out, token.unwrap_or(pass.expose_secret()));
            }
            None => {
                string_field(&mut out, "");
                string_field(&mut out, "");
            }
        }
        string_field(&mut out, &peer_info(config));
        self.write_text(&out)?;
        self.phase = Phase::KeysSent;
        Ok(())
    }

    /// The server's half of key method 2, once it is all here.
    fn read_server_keys(&mut self) -> Result<bool, VpnError> {
        let Some(len_bytes) = self.text.get(5 + SERVER_RANDOMS..5 + SERVER_RANDOMS + 2) else { return Ok(false) };
        let options =
            usize::from(u16::from_be_bytes([*len_bytes.first().unwrap_or(&0), *len_bytes.get(1).unwrap_or(&0)]));
        if self.text.len() < (5 + SERVER_RANDOMS + 2).saturating_add(options) {
            return Ok(false);
        }
        if self.text.get(..5) != Some(&[0, 0, 0, 0, KEY_METHOD]) {
            return Err(VpnError::Protocol);
        }
        let randoms = self.text.get(5..5 + SERVER_RANDOMS).ok_or(VpnError::Protocol)?;
        self.source.server.copy_from_slice(randoms);
        // Whatever followed the options in that record is padding for a client's fields.
        self.text.clear();
        self.phase = Phase::Ready;
        Ok(true)
    }

    fn material(
        &mut self,
        ekm: bool,
        sid: &[u8; 8],
        remote: &[u8; 8],
    ) -> Result<Zeroizing<[u8; KEY_MATERIAL]>, VpnError> {
        if !ekm {
            return Ok(self.source.material(sid, remote));
        }
        let mut out = Zeroizing::new([0u8; KEY_MATERIAL]);
        self.tls.export_keying_material(out.as_mut_slice(), EXPORTER_LABEL, None).map_err(|_| VpnError::Protocol)?;
        Ok(out)
    }
}

/// The session: who we are, and the key exchanges under way.
pub struct Control {
    sid: [u8; SID_LEN],
    remote: Option<[u8; SID_LEN]>,
    wrap: Wrap,
    tls: Arc<ClientConfig>,
    config: Arc<Config>,
    current: KeyState,
    next: Option<KeyState>,
    token: Option<Zeroizing<String>>,
    /// Decided by the first push; every later key follows it.
    derive: Option<(bool, Cipher)>,
    events: VecDeque<Event>,
    pushed: String,
}

fn next_key_id(id: u8) -> u8 {
    // 0 is only ever the session's first key.
    if id >= 7 { 1 } else { id.saturating_add(1) }
}

impl Control {
    pub fn new(config: Arc<Config>, now: Instant) -> Result<Self, VpnError> {
        let tls = tls_config(&config)?;
        let mut current = KeyState::new(0, &tls, now)?;
        current.queue(OP_HARD_RESET_CLIENT, Vec::new());
        let wrap = Wrap::new(&config.control_key).ok_or(VpnError::Local)?;
        Ok(Self {
            sid: crate::secrets::random_bytes(),
            remote: None,
            wrap,
            tls,
            config,
            current,
            next: None,
            token: None,
            derive: None,
            events: VecDeque::new(),
            pushed: String::new(),
        })
    }

    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    pub fn current_started(&self) -> Instant {
        self.current.started
    }

    fn state(&mut self, key_id: u8) -> Option<&mut KeyState> {
        if self.current.id == key_id {
            return Some(&mut self.current);
        }
        self.next.as_mut().filter(|k| k.id == key_id)
    }

    /// Packets to send now: what is new, what is due again, and owed acknowledgements.
    pub fn outgoing(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let remote = self.remote;
        let mut keys: Vec<&mut KeyState> = Vec::with_capacity(2);
        keys.push(&mut self.current);
        keys.extend(self.next.as_mut());
        let mut built: Vec<([u8; 1 + SID_LEN], Vec<u8>)> = Vec::new();
        for key in keys {
            let key_id = key.id;
            let acks = &mut key.acks;
            for pending in key.pending.iter_mut().take(WINDOW) {
                if pending.due.is_some_and(|due| due > now) {
                    continue;
                }
                let mut body = Vec::with_capacity(pending.payload.len().saturating_add(64));
                ack_array(&mut body, acks, remote);
                body.extend_from_slice(&pending.id.to_be_bytes());
                body.extend_from_slice(&pending.payload);
                pending.due = Some(now + pending.wait);
                pending.wait = pending.wait.saturating_mul(2).min(RESEND_MAX);
                built.push((head_of(self.sid, pending.op, key_id), body));
            }
            while !acks.is_empty() {
                let mut body = Vec::with_capacity(64);
                ack_array(&mut body, acks, remote);
                built.push((head_of(self.sid, OP_ACK, key_id), body));
            }
        }
        for (head, body) in built {
            out.extend(self.wrap.seal(&head, &body));
        }
        out
    }

    /// A control packet from the wire. Anything that does not check out is ignored, as noise.
    pub fn input(&mut self, packet: &[u8], now: Instant) -> Result<(), VpnError> {
        let Some(&first) = packet.first() else { return Ok(()) };
        let (op, key_id) = (first >> 3, first & 7);
        let Some(body) = self.wrap.open(packet) else { return Ok(()) };
        let Some(sid) = packet.get(1..=SID_LEN).and_then(|s| <[u8; SID_LEN]>::try_from(s).ok()) else {
            return Ok(());
        };
        if self.remote.is_some_and(|known| known != sid) {
            return Ok(());
        }
        let Some((acked, rest)) = read_acks(&body, &self.sid) else { return Ok(()) };
        if op == OP_SOFT_RESET && self.state(key_id).is_none() {
            self.begin_rekey(key_id, now)?;
        }
        let sid_known = self.remote.is_some() || op == OP_HARD_RESET_SERVER;
        if !sid_known {
            return Ok(());
        }
        let Some(key) = self.state(key_id) else { return Ok(()) };
        key.take_ack(&acked);
        match op {
            OP_ACK => {}
            OP_HARD_RESET_SERVER | OP_SOFT_RESET | OP_CONTROL => {
                let (id, payload) = rest.split_at_checked(ID_LEN).ok_or(VpnError::Protocol)?;
                let id = u32::from_be_bytes(id.try_into().map_err(|_| VpnError::Protocol)?);
                let payload = payload.to_vec();
                key.accept(id, payload)?;
                if op == OP_HARD_RESET_SERVER && self.remote.is_none() {
                    self.remote = Some(sid);
                }
            }
            _ => return Ok(()),
        }
        self.advance(key_id)
    }

    /// Everything that can move forward for one key, now that bytes came in or went out.
    fn advance(&mut self, key_id: u8) -> Result<(), VpnError> {
        let config = Arc::clone(&self.config);
        let token = self.token.clone();
        let first = self.current.id == key_id && self.derive.is_none();
        let Some(key) = self.state(key_id) else { return Ok(()) };
        if key.phase == Phase::Reset && key.next_recv > 0 {
            key.phase = Phase::Handshake;
        }
        if key.phase == Phase::Handshake {
            key.pump_tls()?;
            if !key.tls.is_handshaking() {
                key.send_keys(&config, token.as_ref().map(|t| t.as_str()))?;
            }
        }
        key.pump_tls()?;
        if key.phase == Phase::KeysSent && key.read_server_keys()? {
            if first {
                self.events.push_back(Event::Ready);
            } else {
                self.events.push_back(Event::Rekeyed(key_id));
            }
        }
        if self.state(key_id).is_some_and(|k| k.phase == Phase::Ready) {
            self.read_messages(key_id);
        }
        Ok(())
    }

    fn read_messages(&mut self, key_id: u8) {
        let Some(key) = self.state(key_id) else { return };
        let mut messages = Vec::new();
        while let Some(end) = key.text.iter().position(|b| *b == 0) {
            let rest = key.text.split_off(end.saturating_add(1));
            let message = std::mem::replace(&mut key.text, rest);
            messages.push(message);
        }
        for message in messages {
            let text = String::from_utf8_lossy(message.strip_suffix(&[0]).unwrap_or(&message));
            if let Some(reply) = text.strip_prefix("PUSH_REPLY") {
                self.pushed.push_str(reply);
                let (rest, more) = match self.pushed.rsplit_once(",push-continuation ") {
                    Some((rest, more)) => (rest.to_owned(), more == "2"),
                    None => (self.pushed.clone(), false),
                };
                self.pushed = rest;
                if !more {
                    self.events.push_back(Event::Pushed(std::mem::take(&mut self.pushed)));
                }
            } else if text.starts_with("AUTH_FAILED") {
                self.events.push_back(Event::AuthFailed);
            } else if text.starts_with("RESTART") || text.starts_with("HALT") {
                self.events.push_back(Event::Restart);
            }
        }
    }

    pub fn request_push(&mut self) -> Result<(), VpnError> {
        self.current.write_text(b"PUSH_REQUEST\0")
    }

    pub fn set_token(&mut self, token: Option<String>) {
        self.token = token.map(Zeroizing::new);
    }

    /// The first key's data keys, once the push has said how to derive them.
    pub fn first_keys(&mut self, ekm: bool, cipher: Cipher) -> Result<DataKey, VpnError> {
        self.derive = Some((ekm, cipher));
        let remote = self.remote.ok_or(VpnError::Protocol)?;
        let sid = self.sid;
        let id = self.current.id;
        let material = self.current.material(ekm, &sid, &remote)?;
        DataKey::new(id, material.as_slice(), cipher).ok_or(VpnError::Protocol)
    }

    fn begin_rekey(&mut self, key_id: u8, now: Instant) -> Result<(), VpnError> {
        let mut key = KeyState::new(key_id, &self.tls, now)?;
        key.queue(OP_SOFT_RESET, Vec::new());
        self.next = Some(key);
        Ok(())
    }

    /// Start a new key from this side, as OpenVPN does at `reneg-sec`.
    pub fn rekey(&mut self, now: Instant) -> Result<(), VpnError> {
        if self.next.is_some() {
            return Ok(());
        }
        self.begin_rekey(next_key_id(self.current.id), now)
    }

    /// A finished rekey becomes the current key; its data keys come back.
    pub fn finish_rekey(&mut self, key_id: u8) -> Result<DataKey, VpnError> {
        let (ekm, cipher) = self.derive.ok_or(VpnError::Protocol)?;
        let remote = self.remote.ok_or(VpnError::Protocol)?;
        let sid = self.sid;
        let mut key = self.next.take().filter(|k| k.id == key_id).ok_or(VpnError::Protocol)?;
        let material = key.material(ekm, &sid, &remote)?;
        self.current = key;
        DataKey::new(key_id, material.as_slice(), cipher).ok_or(VpnError::Protocol)
    }

    /// True when a key exchange has run longer than it may.
    pub fn stuck(&self, now: Instant, limit: Duration) -> bool {
        self.next.as_ref().is_some_and(|k| now.saturating_duration_since(k.started) > limit)
    }
}

fn head_of(sid: [u8; SID_LEN], op: u8, key_id: u8) -> [u8; 1 + SID_LEN] {
    let mut head = [0u8; 1 + SID_LEN];
    let (first, rest) = head.split_at_mut(1);
    if let Some(byte) = first.first_mut() {
        *byte = op << 3 | key_id;
    }
    rest.copy_from_slice(&sid);
    head
}

/// The acknowledgement array: count, ids, then the session id they answer.
fn ack_array(out: &mut Vec<u8>, acks: &mut Vec<u32>, remote: Option<[u8; SID_LEN]>) {
    let Some(remote) = remote else {
        // Nothing can be acknowledged before the far side has a name.
        acks.clear();
        out.push(0);
        return;
    };
    let count = acks.len().min(MAX_ACKS);
    out.push(u8::try_from(count).unwrap_or(0));
    for id in acks.drain(..count) {
        out.extend_from_slice(&id.to_be_bytes());
    }
    if count > 0 {
        out.extend_from_slice(&remote);
    }
}

/// The ids in an acknowledgement array and what follows it. `None` when it does not answer us.
fn read_acks<'a>(body: &'a [u8], sid: &[u8; SID_LEN]) -> Option<(Vec<u32>, &'a [u8])> {
    let (&count, mut rest) = body.split_first()?;
    let mut acked = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let (id, tail) = rest.split_at_checked(ID_LEN)?;
        acked.push(u32::from_be_bytes(id.try_into().ok()?));
        rest = tail;
    }
    if count > 0 {
        let (echoed, tail) = rest.split_at_checked(SID_LEN)?;
        if echoed != sid {
            return None;
        }
        rest = tail;
    }
    Some((acked, rest))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn key() -> Zeroizing<Vec<u8>> {
        Zeroizing::new((0..=255u8).collect())
    }

    /// The other end's view of a key: tls-crypt keys are used the other way round.
    fn crypt_pair() -> (Wrap, Wrap) {
        let client = Wrap::new(&ControlKey::Crypt { key: key() }).unwrap();
        let mut swapped = Vec::new();
        swapped.extend_from_slice(&key()[128..]);
        swapped.extend_from_slice(&key()[..128]);
        let server = Wrap::new(&ControlKey::Crypt { key: Zeroizing::new(swapped) }).unwrap();
        (client, server)
    }

    #[test]
    fn tls_crypt_round_trips_and_rejects_changes() {
        let (mut client, server) = crypt_pair();
        let head = [OP_CONTROL << 3, 1, 2, 3, 4, 5, 6, 7, 8];
        let packet = client.seal(&head, b"secret body").unwrap();
        assert!(!packet.windows(6).any(|w| w == b"secret"), "the body is encrypted");
        assert_eq!(server.open(&packet).unwrap(), b"secret body");
        for at in [0, 12, 30, packet.len() - 1] {
            let mut bad = packet.clone();
            bad[at] ^= 1;
            assert!(server.open(&bad).is_none(), "byte {at}");
        }
        assert!(server.open(&packet[..20]).is_none());
    }

    #[test]
    fn tls_auth_round_trips_each_direction() {
        for (ours, theirs) in [
            (Direction::Both, Direction::Both),
            (Direction::Inverse, Direction::Normal),
            (Direction::Normal, Direction::Inverse),
        ] {
            for digest in [Digest::Sha1, Digest::Sha256, Digest::Sha384, Digest::Sha512] {
                let mut client = Wrap::new(&ControlKey::Auth { key: key(), direction: ours, digest }).unwrap();
                let server = Wrap::new(&ControlKey::Auth { key: key(), direction: theirs, digest }).unwrap();
                let packet = client.seal(&[OP_CONTROL << 3, 1, 2, 3, 4, 5, 6, 7, 8], b"body").unwrap();
                assert_eq!(server.open(&packet).unwrap(), b"body");
                let mut bad = packet;
                *bad.last_mut().unwrap() ^= 1;
                assert!(server.open(&bad).is_none());
            }
        }
    }

    /// AES-256-CTR, NIST SP 800-38A F.5.5, first block.
    #[test]
    fn counter_mode_matches_the_standard() {
        let key = crate::hex::decode("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4").unwrap();
        let iv = crate::hex::decode("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff").unwrap();
        let mut data = crate::hex::decode("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51").unwrap();
        ctr(&ctr_key(&key).unwrap(), &iv, &mut data).unwrap();
        assert_eq!(crate::hex::encode(&data), "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c5");
    }

    #[test]
    fn acks_name_who_they_answer() {
        let sid = [1u8; 8];
        let mut acks = vec![3, 4];
        let mut body = Vec::new();
        ack_array(&mut body, &mut acks, Some(sid));
        assert!(acks.is_empty());
        body.extend_from_slice(b"rest");
        let (ids, rest) = read_acks(&body, &sid).unwrap();
        assert_eq!((ids, rest), (vec![3, 4], &b"rest"[..]));
        assert!(read_acks(&body, &[2u8; 8]).is_none(), "another session's");
        assert!(read_acks(&[5, 0, 0], &sid).is_none(), "cut short");
    }

    #[test]
    fn key_ids_skip_zero() {
        assert_eq!(next_key_id(0), 1);
        assert_eq!(next_key_id(6), 7);
        assert_eq!(next_key_id(7), 1);
    }
}
