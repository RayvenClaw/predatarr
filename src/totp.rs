//! TOTP (RFC 6238 over RFC 4226: HMAC-SHA-1, 30 seconds, 6 digits, what every authenticator app
//! does by default) and recovery codes (SPEC §8.1).

use qrcode::QrCode;
use qrcode::types::Color;
use zeroize::Zeroizing;

use crate::secrets::random_bytes;

pub const SECRET_LEN: usize = 20;
pub const STEP_SECS: i64 = 30;
pub const DIGITS: usize = 6;
pub const ISSUER: &str = "predatarr";
/// Recovery codes one setup gives out.
pub const RECOVERY_CODES: usize = 10;
/// Groups of a recovery code, each of this many characters from the base32 alphabet (50 bits).
const RECOVERY_GROUP: usize = 5;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn generate_secret() -> Zeroizing<[u8; SECRET_LEN]> {
    Zeroizing::new(random_bytes())
}

/// RFC 4648 base32 without padding, how authenticator apps take a secret.
pub fn base32(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 8 / 5 + 1);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in data {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[(buffer >> bits) as usize & 31]));
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(BASE32[(buffer << (5 - bits)) as usize & 31]));
    }
    out
}

/// The `otpauth://` link an authenticator app reads. A username is `[A-Za-z0-9._@+-]`, so only
/// `@` and `+` need escaping.
pub fn otpauth_uri(username: &str, secret: &[u8]) -> String {
    let username = username.replace('@', "%40").replace('+', "%2B");
    format!(
        "otpauth://totp/{ISSUER}:{username}?secret={}&issuer={ISSUER}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECS}",
        base32(secret)
    )
}

/// The link as a QR code, one string of `0` and `1` per row. Runs from a secret, so it is built
/// here and drawn by the page, never handed to a service.
pub fn qr_rows(uri: &str) -> Option<Vec<String>> {
    let code = QrCode::new(uri.as_bytes()).ok()?;
    let width = code.width();
    let rows = code
        .to_colors()
        .chunks(width)
        .map(|row| row.iter().map(|c| if *c == Color::Dark { '1' } else { '0' }).collect())
        .collect();
    Some(rows)
}

/// The code for a time step, as a zero-padded string.
fn code_at(secret: &[u8], step: i64) -> Zeroizing<String> {
    let mut mac = crate::hash::Hmac::sha1(secret);
    mac.update(step.to_be_bytes());
    let tag = mac.finalize();
    let digest = tag.as_ref();
    let offset = usize::from(digest[digest.len() - 1] & 0x0f);
    let word = u32::from_be_bytes([digest[offset], digest[offset + 1], digest[offset + 2], digest[offset + 3]]);
    Zeroizing::new(format!("{:0width$}", (word & 0x7fff_ffff) % 1_000_000, width = DIGITS))
}

pub fn step_of(now: i64) -> i64 {
    now.div_euclid(STEP_SECS)
}

/// Whether `input` has the shape of a TOTP code, not of a recovery code.
pub fn looks_like_code(input: &str) -> bool {
    input.len() == DIGITS && input.bytes().all(|b| b.is_ascii_digit())
}

/// The newest step, of the current one and its neighbours (a phone's clock is rarely exact), that
/// `input` is the code of and that is after `last_step`. All three are always compared.
pub fn matching_step(secret: &[u8], input: &str, now: i64, last_step: i64) -> Option<i64> {
    let current = step_of(now);
    let mut found = None;
    for step in current - 1..=current + 1 {
        let same = crate::hash::ct_eq(code_at(secret, step).as_bytes(), input.as_bytes());
        if same && step > last_step {
            found = Some(step);
        }
    }
    found
}

