//! Hex encoding (lowercase) and decoding (either case), for tokens, digests and cursors.

const DIGITS: &[u8; 16] = b"0123456789abcdef";

pub fn encode(bytes: impl AsRef<[u8]>) -> String {
    let bytes = bytes.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

/// `None` on an odd length or a non-hex character.
pub fn decode(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![0; s.len() / 2];
    decode_to_slice(s, &mut out)?;
    Some(out)
}

/// Decode into `out`, which must be exactly half as long as `s`. `None` otherwise or on a non-hex
/// character; `out` may then hold part of the input.
pub fn decode_to_slice(s: &str, out: &mut [u8]) -> Option<()> {
    if s.len() != out.len() * 2 {
        return None;
    }
    for ([high, low], byte) in s.as_bytes().as_chunks::<2>().0.iter().zip(out) {
        *byte = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(())
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_byte() {
        let bytes: Vec<u8> = (0..=255).collect();
        let hex = encode(&bytes);
        assert_eq!(hex.len(), 512);
        assert!(hex.starts_with("000102") && hex.ends_with("fdfeff"));
        assert_eq!(decode(&hex).unwrap(), bytes);
        assert_eq!(decode(&hex.to_uppercase()).unwrap(), bytes);
        assert_eq!(encode([]), "");
        assert_eq!(decode(""), Some(vec![]));
    }

    #[test]
    fn rejects_odd_lengths_and_non_hex() {
        for bad in ["a", "abc", "0g", "g0", "zz", " 0", "0 ", "+1", "-1", "éé", "0x00"] {
            assert_eq!(decode(bad), None, "{bad:?}");
        }
        let mut out = [0u8; 2];
        assert_eq!(decode_to_slice("aBcD", &mut out), Some(()));
        assert_eq!(out, [0xab, 0xcd]);
        assert_eq!(decode_to_slice("abc", &mut out), None);
        assert_eq!(decode_to_slice("abcdef", &mut out), None);
        assert_eq!(decode_to_slice("abcg", &mut out), None);
    }
}
