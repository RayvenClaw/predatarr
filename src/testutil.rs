//! Test helpers shared by the unit tests and the integration tests in `tests/` (which cannot see
//! the library's `#[cfg(test)]` items).

use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// A new directory (mode 0700) under the system temp dir, removed with its contents on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Fails rather than reuse a path that already exists.
pub fn tempdir() -> io::Result<TempDir> {
    let name = format!("predatarr-test-{}", crate::hex::encode(crate::secrets::random_bytes::<8>()));
    let path = std::env::temp_dir().join(name);
    std::fs::DirBuilder::new().mode(0o700).create(&path)?;
    Ok(TempDir(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn tempdirs_are_private_distinct_and_removed_on_drop() {
        let (a, b) = (tempdir().unwrap(), tempdir().unwrap());
        assert_ne!(a.path(), b.path());
        assert_eq!(std::fs::metadata(a.path()).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::create_dir(a.path().join("sub")).unwrap();
        std::fs::write(a.path().join("sub/file"), "x").unwrap();
        let path = a.path().to_owned();
        drop(a);
        assert!(!path.exists());
        assert!(b.path().is_dir());
    }
}

/// A software authenticator for the passkey tests: it makes a credential and signs like a
/// platform authenticator with user verification, so the server's checks meet real signatures.
pub mod passkey {
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};

    use crate::webauthn::b64;

    /// The little CBOR an authenticator writes.
    pub mod cbor {
        fn head(major: u8, n: u64) -> Vec<u8> {
            let m = major << 5;
            match n {
                0..=23 => vec![m | n as u8],
                24..=0xff => vec![m | 24, n as u8],
                0x100..=0xffff => [vec![m | 25], (n as u16).to_be_bytes().to_vec()].concat(),
                _ => [vec![m | 26], (n as u32).to_be_bytes().to_vec()].concat(),
            }
        }

        pub fn int(n: i64) -> Vec<u8> {
            if n >= 0 { head(0, n as u64) } else { head(1, (-1 - n) as u64) }
        }

        pub fn bytes(b: &[u8]) -> Vec<u8> {
            [head(2, b.len() as u64), b.to_vec()].concat()
        }

        pub fn text(t: &str) -> Vec<u8> {
            [head(3, t.len() as u64), t.as_bytes().to_vec()].concat()
        }

        pub fn map(pairs: u64) -> Vec<u8> {
            head(5, pairs)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Es256,
        Ed25519,
    }

    enum Key {
        Es256(EcdsaKeyPair),
        Ed25519(Ed25519KeyPair),
    }

    /// The answer to `navigator.credentials.create()`.
    pub struct Made {
        pub client_data_json: Vec<u8>,
        pub attestation_object: Vec<u8>,
    }

    /// The answer to `navigator.credentials.get()`.
    pub struct Got {
        pub client_data_json: Vec<u8>,
        pub authenticator_data: Vec<u8>,
        pub signature: Vec<u8>,
    }

    pub struct Authenticator {
        key: Key,
        pub credential_id: Vec<u8>,
        /// The flags it sends: user present and verified unless a test says otherwise.
        pub flags: u8,
        /// The signature counter, raised with every signature; 0 stays 0 (a synced passkey).
        pub counter: u32,
    }

    impl Authenticator {
        #[allow(clippy::expect_used)]
        pub fn new(kind: Kind) -> Self {
            let rng = SystemRandom::new();
            let key = match kind {
                Kind::Es256 => {
                    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).expect("a key");
                    Key::Es256(
                        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, doc.as_ref(), &rng).expect("a key"),
                    )
                }
                Kind::Ed25519 => {
                    let doc = Ed25519KeyPair::generate_pkcs8(&rng).expect("a key");
                    Key::Ed25519(Ed25519KeyPair::from_pkcs8(doc.as_ref()).expect("a key"))
                }
            };
            let mut credential_id = vec![0u8; 32];
            ring::rand::SecureRandom::fill(&rng, &mut credential_id).expect("random bytes");
            Self { key, credential_id, flags: 0x05, counter: 1 }
        }

        fn cose_key(&self) -> Vec<u8> {
            let pair = |k: i64, v: Vec<u8>| [cbor::int(k), v].concat();
            match &self.key {
                Key::Es256(k) => {
                    let point = k.public_key().as_ref();
                    [
                        cbor::map(5),
                        pair(1, cbor::int(2)),
                        pair(3, cbor::int(-7)),
                        pair(-1, cbor::int(1)),
                        pair(-2, cbor::bytes(&point[1..33])),
                        pair(-3, cbor::bytes(&point[33..65])),
                    ]
                    .concat()
                }
                Key::Ed25519(k) => [
                    cbor::map(4),
                    pair(1, cbor::int(1)),
                    pair(3, cbor::int(-8)),
                    pair(-1, cbor::int(6)),
                    pair(-2, cbor::bytes(k.public_key().as_ref())),
                ]
                .concat(),
            }
        }

        fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
            serde_json::json!({ "type": kind, "challenge": b64(challenge), "origin": origin, "crossOrigin": false })
                .to_string()
                .into_bytes()
        }

        fn auth_data(&self, rp_id: &str, flags: u8, attested: bool) -> Vec<u8> {
            let mut out = Sha256::digest(rp_id.as_bytes()).to_vec();
            out.push(flags);
            out.extend_from_slice(&self.counter.to_be_bytes());
            if attested {
                out.extend_from_slice(&[0u8; 16]);
                out.extend_from_slice(&(self.credential_id.len() as u16).to_be_bytes());
                out.extend_from_slice(&self.credential_id);
                out.extend(self.cose_key());
            }
            out
        }

        /// Make the credential for `rp_id`, as asked at `origin` with `challenge`. Attestation `none`.
        pub fn create(&self, challenge: &[u8], origin: &str, rp_id: &str) -> Made {
            let auth = self.auth_data(rp_id, self.flags | 0x40, true);
            let attestation_object = [
                cbor::map(3),
                cbor::text("fmt"),
                cbor::text("none"),
                cbor::text("attStmt"),
                cbor::map(0),
                cbor::text("authData"),
                cbor::bytes(&auth),
            ]
            .concat();
            Made { client_data_json: Self::client_data("webauthn.create", challenge, origin), attestation_object }
        }

        /// Sign `challenge` for `rp_id`, as asked at `origin`.
        #[allow(clippy::expect_used)]
        pub fn get(&mut self, challenge: &[u8], origin: &str, rp_id: &str) -> Got {
            if self.counter > 0 {
                self.counter += 1;
            }
            let client_data_json = Self::client_data("webauthn.get", challenge, origin);
            let authenticator_data = self.auth_data(rp_id, self.flags, false);
            let signed = [authenticator_data.clone(), Sha256::digest(&client_data_json).to_vec()].concat();
            let signature = match &self.key {
                Key::Es256(k) => k.sign(&SystemRandom::new(), &signed).expect("a signature").as_ref().to_vec(),
                Key::Ed25519(k) => k.sign(&signed).as_ref().to_vec(),
            };
            Got { client_data_json, authenticator_data, signature }
        }
    }
}
