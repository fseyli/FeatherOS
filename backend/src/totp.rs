//! RFC 6238 TOTP (6-digit, 30s period, HMAC-SHA1) + RFC 4648 Base32 + recovery codes.
//! Built directly on `ring::hmac` (no extra crate dependencies).

use rand_core::{OsRng, RngCore};
use ring::hmac;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const PERIOD_SECS: u64 = 30;

/// Generate a 160-bit random Base32-encoded TOTP secret.
pub fn generate_secret() -> String {
    let mut bytes = [0u8; 20];
    OsRng.fill_bytes(&mut bytes);
    base32_encode(&bytes)
}

pub fn otpauth_uri(username: &str, secret: &str) -> String {
    let user = username.replace(':', "_");
    format!(
        "otpauth://totp/Feather%20OS:{user}?secret={secret}&issuer=Feather%20OS&algorithm=SHA1&digits=6&period=30"
    )
}

pub fn totp_at(secret_bytes: &[u8], unix_secs: u64) -> String {
    let counter = unix_secs / PERIOD_SECS;
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret_bytes);
    let tag = hmac::sign(&key, &counter.to_be_bytes());
    let mac = tag.as_ref();
    let offset = (mac[mac.len() - 1] & 0x0f) as usize;
    let binary = (((mac[offset] & 0x7f) as u32) << 24)
        | ((mac[offset + 1] as u32) << 16)
        | ((mac[offset + 2] as u32) << 8)
        | (mac[offset + 3] as u32);
    format!("{:06}", binary % 1_000_000)
}

/// Verify a 6-digit TOTP code allowing ±1 time step (30 s clock skew).
pub fn verify_code(secret_b32: &str, code: &str, unix_secs: u64) -> bool {
    let cleaned: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if cleaned.len() != 6 {
        return false;
    }
    let Some(secret_bytes) = base32_decode(secret_b32) else {
        return false;
    };
    for delta in [-1i64, 0, 1] {
        let t = (unix_secs as i64).saturating_add(delta * PERIOD_SECS as i64);
        if t < 0 {
            continue;
        }
        let expected = totp_at(&secret_bytes, t as u64);
        if bool::from(cleaned.as_bytes().ct_eq(expected.as_bytes())) {
            return true;
        }
    }
    false
}

/// Generate 8 human-readable one-time recovery codes (`XXXX-XXXX-XXXX`).
pub fn generate_recovery_codes() -> Vec<String> {
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut codes = Vec::with_capacity(8);
    for _ in 0..8 {
        let mut buf = [0u8; 12];
        OsRng.fill_bytes(&mut buf);
        let raw: String = buf.iter().map(|&b| CHARS[(b as usize) % CHARS.len()] as char).collect();
        codes.push(format!("{}-{}-{}", &raw[..4], &raw[4..8], &raw[8..12]));
    }
    codes
}

/// Normalize & SHA-256 hash a recovery code (with user_id domain separation).
pub fn hash_recovery_code(user_id: i64, code: &str) -> String {
    let norm: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let mut h = Sha256::new();
    h.update(b"feather-recovery-v1:");
    h.update(user_id.to_be_bytes());
    h.update(norm.as_bytes());
    hex::encode(h.finalize())
}

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 8).div_ceil(5));
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in data {
        buf = (buf << 8) | (b as u32);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32_ALPHABET[((buf >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32_ALPHABET[((buf << (5 - bits)) & 0x1f) as usize] as char);
    }
    out
}

pub fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for ch in input.chars() {
        if ch == '=' || ch.is_whitespace() || ch == '-' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u32) - ('A' as u32),
            '2'..='7' => (ch as u32) - ('2' as u32) + 26,
            _ => return None,
        };
        buf = (buf << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vector_matches() {
        // RFC 6238 Appendix B test vector for SHA1: secret = "12345678901234567890"
        let secret = b"12345678901234567890";
        assert_eq!(totp_at(secret, 59), "287082");
        assert_eq!(totp_at(secret, 1_111_111_109), "081804");
        assert_eq!(totp_at(secret, 1_234_567_890), "005924");
    }

    #[test]
    fn base32_and_verify_roundtrip() {
        let s = generate_secret();
        let bytes = base32_decode(&s).unwrap();
        assert_eq!(bytes.len(), 20);
        let now = 1_700_000_000;
        let code = totp_at(&bytes, now);
        assert!(verify_code(&s, &code, now));
        assert!(verify_code(&s, &code, now + 29));
        assert!(!verify_code(&s, "000000", now + 999));
    }

    #[test]
    fn recovery_codes_normalize_and_hash() {
        let codes = generate_recovery_codes();
        assert_eq!(codes.len(), 8);
        let h1 = hash_recovery_code(1, &codes[0]);
        let h2 = hash_recovery_code(1, &codes[0].to_lowercase().replace('-', ""));
        assert_eq!(h1, h2);
        assert_ne!(h1, hash_recovery_code(2, &codes[0]));
    }
}
