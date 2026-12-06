//! TOTP, the second factor of the password login: RFC 6238 with HMAC-SHA1, 30 s steps and 6
//! digits (the defaults every authenticator app offers), a window of one step either side (a
//! clock that drifts a little is forgiven), and no replay: the step an accepted code stands
//! for must be strictly later than the last step the Hub stored for the account.
//!
//! The secret is base32 (RFC 4648) of 20 random bytes, the form authenticator apps take by
//! hand and in the `otpauth://` URI. The encoder and decoder are here, without a dependency.

use hmac::{Hmac, Mac};
use sha1::Sha1;

/// The length of one step.
pub const STEP_MS: u64 = 30_000;
/// The digits of a code.
pub const DIGITS: u32 = 6;
/// How many steps either side of the Hub's clock a code may stand for.
pub const WINDOW: i64 = 1;
/// The random bytes of a secret (160 bits, the RFC's recommendation).
pub const SECRET_BYTES: usize = 20;
/// The issuer in the `otpauth://` URI.
pub const ISSUER: &str = "DSH-Hub";

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Why a code was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TotpError {
    /// The stored secret is not base32 (a damaged row): the login refuses, the Hub logs it.
    InvalidSecret,
    /// Wrong, malformed (not 6 digits), outside the window, or a replay.
    WrongCode,
}

/// A fresh secret: 20 random bytes, base32 (32 characters, no padding needed).
pub fn generate_secret() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; SECRET_BYTES];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    encode_base32(&bytes)
}

