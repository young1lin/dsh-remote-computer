//! The matching code of a join (contract: "Confirmation by matching code"; Q5 of the 2026-12-04
//! flow review): the six digits the Hub's machine list and the machine's gate both show after a
//! machine took a join ticket, which the account compares before it confirms.
//!
//! The code binds the ticket and the device key that took it: the first 3 bytes of
//! `SHA-256("drc-match-code/1" || SHA-256(ticket) || public key)` as a big-endian integer,
//! modulo 1,000,000, zero-padded. A device that took a leaked link shows another code than the
//! owner's machine ever shows, and the link itself no longer carries a code. The Hub computes it
//! from the ticket hash it keeps and the key the take registered; a gate from the ticket it
//! was given and its own key. `vectors/match-code-v0.json` holds the cases every implementation
//! is tested against.

use std::path::PathBuf;

use sha2::{Digest, Sha256};

/// The domain label hashed before the ticket and the key.
pub const MATCH_CODE_LABEL: &str = "drc-match-code/1";

/// SHA-256 of the ticket's UTF-8 (what the Hub stores instead of the ticket).
pub fn ticket_hash(ticket: &str) -> [u8; 32] {
    Sha256::digest(ticket.as_bytes()).into()
}

/// The six digits of the join whose ticket hashes to `ticket_hash`, taken by the device with
/// the Ed25519 public key `public_key`.
pub fn match_code(ticket_hash: &[u8; 32], public_key: &[u8; 32]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(MATCH_CODE_LABEL.as_bytes());
    hasher.update(ticket_hash);
    hasher.update(public_key);
    let digest = hasher.finalize();
    format!("{:06}", u32::from_be_bytes([0, digest[0], digest[1], digest[2]]) % 1_000_000)
}

/// The vectors of the matching code (absolute path, from the crate's manifest directory).
pub fn match_code_vectors_path() -> PathBuf {
    crate::vectors::vectors_dir().join("match-code-v0.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex32(text: &str) -> [u8; 32] {
        assert_eq!(text.len(), 64, "{text}");
        let mut out = [0u8; 32];
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("hex");
        }
        out
    }

    #[test]
    fn the_matching_code_is_the_vectors_one() {
        let text = std::fs::read_to_string(match_code_vectors_path()).expect("the vectors file");
        let vectors: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let cases = vectors["cases"].as_array().expect("cases");
        assert!(cases.len() >= 4);
        for case in cases {
            let ticket = case["ticket"].as_str().expect("ticket");
            let hash = ticket_hash(ticket);
            assert_eq!(hash, hex32(case["ticketSha256"].as_str().expect("hash")), "{case}");
            assert_eq!(match_code(&hash, &hex32(case["publicKeyHex"].as_str().expect("key"))), case["code"].as_str().expect("code"), "{case}");
        }
    }

    #[test]
    fn another_key_gives_another_code_for_the_same_ticket() {
        let hash = ticket_hash("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert_ne!(match_code(&hash, &[0x11; 32]), match_code(&hash, &[0x22; 32]));
        assert_eq!(match_code(&hash, &[0x11; 32]).len(), 6);
    }
}
