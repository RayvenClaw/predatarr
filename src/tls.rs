//! In-process https (SPEC §7.4, §8): the session cookie is `Secure`, so browsers on other machines
//! need TLS. Certificates come from files; `generate` makes a self-signed pair for `gen-cert`.

use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair, SanType};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

pub const MAX_HOSTS: usize = 16;
const MAX_HOST_LEN: usize = 253;

/// Install the `ring` crypto provider process-wide. Idempotent.
pub fn install_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// A self-signed certificate (PEM) and its private key (PEM) valid for `hosts`
/// (DNS names or IP addresses). The first host becomes the common name.
pub fn generate(hosts: &[String]) -> Result<(String, String), String> {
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
    let mut params = CertificateParams::default();
    params.subject_alt_names = sans;
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, hosts[0].clone());
    let key = KeyPair::generate().map_err(|e| e.to_string())?;
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    Ok((cert.pem(), key.serialize_pem()))
}

/// The self-signed pair for `TlsMode::Auto`: `<dir>/cert.pem` and `<dir>/key.pem`, created on first
/// start (key mode 0600) and reused afterwards so browsers keep the exception they accepted.
/// Returns the paths. A half-present pair is an error rather than being silently replaced.
pub fn ensure_generated(dir: &Path, hosts: &[String]) -> std::io::Result<(std::path::PathBuf, std::path::PathBuf)> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let (cert_path, key_path) = (dir.join("cert.pem"), dir.join("key.pem"));
    match (cert_path.exists(), key_path.exists()) {
        (true, true) => return Ok((cert_path, key_path)),
        (false, false) => {}
        _ => {
            return Err(std::io::Error::other(format!(
                "{} holds only one of cert.pem and key.pem; remove it to generate a new pair",
                dir.display()
            )));
        }
    }
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let (cert, key) = generate(hosts).map_err(std::io::Error::other)?;
    let write = |path: &Path, mode: u32, contents: &str| -> std::io::Result<()> {
        std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(path)?.write_all(contents.as_bytes())
    };
    write(&key_path, 0o600, &key)?;
    write(&cert_path, 0o644, &cert)?;
    Ok((cert_path, key_path))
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

    #[test]
    fn generated_pair_is_private_and_reused() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::testutil::tempdir().unwrap();
        let dir = tmp.path().join("tls");
        let hosts = vec!["localhost".to_owned()];
        let (cert, key) = ensure_generated(&dir, &hosts).unwrap();
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
        let first = std::fs::read(&cert).unwrap();
        ensure_generated(&dir, &hosts).unwrap();
        assert_eq!(std::fs::read(&cert).unwrap(), first, "an existing pair must be kept");
        std::fs::remove_file(&key).unwrap();
        assert!(ensure_generated(&dir, &hosts).is_err(), "a half pair must not be replaced");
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