/// A new recovery code, `ABCDE-FGHIJ`. Fifty random bits: too many to guess within the lockout.
pub fn new_recovery_code() -> Zeroizing<String> {
    let bytes = Zeroizing::new(random_bytes::<8>());
    let plain = Zeroizing::new(base32(bytes.as_ref()));
    Zeroizing::new(format!("{}-{}", &plain[..RECOVERY_GROUP], &plain[RECOVERY_GROUP..RECOVERY_GROUP * 2]))
}

/// A typed recovery code in its one stored form, or `None` if it cannot be one: spaces, dashes and
/// case do not matter when reading it off paper.
pub fn normalize_recovery_code(input: &str) -> Option<Zeroizing<String>> {
    let mut code = Zeroizing::new(String::with_capacity(RECOVERY_GROUP * 2));
    for c in input.chars().filter(|c| !matches!(c, ' ' | '-')) {
        let c = c.to_ascii_uppercase();
        if code.len() == RECOVERY_GROUP * 2 || !BASE32.contains(&u8::try_from(c).ok()?) {
            return None;
        }
        code.push(c);
    }
    (code.len() == RECOVERY_GROUP * 2).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B, SHA-1 secret; the RFC prints 8 digits, of which these are the last 6.
    #[test]
    fn matches_the_rfc_vectors() {
        let secret = b"12345678901234567890";
        for (time, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(code_at(secret, step_of(time)).as_str(), code, "{time}");
        }
    }

    #[test]
    fn base32_matches_rfc_4648() {
        for (data, text) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(data.as_bytes()), text);
        }
    }

    #[test]
    fn a_step_either_side_counts_and_a_used_one_does_not() {
        let secret = b"12345678901234567890";
        let now = 1_111_111_111;
        let step = step_of(now);
        for near in [step - 1, step, step + 1] {
            assert_eq!(matching_step(secret, &code_at(secret, near), now, 0), Some(near));
        }
        for far in [step - 2, step + 2] {
            assert_eq!(matching_step(secret, &code_at(secret, far), now, 0), None);
        }
        assert_eq!(matching_step(secret, &code_at(secret, step), now, step), None, "no replay");
        assert_eq!(matching_step(secret, &code_at(secret, step), now, step - 1), Some(step));
    }

    #[test]
    fn only_six_digits_look_like_a_code() {
        assert!(looks_like_code("012345"));
        for bad in ["", "12345", "1234567", "12345a", "ABCDE-FGHIJ", "１２３４５６"] {
            assert!(!looks_like_code(bad), "{bad}");
        }
    }

    #[test]
    fn recovery_codes_read_back_however_they_are_typed() {
        for _ in 0..20 {
            let code = new_recovery_code();
            assert_eq!(code.len(), 11);
            assert_eq!(code.as_bytes()[5], b'-');
            let stored = normalize_recovery_code(&code).unwrap();
            assert_eq!(stored.len(), 10);
            let sloppy = code.to_lowercase().replace('-', " ");
            assert_eq!(normalize_recovery_code(&sloppy).unwrap().as_str(), stored.as_str());
        }
        for bad in ["", "ABCDE", "ABCDE-FGHI1", "ABCDE-FGHIJK", "ÄBCDE-FGHIJ", "ABCDEFGHIJ0"] {
            assert!(normalize_recovery_code(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_link_and_its_qr_code_carry_the_secret() {
        let uri = otpauth_uri("jo.doe", b"12345678901234567890");
        assert_eq!(
            uri,
            "otpauth://totp/predatarr:jo.doe?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=predatarr\
             &algorithm=SHA1&digits=6&period=30"
        );
        assert!(
            otpauth_uri("jo+tv@home.example", b"1").starts_with("otpauth://totp/predatarr:jo%2Btv%40home.example?")
        );
        let rows = qr_rows(&uri).unwrap();
        assert_eq!(rows.len() % 4, 1, "a QR code is 4n + 17 modules wide");
        assert!(rows.iter().all(|row| row.len() == rows.len()));
        assert!(rows[0].starts_with("1111111"), "the finder pattern");
    }
}
