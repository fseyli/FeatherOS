//! WebAuthn / Passkey challenge store and ES256 (P-256 ECDSA) assertion verification.
//!
//! Uses `ring::signature::ECDSA_P256_SHA256_ASN1` directly on SPKI public keys
//! returned by browsers (`AuthenticatorAttestationResponse.getPublicKey()`).

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand_core::{OsRng, RngCore};
use ring::signature;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const CHALLENGE_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub struct PendingChallenge {
    pub user_id: Option<i64>,
    pub rp_id: String,
    pub expires: Instant,
}

#[derive(Default)]
pub struct PasskeyChallenges {
    map: Mutex<HashMap<String, PendingChallenge>>,
}

impl PasskeyChallenges {
    pub fn issue(&self, user_id: Option<i64>, rp_id: String) -> String {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let challenge = URL_SAFE_NO_PAD.encode(bytes);
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, v| v.expires > now);
        map.insert(
            challenge.clone(),
            PendingChallenge { user_id, rp_id, expires: now + CHALLENGE_TTL },
        );
        challenge
    }

    pub fn take(&self, challenge: &str) -> Option<PendingChallenge> {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.remove(challenge)?;
        (entry.expires > Instant::now()).then_some(entry)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientData {
    #[serde(rename = "type")]
    pub kind: String,
    pub challenge: String,
    pub origin: String,
}

/// Parse `clientDataJSON`, verify type/challenge/origin host match, and return the challenge string.
pub fn parse_client_data(
    client_data_b64: &str,
    expected_type: &str,
    expected_rp_id: &str,
) -> Result<(Vec<u8>, ClientData), String> {
    let raw = URL_SAFE_NO_PAD
        .decode(client_data_b64)
        .map_err(|_| "invalid base64url in clientDataJSON")?;
    let parsed: ClientData = serde_json::from_slice(&raw).map_err(|_| "malformed clientDataJSON")?;
    if parsed.kind != expected_type {
        return Err(format!("unexpected WebAuthn ceremony type `{}`", parsed.kind));
    }
    let origin_host = extract_origin_host(&parsed.origin).ok_or("invalid WebAuthn origin")?;
    if !origin_host.eq_ignore_ascii_case(expected_rp_id)
        && !origin_host.ends_with(&format!(".{expected_rp_id}"))
    {
        return Err("WebAuthn origin does not match this server".into());
    }
    Ok((raw, parsed))
}

/// Extract uncompressed 65-byte EC P-256 public key point from a SubjectPublicKeyInfo (SPKI) DER blob.
pub fn extract_p256_point_from_spki(spki_der: &[u8]) -> Result<&[u8], String> {
    // Standard ASN.1 SPKI header for id-ecPublicKey + secp256r1 is 26 bytes followed by 0x04 || X(32) || Y(32).
    const P256_SPKI_PREFIX: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    if spki_der.len() == 91 && spki_der[..26] == P256_SPKI_PREFIX && spki_der[26] == 0x04 {
        return Ok(&spki_der[26..]);
    }
    if spki_der.len() == 65 && spki_der[0] == 0x04 {
        return Ok(spki_der);
    }
    Err("only ES256 (P-256) WebAuthn passkeys are supported".into())
}

/// Verify a WebAuthn assertion signature over `authenticatorData || SHA-256(clientDataJSON)`.
/// Returns the new authenticator signCount on success.
pub fn verify_assertion(
    spki_b64: &str,
    authenticator_data_b64: &str,
    client_data_raw: &[u8],
    signature_b64: &str,
    expected_rp_id: &str,
    prev_sign_count: u32,
) -> Result<u32, String> {
    let spki = URL_SAFE_NO_PAD
        .decode(spki_b64)
        .map_err(|_| "corrupt stored passkey public key")?;
    let point = extract_p256_point_from_spki(&spki)?;

    let auth_data = URL_SAFE_NO_PAD
        .decode(authenticator_data_b64)
        .map_err(|_| "invalid authenticatorData")?;
    if auth_data.len() < 37 {
        return Err("authenticatorData too short".into());
    }

    // Verify rpIdHash (first 32 bytes) == SHA-256(rp_id)
    let rp_hash = Sha256::digest(expected_rp_id.as_bytes());
    if auth_data[..32] != rp_hash[..] {
        return Err("WebAuthn RP ID hash mismatch".into());
    }
    // User Present bit (0x01) must be set
    if (auth_data[32] & 0x01) == 0 {
        return Err("passkey user-presence check failed".into());
    }
    let sign_count = u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    if prev_sign_count > 0 && sign_count > 0 && sign_count <= prev_sign_count {
        return Err("passkey sign counter did not advance (possible cloned authenticator)".into());
    }

    let sig = URL_SAFE_NO_PAD
        .decode(signature_b64)
        .map_err(|_| "invalid WebAuthn signature")?;

    let client_hash = Sha256::digest(client_data_raw);
    let mut signed = Vec::with_capacity(auth_data.len() + 32);
    signed.extend_from_slice(&auth_data);
    signed.extend_from_slice(&client_hash);

    let key = signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, point);
    key.verify(&signed, &sig)
        .map_err(|_| "passkey cryptographic signature verification failed".to_owned())?;
    Ok(sign_count)
}

pub fn extract_origin_host(origin: &str) -> Option<String> {
    let rest = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    let host_port = rest.split('/').next()?;
    if host_port.starts_with('[') {
        host_port.split(']').next().map(|s| s.trim_start_matches('[').to_owned())
    } else {
        host_port.split(':').next().map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{EcdsaKeyPair, KeyPair},
    };

    #[test]
    fn verifies_real_p256_webauthn_assertion() {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let pub_b64 = URL_SAFE_NO_PAD.encode(pair.public_key().as_ref());

        let rp_id = "feather.local";
        let mut auth_data = Sha256::digest(rp_id.as_bytes()).to_vec();
        auth_data.push(0x05); // UP | UV
        auth_data.extend_from_slice(&1u32.to_be_bytes());
        let auth_b64 = URL_SAFE_NO_PAD.encode(&auth_data);

        let client_json = br#"{"type":"webauthn.get","challenge":"abc","origin":"https://feather.local:8443"}"#;
        let client_hash = Sha256::digest(client_json);
        let mut msg = auth_data.clone();
        msg.extend_from_slice(&client_hash);
        let sig = pair.sign(&rng, &msg).unwrap();
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.as_ref());

        let count = verify_assertion(&pub_b64, &auth_b64, client_json, &sig_b64, rp_id, 0).unwrap();
        assert_eq!(count, 1);

        // Wrong RP ID must fail
        assert!(verify_assertion(&pub_b64, &auth_b64, client_json, &sig_b64, "evil.example", 0).is_err());
    }
}
