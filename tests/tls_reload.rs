//! A renewed certificate is served without a restart (the timer path; SIGHUP runs the same
//! reload), and a bad pair leaves the old one in use.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use predatarr::listener::SniffAcceptor;
use predatarr::testutil::tempdir;
use predatarr::tls;
use tokio::net::{TcpListener, TcpStream};

fn write_pair(dir: &Path, host: &str) -> Vec<u8> {
    let (cert, key) = tls::generate(&[host.to_owned()]).unwrap();
    // Replaced by rename, like a renewal tool does, so a reader never sees half a file.
    for (name, text) in [("key.pem", &key), ("cert.pem", &cert)] {
        let tmp = dir.join(format!("{name}.new"));
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(&tmp, dir.join(name)).unwrap();
    }
    rustls_pemfile_der(&cert)
}

/// The first certificate's DER of a PEM, read without another crate.
fn rustls_pemfile_der(pem: &str) -> Vec<u8> {
    let body: String = pem
        .lines()
        .skip_while(|l| !l.starts_with("-----BEGIN CERTIFICATE"))
        .skip(1)
        .take_while(|l| !l.starts_with("-----END"))
        .collect();
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(body).unwrap()
}

async fn served_cert(addr: std::net::SocketAddr) -> Vec<u8> {
    let connector = tokio_rustls::TlsConnector::from(tls::loopback_probe_config());
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let stream = TcpStream::connect(addr).await.unwrap();
    let conn = connector.connect(name, stream).await.unwrap();
    conn.get_ref().1.peer_certificates().unwrap()[0].as_ref().to_vec()
}

#[tokio::test]
async fn a_replaced_certificate_is_served_and_a_bad_one_is_not() {
    tls::install_provider();
    let dir = tempdir().unwrap();
    let first = write_pair(dir.path(), "first.test");
    let config = tls::load(&dir.path().join("cert.pem"), &dir.path().join("key.pem")).await.unwrap();
    let acceptor = Arc::new(SniffAcceptor::new(config, None));
    tls::watch(acceptor.handle(), dir.path().join("cert.pem"), dir.path().join("key.pem"), Duration::from_millis(100));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let a = acceptor.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let a = a.clone();
            tokio::spawn(async move {
                if let Ok(conn) = a.accept(stream).await {
                    // Hold it open until the client is done.
                    let _conn = conn;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            });
        }
    });

    assert_eq!(served_cert(addr).await, first);

    // Renewal: a new pair appears; new connections get it within a few checks.
    let second = write_pair(dir.path(), "second.test");
    assert_ne!(first, second);
    let mut got = Vec::new();
    for _ in 0..300 {
        got = served_cert(addr).await;
        if got == second {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(got, second, "the renewed certificate is served");

    // A pair that is not a pair (the certificate of one key, the key of another) changes nothing.
    let third = tls::generate(&["third.test".to_owned()]).unwrap();
    std::fs::write(dir.path().join("cert.pem"), &third.0).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(served_cert(addr).await, second, "a mismatched pair keeps the certificate in use");
    // Fixing it (the matching key) loads it.
    std::fs::write(dir.path().join("key.pem"), &third.1).unwrap();
    let want = rustls_pemfile_der(&third.0);
    let mut got = Vec::new();
    for _ in 0..300 {
        got = served_cert(addr).await;
        if got == want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(got, want);
}
