//! Username/password rules and argon2id hashing (SPEC §8.1).

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};

use crate::hex;
use crate::secrets::random_bytes;

pub const USERNAME_MAX: usize = 256;
pub const PASSWORD_MIN: usize = 12;
pub const PASSWORD_MAX: usize = 256;

/// `@` and `+` are for the addresses identity proxies send as a user: only a user of the same name
/// makes such a person a viewer (SPEC §8.1.2).
pub fn validate_username(name: &str) -> Result<(), &'static str> {
    let ok_len = !name.is_empty() && name.len() <= USERNAME_MAX;
    let ok_chars = name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@' | b'+'));
    if ok_len && ok_chars {
        Ok(())
    } else {
        Err("Username must be 1–256 characters from A–Z, a–z, 0–9, '.', '_', '-', '@' and '+'.")
    }
}

pub fn validate_password(password: &str) -> Result<(), &'static str> {
    let len = password.chars().count();
    if (PASSWORD_MIN..=PASSWORD_MAX).contains(&len) { Ok(()) } else { Err("Password must be 12–256 characters.") }
}

fn argon2() -> Argon2<'static> {
    // m = 19 MiB, t = 2, p = 1 (OWASP's argon2id baseline).
    let params = Params::new(19 * 1024, 2, 1, None).expect("static argon2 params are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a password into a PHC string. CPU-heavy: call from a blocking thread.
pub fn hash_password(password: &str) -> String {
    argon2()
        .hash_password_with_salt(password.as_bytes(), &random_bytes::<16>())
        .expect("argon2 hashing cannot fail with valid params and a 16-byte salt")
        .to_string()
}

/// Verify a password against a PHC string (its own parameters). A malformed hash never verifies.
pub fn verify_password(password: &str, phc: &str) -> bool {
    argon2().verify_password(password.as_bytes(), phc).is_ok()
}

/// A hash of a random password, verified against when a username is unknown so
/// the response time doesn't reveal which usernames exist.
pub fn dummy_hash() -> String {
    hash_password(&hex::encode(random_bytes::<16>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        for ok in ["admin", "a", "jo.doe_1-x", "jo+tv@home.example", &"a".repeat(256)] {
            assert!(validate_username(ok).is_ok(), "{ok}");
        }
        for bad in ["", "a b", "ä", "*", "x:y", "a/b", &"a".repeat(257), "a\n"] {
            assert!(validate_username(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn passwords() {
        assert!(validate_password(&"x".repeat(11)).is_err());
        assert!(validate_password(&"x".repeat(12)).is_ok());
        assert!(validate_password(&"ü".repeat(256)).is_ok());
        assert!(validate_password(&"x".repeat(257)).is_err());
    }

    #[test]
    fn hash_and_verify() {
        let hash = hash_password("correct horse battery");
        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(verify_password("correct horse battery", &hash));
        assert!(!verify_password("wrong horse battery", &hash));
        assert!(!verify_password("x", "not a hash"));
    }

    /// A hash written by an earlier build still verifies: logins survive crate upgrades.
    #[test]
    fn verifies_a_stored_hash() {
        let stored =
            "$argon2id$v=19$m=19456,t=2,p=1$oUzUDPva3fUltUBhk22H2w$D1pxJN2SLNJY9cTpLa4NgQGIrYyfVUWeRFRv0SipKNo";
        assert!(verify_password("correct horse battery", stored));
        assert!(!verify_password("wrong horse battery", stored));
    }
}
