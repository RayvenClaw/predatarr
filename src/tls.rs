//! In-process https (SPEC §7.4, §8): the session cookie is `Secure`, so browsers on other machines
//! need TLS. Certificates come from files; `generate` makes a self-signed pair for `gen-cert`, and
//! `ensure_generated` keeps a small local CA plus a server certificate for `TlsMode::Auto`.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::hash::Sha256;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

use crate::date;
use crate::x509::{self, Certificate, Host, Key, Params, Role, canonical};

pub const MAX_HOSTS: usize = 16;
const MAX_HOST_LEN: usize = 253;

/// A device installs the CA once, so it lasts; the server certificate below it is replaced freely.
const CA_DAYS: i64 = 7305;
/// Apple's clients refuse a server certificate valid for more than 825 days, even under a CA the
/// device trusts.
const SERVER_DAYS: i64 = 800;
/// A server certificate is replaced at a start this close to its end. A running server is restarted
/// by upgrades far more often than that.
const RENEW_DAYS: i64 = 60;
const DAY_SECS: i64 = 86_400;
/// A self-signed certificate is for clients told to trust it, so its dates play no part: 1975 to 4096.
const SELF_SIGNED_FROM: i64 = 157_766_400;
const SELF_SIGNED_UNTIL: i64 = 67_090_118_400;

/// Install the `aws-lc-rs` crypto provider process-wide. Idempotent.
pub fn install_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn parsed_hosts(hosts: &[String]) -> Result<Vec<Host>, String> {
    if hosts.is_empty() || hosts.len() > MAX_HOSTS {
        return Err(format!("give 1–{MAX_HOSTS} host names or IP addresses"));
    }
    let mut names = Vec::with_capacity(hosts.len());
    for host in hosts {
        if host.is_empty() || host.len() > MAX_HOST_LEN || !host.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("host names must be 1–253 printable ASCII characters".into());
        }
        names.push(host.parse::<IpAddr>().map_or_else(|_| Host::Dns(host.clone()), Host::Ip));
    }
    Ok(names)
}

/// A self-signed certificate (PEM) and its private key (PEM) valid for `hosts`
/// (DNS names or IP addresses). The first host becomes the common name.
pub fn generate(hosts: &[String]) -> Result<(String, String), String> {
    let names = parsed_hosts(hosts)?;
    let key = Key::generate()?;
    let params = Params {
        common_name: &hosts[0],
        hosts: &names,
        not_before: SELF_SIGNED_FROM,
        not_after: SELF_SIGNED_UNTIL,
        role: Role::SelfSigned,
    };
    Ok((x509::pem("CERTIFICATE", &x509::issue(&params, &key)?), key.pem()))
}

/// A new CA for `hosts`: certificate and private key, PEM. Named apart from any earlier one, because
/// a device tells two CAs of the same name apart badly.
///
/// Its key sits on the server, and a device that trusts it trusts what it signs, so it may sign for
/// these hosts and nothing else: a stolen key cannot impersonate a bank.
fn new_ca(hosts: &[String]) -> Result<(String, String), String> {
    let now = date::now();
    let permitted = parsed_hosts(hosts)?;
    let tag = crate::hex::encode(crate::secrets::random_bytes::<4>());
    let key = Key::generate()?;
    let params = Params {
        common_name: &format!("predatarr local CA {tag}"),
        hosts: &[],
        not_before: now - DAY_SECS,
        not_after: now + CA_DAYS * DAY_SECS,
        role: Role::Ca { permitted: &permitted },
    };
    Ok((x509::pem("CERTIFICATE", &x509::issue(&params, &key)?), key.pem()))
}