/// base32 of `bytes` (RFC 4648, padded to a multiple of 8 characters).
pub fn encode_base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(5) {
        let mut buffer = [0u8; 5];
        buffer[..chunk.len()].copy_from_slice(chunk);
        let bits = ((buffer[0] as u64) << 32) | ((buffer[1] as u64) << 24) | ((buffer[2] as u64) << 16) | ((buffer[3] as u64) << 8) | buffer[4] as u64;
        // Eight characters per 5 bytes; a partial chunk keeps the characters its bits fill.
        let kept = match chunk.len() {
            1 => 2,
            2 => 4,
            3 => 5,
            4 => 7,
            _ => 8,
        };
        for index in 0..8 {
            if index < kept {
                out.push(ALPHABET[((bits >> (35 - 5 * index)) & 0x1f) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of a base32 text: upper or lower case, spaces, hyphens and a missing padding are
/// forgiven (the forms a person types).
pub fn decode_base32(text: &str) -> Result<Vec<u8>, TotpError> {
    let mut buffer = 0u64;
    let mut bits = 0u32;
    let mut out = Vec::new();
    for byte in text.bytes() {
        match byte {
            b'=' | b' ' | b'-' => continue,
            b'A'..=b'Z' => buffer = (buffer << 5) | (byte - b'A') as u64,
            b'a'..=b'z' => buffer = (buffer << 5) | (byte - b'a') as u64,
            b'2'..=b'7' => buffer = (buffer << 5) | (byte - b'2' + 26) as u64,
            _ => return Err(TotpError::InvalidSecret),
        }
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
        buffer &= (1 << bits) - 1;
    }
    Ok(out)
}

/// The code of the step that contains `time_ms`, for a secret in base32.
pub fn code(secret: &str, time_ms: u64) -> Result<String, TotpError> {
    let key = decode_base32(secret)?;
    Ok(hotp(&key, (time_ms / STEP_MS) as i64, DIGITS))
}

/// The code of one step (HMAC-SHA1 over the big-endian counter, dynamic truncation), with
/// `digits` digits (the RFC's test vectors are 8).
fn hotp(key: &[u8], counter: i64, digits: u32) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = (digest[19] & 0x0f) as usize;
    let binary = (((digest[offset] as u32) & 0x7f) << 24) | ((digest[offset + 1] as u32) << 16) | ((digest[offset + 2] as u32) << 8) | digest[offset + 3] as u32;
    let modulus = 10u32.pow(digits);
    format!("{:0width$}", binary % modulus, width = digits as usize)
}

/// Whether `candidate` has the shape of a code (exactly the digits, nothing else).
pub fn looks_like_code(candidate: &str) -> bool {
    candidate.len() == DIGITS as usize && candidate.bytes().all(|byte| byte.is_ascii_digit())
}

/// Verify `candidate` against the secret at `time_ms`. `last_step` is the step the Hub
/// accepted last for the account (`None` for none): a code may stand for the current step or
/// one either side, and only for a step strictly later than `last_step`. Returns the step the
/// accepted code stands for (the smallest matching one in the window), which the caller stores.
pub fn verify(secret: &str, candidate: &str, time_ms: u64, last_step: Option<i64>) -> Result<i64, TotpError> {
    if !looks_like_code(candidate) {
        return Err(TotpError::WrongCode);
    }
    let key = decode_base32(secret)?;
    let now = (time_ms / STEP_MS) as i64;
    let floor = last_step.map_or(i64::MIN, |step| step.saturating_add(1));
    for step in (now - WINDOW).max(floor)..=now + WINDOW {
        if hotp(&key, step, DIGITS) == candidate {
            return Ok(step);
        }
    }
    Err(TotpError::WrongCode)
}

/// The `otpauth://` URI a QR code carries for the account: the defaults (SHA-1, 30 s, 6
/// digits) are left implicit. The account name is percent-encoded as a path segment and
/// stripped of the characters authenticator apps read as separators of the label.
pub fn uri(account: &str, secret: &str) -> String {
    let mut label = String::new();
    for byte in account.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => label.push(byte as char),
            b':' | b'?' | b'#' | b'@' | b'/' | b'%' => label.push_str(&format!("%{byte:02X}")),
            _ => label.push(byte as char),
        }
    }
    format!("otpauth://totp/{ISSUER}:{label}?secret={secret}&issuer={ISSUER}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The RFC 6238 appendix B secret for SHA-1, 20 ASCII bytes.
    const RFC_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    /// RFC 6238 appendix B, the SHA-1 row (8 digits), and the 6 digits a code carries.
    #[test]
    fn the_rfc_6238_sha1_vectors() {
        let key = decode_base32(RFC_SECRET).unwrap();
        assert_eq!(key, b"12345678901234567890");
        for (seconds, eight, six) in [
            (59u64, "94287082", "287082"),
            (1_111_111_109, "07081804", "081804"),
            (1_234_567_890, "89005924", "005924"),
            (2_000_000_000, "69279037", "279037"),
            (20_000_000_000, "65353130", "353130"),
        ] {
            assert_eq!(hotp(&key, (seconds / 30) as i64, 8), eight, "T={seconds}");
            assert_eq!(code(RFC_SECRET, seconds * 1000).unwrap(), six, "T={seconds}");
        }
    }

    #[test]
    fn base32_follows_rfc_4648_and_decodes_what_a_person_types() {
        for (text, encoded) in [("f", "MY======"), ("fo", "MZXQ===="), ("foo", "MZXW6==="), ("foob", "MZXW6YQ="), ("fooba", "MZXW6YTB"), ("foobar", "MZXW6YTBOI======")] {
            assert_eq!(encode_base32(text.as_bytes()), encoded);
            assert_eq!(decode_base32(encoded).unwrap(), text.as_bytes());
        }
        assert_eq!(decode_base32("mzxw6 ytboi").unwrap(), b"foobar", "lower case, spaces and no padding");
        assert_eq!(decode_base32("MZXW6*"), Err(TotpError::InvalidSecret));
        let secret = generate_secret();
        assert_eq!(secret.len(), 32, "20 bytes are 32 characters, no padding: {secret}");
        assert!(secret.bytes().all(|byte| ALPHABET.contains(&byte)));
        assert_eq!(decode_base32(&secret).unwrap().len(), SECRET_BYTES);
        assert_ne!(secret, generate_secret(), "fresh randomness each time");
    }

    #[test]
    fn the_window_is_one_step_either_side_and_a_replay_is_refused() {
        let now = 1_700_000_000_000;
        let current = code(RFC_SECRET, now).unwrap();
        let previous = code(RFC_SECRET, now - STEP_MS).unwrap();
        let next = code(RFC_SECRET, now + STEP_MS).unwrap();
        assert_eq!(verify(RFC_SECRET, &current, now, None), Ok(now as i64 / STEP_MS as i64));
        assert_eq!(verify(RFC_SECRET, &previous, now, None), Ok(now as i64 / STEP_MS as i64 - 1), "one step late is forgiven");
        assert_eq!(verify(RFC_SECRET, &next, now, None), Ok(now as i64 / STEP_MS as i64 + 1), "one step early is forgiven");
        assert_eq!(verify(RFC_SECRET, &code(RFC_SECRET, now - 2 * STEP_MS).unwrap(), now, None), Err(TotpError::WrongCode), "two steps late is not");
        // The stored step: nothing at or before it is accepted again.
        let step = now as i64 / STEP_MS as i64;
        assert_eq!(verify(RFC_SECRET, &current, now, Some(step)), Err(TotpError::WrongCode), "the same code twice");
        assert_eq!(verify(RFC_SECRET, &previous, now, Some(step)), Err(TotpError::WrongCode));
        assert_eq!(verify(RFC_SECRET, &next, now, Some(step)), Ok(step + 1), "the next step's code still passes");
        assert_eq!(verify(RFC_SECRET, &next, now + STEP_MS, Some(step)), Ok(step + 1), "and after the clock moved on");
        assert_eq!(verify(RFC_SECRET, &current, now + STEP_MS, Some(step)), Err(TotpError::WrongCode), "a code belongs to one step");
    }

    #[test]
    fn a_wrong_or_malformed_code_is_refused() {
        let now = 1_700_000_000_000;
        let current = code(RFC_SECRET, now).unwrap();
        let wrong = format!("{:06}", current.parse::<u32>().unwrap() % 1_000_000 + 1);
        let wrong = if wrong == current { "000000".to_owned() } else { wrong };
        assert_eq!(verify(RFC_SECRET, &wrong, now, None), Err(TotpError::WrongCode));
        for malformed in ["", "12345", "1234567", "12 456", "12345a", "１２３４５６"] {
            assert_eq!(verify(RFC_SECRET, malformed, now, None), Err(TotpError::WrongCode), "{malformed:?}");
            assert!(!looks_like_code(malformed));
        }
        assert_eq!(verify("not*base32", &current, now, None), Err(TotpError::InvalidSecret));
    }

    #[test]
    fn the_uri_names_the_issuer_and_the_account() {
        assert_eq!(uri("lead-1", "ABC234"), "otpauth://totp/DSH-Hub:lead-1?secret=ABC234&issuer=DSH-Hub");
        assert_eq!(uri("a:b@c/d", "ABC234"), "otpauth://totp/DSH-Hub:a%3Ab%40c%2Fd?secret=ABC234&issuer=DSH-Hub", "the label's separators are escaped");
    }
}
