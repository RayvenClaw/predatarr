//! In-process https (SPEC §7.4, §8): the session cookie is `Secure`, so browsers on other machines
//! need TLS. Certificates come from files; `generate` makes a self-signed pair for `gen-cert`, and
//! `ensure_generated` keeps a small local CA plus a server certificate for `TlsMode::Auto`.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, SanType,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use x509_parser::certificate::X509Certificate;
use x509_parser::extensions::GeneralName;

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

/// Install the `ring` crypto provider process-wide. Idempotent.
pub fn install_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn subject_alt_names(hosts: &[String]) -> Result<Vec<SanType>, String> {
    if hosts.is_empty() || hosts.len() > MAX_HOSTS {
        return Err(format!("give 1–{MAX_HOSTS} host names or IP addresses"));
    }
    let mut sans = Vec::with_capacity(hosts.len());
    for host in hosts {
        if host.is_empty() || host.len() > MAX_HOST_LEN || !host.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("host names must be 1–253 printable ASCII characters".into());
        }
        sans.push(match host.parse::<IpAddr>() {
            Ok(ip) => SanType::IpAddress(ip),
            Err(_) => {
                SanType::DnsName(host.as_str().try_into().map_err(|_| format!("`{host}` is not a valid DNS name"))?)
            }
        });
    }
    Ok(sans)
}

fn common_name(host: &str) -> DistinguishedName {
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, host);
    name
}

/// A self-signed certificate (PEM) and its private key (PEM) valid for `hosts`
/// (DNS names or IP addresses). The first host becomes the common name.
pub fn generate(hosts: &[String]) -> Result<(String, String), String> {
    let mut params = CertificateParams::default();
    params.subject_alt_names = subject_alt_names(hosts)?;
    params.distinguished_name = common_name(&hosts[0]);
    let key = KeyPair::generate().map_err(|e| e.to_string())?;
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    Ok((cert.pem(), key.serialize_pem()))
}

/// What the CA may vouch for. Its key sits on the server, and a device that trusts it trusts what it
/// signs, so it may sign for these hosts and nothing else: a stolen key cannot impersonate a bank.
fn permitted(hosts: &[String]) -> Vec<GeneralSubtree> {
    hosts
        .iter()
        .map(|host| match host.parse::<IpAddr>() {
            Ok(ip) => GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(ip, if ip.is_ipv4() { 32 } else { 128 })),
            Err(_) => GeneralSubtree::DnsName(host.clone()),
        })
        .collect()
}

/// A new CA for `hosts`: certificate and private key, PEM. Named apart from any earlier one, because
/// a device tells two CAs of the same name apart badly.
fn new_ca(hosts: &[String]) -> Result<(String, String), String> {
    let now = OffsetDateTime::now_utc();
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.name_constraints =
        Some(NameConstraints { permitted_subtrees: permitted(hosts), excluded_subtrees: Vec::new() });
    let tag = crate::hex::encode(crate::secrets::random_bytes::<4>());
    params.distinguished_name = common_name(&format!("predatarr local CA {tag}"));
    params.not_before = now - Duration::days(1);
    params.not_after = now + Duration::days(CA_DAYS);
    let key = KeyPair::generate().map_err(|e| e.to_string())?;
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    Ok((cert.pem(), key.serialize_pem()))
}

/// A certificate for `hosts` and `key`, signed by the CA, PEM.
fn new_server_cert(hosts: &[String], ca_pem: &str, ca_key_pem: &str, key: &KeyPair) -> Result<String, String> {
    let now = OffsetDateTime::now_utc();
    let mut params = CertificateParams::default();
    params.subject_alt_names = subject_alt_names(hosts)?;
    params.distinguished_name = common_name(&hosts[0]);
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    params.not_before = now - Duration::days(1);
    params.not_after = now + Duration::days(SERVER_DAYS);
    let ca_key = KeyPair::from_pem(ca_key_pem).map_err(|e| e.to_string())?;
    let issuer = Issuer::from_ca_cert_pem(ca_pem, ca_key).map_err(|e| e.to_string())?;
    let cert = params.signed_by(key, &issuer).map_err(|e| e.to_string())?;
    Ok(cert.pem())
}