/// A certificate for `hosts` and `key`, signed by the CA, PEM.
fn new_server_cert(hosts: &[String], ca_pem: &str, ca_key_pem: &str, key: &Key) -> Result<String, String> {
    let now = date::now();
    let names = parsed_hosts(hosts)?;
    let ca_der = x509::der_of_pem(ca_pem).ok_or("ca.pem cannot be read")?;
    let issuer = Certificate::parse(&ca_der).ok_or("ca.pem cannot be read")?;
    let issuer_key = Key::from_pem(ca_key_pem).ok_or("ca-key.pem cannot be read")?;
    let params = Params {
        common_name: &hosts[0],
        hosts: &names,
        not_before: now - DAY_SECS,
        not_after: now + SERVER_DAYS * DAY_SECS,
        role: Role::Server { issuer: &issuer, issuer_key: &issuer_key },
    };
    Ok(x509::pem("CERTIFICATE", &x509::issue(&params, key)?))
}

/// `read` applied to a certificate. None when it cannot be parsed or `read` finds nothing.
fn inspect<R>(pem: &str, read: impl FnOnce(&Certificate<'_>) -> Option<R>) -> Option<R> {
    let der = x509::der_of_pem(pem)?;
    read(&Certificate::parse(&der)?)
}

/// Whether this CA can still sign what `hosts` needs: every host is in its constraints, and it
/// outlives a server certificate issued today.
fn ca_serves(pem: &str, hosts: &[String]) -> Result<bool, String> {
    inspect(pem, |ca| {
        let allowed = ca.permitted()?;
        let covered = hosts.iter().all(|host| allowed.contains(&canonical(host)));
        Some(covered && ca.not_after - date::now() > SERVER_DAYS * DAY_SECS)
    })
    .ok_or_else(|| "ca.pem cannot be read; remove it and ca-key.pem to generate a new CA".to_owned())
}

/// Whether a server certificate names exactly `hosts` and has time left. Unreadable means no: it
/// gets replaced.
fn server_cert_serves(pem: &str, hosts: &[String]) -> bool {
    inspect(pem, |cert| {
        let mut held = cert.hosts()?;
        let mut wanted: Vec<_> = hosts.iter().map(|host| canonical(host)).collect();
        held.sort();
        wanted.sort();
        Some(held == wanted && cert.not_after - date::now() > RENEW_DAYS * DAY_SECS)
    })
    .unwrap_or(false)
}

fn only_one_of(dir: &Path, a: &str, b: &str) -> std::io::Error {
    std::io::Error::other(format!("{} holds only one of {a} and {b}; remove it to generate a new pair", dir.display()))
}

/// Replaces `path` whole: a crash leaves the old file or the new one, never half of one.
fn replace(path: &Path, mode: u32, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// The certificates for `TlsMode::Auto`, in `dir`: `ca.pem`/`ca-key.pem`, a local CA a device can
/// install to trust this server, and `cert.pem`/`key.pem`, the server's own, signed by it. Keys are
/// mode 0600. Returns the server pair's paths.
///
/// All of it is reused across starts, so browsers keep an exception they accepted and devices stay
/// valid. The server certificate is replaced when its hosts change or it nears its end, on the same
/// key. The CA is
/// replaced only when it cannot sign for a host, which means installing it on devices again. A pair
/// from before the CA existed is replaced too: nothing could trust it for this address. A half-present
/// pair is an error rather than being silently replaced.
pub fn ensure_generated(dir: &Path, hosts: &[String]) -> std::io::Result<(PathBuf, PathBuf)> {
    use std::os::unix::fs::DirBuilderExt;
    let (cert_path, key_path) = (dir.join("cert.pem"), dir.join("key.pem"));
    let (ca_path, ca_key_path) = (dir.join("ca.pem"), dir.join("ca-key.pem"));
    if cert_path.exists() != key_path.exists() {
        return Err(only_one_of(dir, "cert.pem", "key.pem"));
    }
    if ca_path.exists() != ca_key_path.exists() {
        return Err(only_one_of(dir, "ca.pem", "ca-key.pem"));
    }
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;

    let kept = if ca_path.exists() {
        let pem = std::fs::read_to_string(&ca_path)?;
        ca_serves(&pem, hosts).map_err(std::io::Error::other)?.then_some(pem)
    } else {
        None
    };
    let (ca, reissue) = match kept {
        Some(pem) => (pem, false),
        None => {
            let (pem, key) = new_ca(hosts).map_err(std::io::Error::other)?;
            replace(&ca_key_path, 0o600, &key)?;
            replace(&ca_path, 0o644, &pem)?;
            tracing::warn!("created a new local CA; a device that should trust this server must install it");
            (pem, true)
        }
    };
    if reissue || !std::fs::read_to_string(&cert_path).is_ok_and(|pem| server_cert_serves(&pem, hosts)) {
        let ca_key = std::fs::read_to_string(&ca_key_path)?;
        // The key outlives its certificates: a client that pins it keeps working through any of this.
        let kept = std::fs::read_to_string(&key_path).ok().and_then(|pem| Key::from_pem(&pem));
        let key = match kept {
            Some(key) => key,
            None => {
                let key = Key::generate().map_err(std::io::Error::other)?;
                replace(&key_path, 0o600, &key.pem())?;
                key
            }
        };
        let cert = new_server_cert(hosts, &ca, &ca_key, &key).map_err(std::io::Error::other)?;
        replace(&cert_path, 0o644, &cert)?;
    }
    Ok((cert_path, key_path))
}

/// The local CA under `<dir>` as DER, the form every device's certificate installer takes.
pub fn ca_der(dir: &Path) -> std::io::Result<Vec<u8>> {
    let pem = std::fs::read(dir.join("ca.pem"))?;
    let cert = CertificateDer::from_pem_slice(&pem).map_err(std::io::Error::other)?;
    Ok(cert.to_vec())
}

/// SHA-256 of a certificate, as certificate viewers show it (`AB:CD:…`).
pub fn fingerprint(der: &[u8]) -> String {
    let hex = crate::hex::encode(Sha256::digest(der)).to_uppercase();
    hex.as_bytes().chunks(2).map(|pair| String::from_utf8_lossy(pair)).collect::<Vec<_>>().join(":")
}

/// Load and validate the certificate chain and key for the listener.
pub async fn load(cert: &Path, key: &Path) -> std::io::Result<Arc<rustls::ServerConfig>> {
    let (cert, key) = (tokio::fs::read(cert).await?, tokio::fs::read(key).await?);
    from_pem(&cert, &key)
}

/// The listener's TLS settings for a PEM certificate chain and key: the TLS versions rustls calls
/// safe, HTTP/2 offered first.
pub fn from_pem(cert: &[u8], key: &[u8]) -> std::io::Result<Arc<rustls::ServerConfig>> {
    let chain = CertificateDer::pem_slice_iter(cert).collect::<Result<Vec<_>, _>>().map_err(std::io::Error::other)?;
    let key = PrivateKeyDer::from_pem_slice(key).map_err(std::io::Error::other)?;
    let mut config =
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(std::io::Error::other)?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(std::io::Error::other)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Client config for the container HEALTHCHECK, which probes the server's own loopback listener.
/// It accepts any certificate: nothing leaves the host, and the probe sends no secrets.
pub fn loopback_probe_config() -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(AcceptAny(provider.signature_verification_algorithms.supported_schemes()));
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs supports the default protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Arc::new(config)
}

#[derive(Debug)]
struct AcceptAny(Vec<SignatureScheme>);

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.clone()
    }
}

