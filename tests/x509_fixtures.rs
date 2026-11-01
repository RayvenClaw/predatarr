//! Certificates from the library predatarr used before `predatarr::x509`, the form older installs hold in
//! its data directory.

use predatarr::x509::{Certificate, der_of_pem};

const HOSTS: [&str; 3] = ["predatarr.lan", "192.0.2.10", "2001:db8::7"];

#[test]
fn an_earlier_ca_still_reads() {
    let der = der_of_pem(include_str!("fixtures/x509/ca-cert.txt")).unwrap();
    let ca = Certificate::parse(&der).unwrap();
    assert!(ca.is_ca());
    assert_eq!(ca.permitted().unwrap(), HOSTS);
    assert_eq!((ca.not_before, ca.not_after), (1_790_000_000, 2_400_000_000));
}

#[test]
fn an_earlier_server_certificate_still_reads() {
    let der = der_of_pem(include_str!("fixtures/x509/server-cert.txt")).unwrap();
    let cert = Certificate::parse(&der).unwrap();
    assert!(!cert.is_ca());
    assert!(cert.server_auth());
    assert_eq!(cert.hosts().unwrap(), HOSTS);
    assert_eq!((cert.not_before, cert.not_after), (1_790_000_000, 2_400_000_000));
}