/// `read` applied to a certificate. None when it cannot be parsed or `read` finds nothing.
fn inspect<R>(pem: &str, read: impl FnOnce(&X509Certificate<'_>) -> Option<R>) -> Option<R> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(pem.as_bytes()).ok()?;
    read(&pem.parse_x509().ok()?)
}

/// A host in one spelling, for comparing with what a certificate holds.
fn canonical(host: &str) -> String {
    host.parse::<IpAddr>().map_or_else(|_| host.to_owned(), |ip| ip.to_string())
}

/// The host in a certificate's name; a constraint's IP address is followed by its mask.
fn host_of(name: &GeneralName<'_>) -> Option<String> {
    match name {
        GeneralName::DNSName(host) => Some(canonical(host)),
        GeneralName::IPAddress(ip) => {
            let bytes = &ip[..if ip.len() == 8 || ip.len() == 32 { ip.len() / 2 } else { ip.len() }];
            match bytes.len() {
                4 => Some(IpAddr::from(<[u8; 4]>::try_from(bytes).ok()?).to_string()),
                16 => Some(IpAddr::from(<[u8; 16]>::try_from(bytes).ok()?).to_string()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether this CA can still sign what `hosts` needs: every host is in its constraints, and it
/// outlives a server certificate issued today.
fn ca_serves(pem: &str, hosts: &[String]) -> Result<bool, String> {
    inspect(pem, |ca| {
        let permitted = ca.name_constraints().ok().flatten().and_then(|c| c.value.permitted_subtrees.as_ref());
        let allowed: Vec<_> = permitted?.iter().filter_map(|subtree| host_of(&subtree.base)).collect();
        let covered = hosts.iter().all(|host| allowed.contains(&canonical(host)));
        let remaining = ca.validity().not_after.to_datetime() - OffsetDateTime::now_utc();
        Some(covered && remaining > Duration::days(SERVER_DAYS))
    })
    .ok_or_else(|| "ca.pem cannot be read; remove it and ca-key.pem to generate a new CA".to_owned())
}

/// Whether a server certificate names exactly `hosts` and has time left. Unreadable means no: it
/// gets replaced.
fn server_cert_serves(pem: &str, hosts: &[String]) -> bool {
    inspect(pem, |cert| {
        let names = cert.subject_alternative_name().ok().flatten()?;
        let mut held: Vec<_> = names.value.general_names.iter().filter_map(host_of).collect();
        let mut wanted: Vec<_> = hosts.iter().map(|host| canonical(host)).collect();
        held.sort();
        wanted.sort();
        let remaining = cert.validity().not_after.to_datetime() - OffsetDateTime::now_utc();
        Some(held == wanted && remaining > Duration::days(RENEW_DAYS))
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
        let kept = std::fs::read_to_string(&key_path).ok().and_then(|pem| KeyPair::from_pem(&pem).ok());
        let key = match kept {
            Some(key) => key,
            None => {
                let key = KeyPair::generate().map_err(std::io::Error::other)?;
                replace(&key_path, 0o600, &key.serialize_pem())?;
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
pub async fn load(cert: &Path, key: &Path) -> std::io::Result<axum_server::tls_rustls::RustlsConfig> {
    axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await
}

/// Client config for the container HEALTHCHECK, which probes the server's own loopback listener.
/// It accepts any certificate: nothing leaves the host, and the probe sends no secrets.
pub fn loopback_probe_config() -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(AcceptAny(provider.signature_verification_algorithms.supported_schemes()));
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports the default protocol versions")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_a_loadable_pair() {
        let (cert, key) = generate(&["192.168.1.2".into(), "predatarr.lan".into()]).unwrap();
        assert!(cert.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(key.starts_with("-----BEGIN PRIVATE KEY-----"));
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
        let provider = Arc::new(rustls::crypto::ring::default_provider());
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
            let forged = new_server_cert(&hosts(&[name]), &ca, &ca_key, &KeyPair::generate().unwrap()).unwrap();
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
            assert!(cert.extended_key_usage().unwrap().unwrap().value.server_auth);
            let validity = cert.validity();
            assert!(validity.not_after.to_datetime() - validity.not_before.to_datetime() <= Duration::days(825));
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
        assert!(KeyPair::from_pem(&read(tmp.path(), "key.pem")).is_ok());
    }
    #[test]
    fn a_certificate_near_its_end_is_replaced() {
        let tmp = crate::testutil::tempdir().unwrap();
        let hosts = hosts(&["localhost"]);
        ensure_generated(tmp.path(), &hosts).unwrap();
        let mut old = CertificateParams::default();
        old.subject_alt_names = subject_alt_names(&hosts).unwrap();
        old.not_after = OffsetDateTime::now_utc() + Duration::days(RENEW_DAYS - 1);
        let key = KeyPair::generate().unwrap();
        assert!(!server_cert_serves(&old.self_signed(&key).unwrap().pem(), &hosts));
        assert!(!server_cert_serves(&old.self_signed(&key).unwrap().pem(), &hosts));
        assert!(server_cert_serves(&read(tmp.path(), "cert.pem"), &hosts));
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
    fn rejects_bad_hosts() {
        assert!(generate(&[]).is_err());
        assert!(generate(&["".into()]).is_err());
        assert!(generate(&["has space".into()]).is_err());
        assert!(generate(&vec!["a.lan".to_string(); MAX_HOSTS + 1]).is_err());
        assert!(generate(&["x".repeat(254)]).is_err());
    }
}