/// When the certificate served ends (`PREDATARR_TLS_CERT_FILE`, or the generated one), Unix seconds;
/// 0 while there is none or it cannot be read. Set by [`watch`].
static SERVED_CERT_NOT_AFTER: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// The served certificate counts as expiring this many days before its end.
pub const EXPIRY_WARN_DAYS: i64 = 14;
/// Certificate files larger than this are not read for their end date.
const MAX_CERT_FILE: u64 = 1024 * 1024;

/// The end of the first certificate in a PEM text.
pub fn not_after_of(pem: &str) -> Option<i64> {
    let der = x509::der_of_pem(pem)?;
    Certificate::parse(&der).map(|c| c.not_after)
}

/// Note the end of the certificate in `path`, the one now served.
fn note_cert(path: &Path) {
    let read = std::fs::metadata(path)
        .ok()
        .filter(|m| m.len() <= MAX_CERT_FILE)
        .and_then(|_| std::fs::read_to_string(path).ok())
        .and_then(|pem| not_after_of(&pem));
    SERVED_CERT_NOT_AFTER.store(read.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
}

/// The end of the certificate in use, if one is served and could be read.
pub fn served_cert_not_after() -> Option<i64> {
    Some(SERVED_CERT_NOT_AFTER.load(std::sync::atomic::Ordering::Relaxed)).filter(|&t| t > 0)
}

/// `expired`, or `expiring` within [`EXPIRY_WARN_DAYS`]; `None` while it has longer.
pub fn expiry_state(not_after: i64, now: i64) -> Option<&'static str> {
    if not_after <= now {
        Some("expired")
    } else if not_after - now <= EXPIRY_WARN_DAYS * DAY_SECS {
        Some("expiring")
    } else {
        None
    }
}

/// Tell the channels once a day while the served certificate is near its end or past it.
fn tell_expiry(told_at: &mut i64) {
    let now = date::now();
    match served_cert_not_after().and_then(|t| expiry_state(t, now).map(|s| (t, s))) {
        Some((not_after, state)) if now - *told_at >= DAY_SECS => {
            *told_at = now;
            tracing::warn!(state, days_left = (not_after - now) / DAY_SECS, "the TLS certificate needs renewing");
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::CertificateExpiring).detail(state));
        }
        Some(_) => {}
        None => *told_at = 0,
    }
}

/// How often [`watch`] looks at the certificate files.
pub const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// What changes when a certificate or key file is replaced: modification time and size of both.
fn stamp(cert: &Path, key: &Path) -> [Option<(std::time::SystemTime, u64)>; 2] {
    let one = |p: &Path| std::fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    [one(cert), one(key)]
}

/// Serve a renewed certificate without a restart. Every `every`, and on SIGHUP, the certificate and
/// key files are compared with how they were last read; when either changed, both are loaded and, if
/// they make a valid pair, new connections use them. A pair that does not load (half-written, a
/// certificate that does not match its key) is logged and the old certificate stays in use: the
/// next change, or SIGHUP, tries again. Connections already open are not interrupted.
pub fn watch(handle: crate::listener::TlsHandle, cert: PathBuf, key: PathBuf, every: std::time::Duration) {
    tokio::spawn(async move {
        let mut hangup = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::warn!(error = %e, "SIGHUP cannot be watched; the certificate is still checked on a timer");
                None
            }
        };
        let mut seen = stamp(&cert, &key);
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        // Its end date is checked too: a renewal that never came must not go unnoticed.
        note_cert(&cert);
        let mut told_at = 0;
        loop {
            tell_expiry(&mut told_at);
            let signalled = tokio::select! {
                _ = tick.tick() => false,
                Some(()) = async {
                    match hangup.as_mut() {
                        Some(h) => h.recv().await,
                        None => std::future::pending().await,
                    }
                } => true,
            };
            let now = stamp(&cert, &key);
            if !signalled && now == seen {
                continue;
            }
            seen = now;
            match load(&cert, &key).await {
                Ok(config) => {
                    handle.replace(config);
                    note_cert(&cert);
                    tracing::info!(signalled, "loaded a renewed TLS certificate");
                }
                Err(e) => {
                    tracing::warn!(error = %e, "the TLS certificate files cannot be loaded; keeping the one in use");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_a_loadable_pair() {
        let (cert, key) = generate(&["192.168.1.2".into(), "predatarr.lan".into()]).unwrap();
        assert!(cert.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(key.starts_with("-----BEGIN PRIVATE KEY-----"));
    }

    /// Traffic recorded today must not open to a quantum computer later: both ends prefer the hybrid
    /// of X25519 and ML-KEM.
    #[test]
    fn a_handshake_agrees_on_a_post_quantum_key_exchange() {
        let (cert, key) = generate(&["localhost".into()]).unwrap();
        let mut server = rustls::ServerConnection::new(from_pem(cert.as_bytes(), key.as_bytes()).unwrap()).unwrap();
        let name = ServerName::try_from("localhost").unwrap();
        let mut client = rustls::ClientConnection::new(loopback_probe_config(), name).unwrap();
        for _ in 0..10 {
            let mut wire = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut wire).unwrap();
            }
            let mut sent = &wire[..];
            while !sent.is_empty() {
                server.read_tls(&mut sent).unwrap();
                server.process_new_packets().unwrap();
            }
            let mut wire = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut wire).unwrap();
            }
            let mut sent = &wire[..];
            while !sent.is_empty() {
                client.read_tls(&mut sent).unwrap();
                client.process_new_packets().unwrap();
            }
        }
        assert!(!client.is_handshaking() && !server.is_handshaking());
        let group = client.negotiated_key_exchange_group().unwrap().name();
        assert_eq!(group, rustls::NamedGroup::X25519MLKEM768);
    }

    fn hosts(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    fn der(pem: &str) -> CertificateDer<'static> {
        CertificateDer::from_pem_slice(pem.as_bytes()).unwrap()
    }

    /// Verifies as a TLS client that trusts only `ca` does, name constraints included.
    fn verify(ca: &str, cert: &str, name: &str) -> Result<(), rustls::Error> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(der(ca)).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let verifier =
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider).build().unwrap();
        let name = ServerName::try_from(name.to_owned()).unwrap();
        verifier.verify_server_cert(&der(cert), &[], &name, &[], UnixTime::now()).map(|_| ())
    }

    fn read(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn generated_files_are_private_and_reused() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::testutil::tempdir().unwrap();
        let dir = tmp.path().join("tls");
        let hosts = hosts(&["localhost"]);
        let (cert, key) = ensure_generated(&dir, &hosts).unwrap();
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
        let ca_key = std::fs::metadata(dir.join("ca-key.pem")).unwrap();
        assert_eq!(ca_key.permissions().mode() & 0o777, 0o600);
        let (first, ca) = (std::fs::read(&cert).unwrap(), read(&dir, "ca.pem"));
        ensure_generated(&dir, &hosts).unwrap();
        assert_eq!(std::fs::read(&cert).unwrap(), first, "an existing pair must be kept");
        assert_eq!(read(&dir, "ca.pem"), ca, "and the CA devices installed");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4, "no temporary file stays behind");
        std::fs::remove_file(&key).unwrap();
        assert!(ensure_generated(&dir, &hosts).is_err(), "a half pair must not be replaced");
    }

    #[test]
    fn a_half_ca_is_not_replaced_either() {
        let tmp = crate::testutil::tempdir().unwrap();
        let hosts = hosts(&["localhost"]);
        ensure_generated(tmp.path(), &hosts).unwrap();
        std::fs::remove_file(tmp.path().join("ca-key.pem")).unwrap();
        assert!(ensure_generated(tmp.path(), &hosts).is_err());
    }

    #[test]
    fn a_device_that_trusts_the_ca_trusts_the_server_at_every_host() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost", "192.0.2.10", "::1"])).unwrap();
        let (ca, cert) = (read(tmp.path(), "ca.pem"), read(tmp.path(), "cert.pem"));
        for name in ["localhost", "192.0.2.10", "::1"] {
            verify(&ca, &cert, name).unwrap();
        }
        assert!(verify(&ca, &cert, "192.0.2.11").is_err());
    }

    #[test]
    fn the_ca_cannot_vouch_for_any_other_host() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["predatarr.lan", "192.0.2.10"])).unwrap();
        let (ca, ca_key) = (read(tmp.path(), "ca.pem"), read(tmp.path(), "ca-key.pem"));
        for name in ["bank.example", "192.0.2.1"] {
            // What an attacker holding the CA's key would sign.
            let forged = new_server_cert(&hosts(&[name]), &ca, &ca_key, &Key::generate().unwrap()).unwrap();
            assert!(verify(&ca, &forged, name).is_err(), "{name}");
        }
    }

    #[test]
    fn certificates_are_shaped_for_phones() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost"])).unwrap();
        let ca = read(tmp.path(), "ca.pem");
        assert_eq!(inspect(&ca, |c| Some(c.is_ca())), Some(true), "Android installs nothing else as a CA");
        inspect(&read(tmp.path(), "cert.pem"), |cert| {
            assert!(!cert.is_ca());
            assert!(cert.server_auth());
            assert!(cert.not_after - cert.not_before <= 825 * DAY_SECS);
            Some(())
        })
        .unwrap();
    }

    #[test]
    fn a_new_host_replaces_what_cannot_serve_it() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost", "a.lan"])).unwrap();
        let (ca, cert) = (read(tmp.path(), "ca.pem"), read(tmp.path(), "cert.pem"));

        // Fewer hosts: the CA still covers them, so devices keep it; only the certificate changes.
        ensure_generated(tmp.path(), &hosts(&["localhost"])).unwrap();
        assert_eq!(read(tmp.path(), "ca.pem"), ca);
        let fewer = read(tmp.path(), "cert.pem");
        assert_ne!(fewer, cert);
        assert!(verify(&ca, &fewer, "a.lan").is_err());

        // A host the CA was never allowed: it has to change too.
        ensure_generated(tmp.path(), &hosts(&["localhost", "b.lan"])).unwrap();
        let (new_ca, new_cert) = (read(tmp.path(), "ca.pem"), read(tmp.path(), "cert.pem"));
        assert_ne!(new_ca, ca);
        verify(&new_ca, &new_cert, "b.lan").unwrap();
    }

    #[test]
    fn a_pair_from_before_the_ca_is_replaced() {
        let tmp = crate::testutil::tempdir().unwrap();
        let (cert, key) = generate(&hosts(&["localhost"])).unwrap();
        std::fs::write(tmp.path().join("cert.pem"), &cert).unwrap();
        std::fs::write(tmp.path().join("key.pem"), &key).unwrap();
        let hosts = hosts(&["localhost", "192.0.2.10"]);
        ensure_generated(tmp.path(), &hosts).unwrap();
        verify(&read(tmp.path(), "ca.pem"), &read(tmp.path(), "cert.pem"), "192.0.2.10").unwrap();
        assert_eq!(read(tmp.path(), "key.pem"), key, "a client pinned to the old key must keep working");
    }

    #[test]
    fn a_new_certificate_keeps_the_key() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost"])).unwrap();
        let key = read(tmp.path(), "key.pem");
        // A new host the CA cannot cover: the CA and the certificate change, the key does not.
        ensure_generated(tmp.path(), &hosts(&["localhost", "a.lan"])).unwrap();
        assert_eq!(read(tmp.path(), "key.pem"), key);
        verify(&read(tmp.path(), "ca.pem"), &read(tmp.path(), "cert.pem"), "a.lan").unwrap();
    }

    #[test]
    fn a_lost_key_is_replaced_with_its_certificate() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost"])).unwrap();
        std::fs::write(tmp.path().join("key.pem"), "not a key").unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost", "a.lan"])).unwrap();
        assert!(Key::from_pem(&read(tmp.path(), "key.pem")).is_some());
    }

    #[test]
    fn a_certificate_near_its_end_is_replaced() {
        let tmp = crate::testutil::tempdir().unwrap();
        let hosts = hosts(&["localhost"]);
        ensure_generated(tmp.path(), &hosts).unwrap();
        let names = parsed_hosts(&hosts).unwrap();
        let params = Params {
            common_name: "localhost",
            hosts: &names,
            not_before: 0,
            not_after: date::now() + (RENEW_DAYS - 1) * DAY_SECS,
            role: Role::SelfSigned,
        };
        let old = x509::issue(&params, &Key::generate().unwrap()).unwrap();
        assert!(!server_cert_serves(&x509::pem("CERTIFICATE", &old), &hosts));
        assert!(server_cert_serves(&read(tmp.path(), "cert.pem"), &hosts));
    }

    #[test]
    fn a_certificate_end_is_read_and_warned_about_two_weeks_ahead() {
        let names = parsed_hosts(&hosts(&["localhost"])).unwrap();
        let end = date::now() + 10 * DAY_SECS;
        let params =
            Params { common_name: "localhost", hosts: &names, not_before: 0, not_after: end, role: Role::SelfSigned };
        let pem = x509::pem("CERTIFICATE", &x509::issue(&params, &Key::generate().unwrap()).unwrap());
        assert_eq!(not_after_of(&pem), Some(end));
        assert_eq!(not_after_of("not a certificate"), None);

        let now = 1_000_000;
        assert_eq!(expiry_state(now + 15 * DAY_SECS, now), None);
        assert_eq!(expiry_state(now + 14 * DAY_SECS, now), Some("expiring"));
        assert_eq!(expiry_state(now + 1, now), Some("expiring"));
        assert_eq!(expiry_state(now, now), Some("expired"));

        // The file served is noted; a told warning is not told again within a day.
        let tmp = crate::testutil::tempdir().unwrap();
        let path = tmp.path().join("cert.pem");
        std::fs::write(&path, &pem).unwrap();
        note_cert(&path);
        assert_eq!(served_cert_not_after(), Some(end));
        let mut told = 0;
        tell_expiry(&mut told);
        assert!(told > 0);
        let first = told;
        tell_expiry(&mut told);
        assert_eq!(told, first);
        note_cert(&tmp.path().join("missing.pem"));
        assert_eq!(served_cert_not_after(), None);
        tell_expiry(&mut told);
        assert_eq!(told, 0, "nothing near any more: the next warning goes out at once");
    }

    #[test]
    fn the_ca_goes_out_as_der_with_a_viewers_fingerprint() {
        let tmp = crate::testutil::tempdir().unwrap();
        ensure_generated(tmp.path(), &hosts(&["localhost"])).unwrap();
        let der_form = ca_der(tmp.path()).unwrap();
        assert_eq!(der_form, der(&read(tmp.path(), "ca.pem")).to_vec());
        assert_eq!(fingerprint(b"abc").len(), 32 * 3 - 1);
        assert!(fingerprint(b"abc").starts_with("BA:78:16:BF:"), "the SHA-256 of abc");
    }

    #[test]
    fn a_pem_pair_becomes_listener_settings_or_a_clear_refusal() {
        let (cert, key) = generate(&hosts(&["localhost"])).unwrap();
        let config = from_pem(cert.as_bytes(), key.as_bytes()).unwrap();
        assert_eq!(config.alpn_protocols, [b"h2".to_vec(), b"http/1.1".to_vec()]);
        let (_, other) = generate(&hosts(&["localhost"])).unwrap();
        assert!(from_pem(cert.as_bytes(), other.as_bytes()).is_err(), "a key of another certificate");
        assert!(from_pem(b"not a certificate", key.as_bytes()).is_err());
        assert!(from_pem(cert.as_bytes(), b"not a key").is_err());
    }

    #[test]
    fn a_self_signed_certificate_runs_from_1975_to_4096() {
        assert_eq!(SELF_SIGNED_FROM, date::Date::new(1975, 1, 1).unwrap().at(0, 0, 0));
        assert_eq!(SELF_SIGNED_UNTIL, date::Date::new(4096, 1, 1).unwrap().at(0, 0, 0));
        let (cert, _) = generate(&hosts(&["localhost"])).unwrap();
        assert_eq!(inspect(&cert, |c| Some((c.not_before, c.not_after))), Some((SELF_SIGNED_FROM, SELF_SIGNED_UNTIL)));
    }

    #[test]
    fn rejects_bad_hosts() {
        assert!(generate(&[]).is_err());
        assert!(generate(&["".into()]).is_err());
        assert!(generate(&["has space".into()]).is_err());
        assert!(generate(&vec!["a.lan".to_string(); MAX_HOSTS + 1]).is_err());
        assert!(generate(&["x".repeat(254)]).is_err());
    }
}
