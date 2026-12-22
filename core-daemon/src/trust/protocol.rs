//! Deterministic CBOR signed envelopes and P-256 verification for Stage 8 trust protocol.
//!
//! Envelope schema (v = 1, domain = "vetro.trust.v1"):
//! Unsigned canonical CBOR map:
//!   v, domain, host_id, device_id, key_id, project_id, op_type,
//!   request_id, payload_hash (32 bytes), nonce (16..32 bytes), issued_at, expires_at
//! Signed envelope adds `signature` (DER-encoded ECDSA P-256 SHA-256) to the same canonical map.

use super::cbor::{self, Cbor};
use anyhow::{anyhow, ensure, Result};
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PROTOCOL_VERSION: u64 = 1;
pub const PROTOCOL_DOMAIN: &str = "vetro.trust.v1";
pub const OP_SECRET_STORE: &str = "secret_store";
pub const OP_HITL_APPROVE: &str = "hitl_approve";
pub const MAX_TTL_MS: i64 = 5 * 60 * 1000;

/// Fixed 26-byte ASN.1 DER SubjectPublicKeyInfo header for uncompressed P-256 (prime256v1) keys.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08,
    0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustEnvelope {
    pub version: u64,
    pub domain: String,
    pub host_id: String,
    pub device_id: String,
    pub key_id: String,
    pub project_id: String,
    pub op_type: String,
    pub request_id: String,
    pub payload_hash: [u8; 32],
    pub nonce: Vec<u8>,
    pub issued_at: i64,
    pub expires_at: i64,
    pub signature: Vec<u8>,
}

/// Canonical frozen representation of a `hitl_approve` operation.
/// Changing any field changes its deterministic CBOR SHA-256 hash and invalidates the permit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HitlOperationPayload {
    pub policy_version: u32,
    pub tool_id: String,
    pub action: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub target_path: String,
    pub destination: String,
    pub params_canonical: String,
    pub content_sha256: String,
    pub file_snapshot_sha256: String,
    pub amount_display: String,
    pub secret_names: Vec<String>,
}

impl HitlOperationPayload {
    pub fn to_cbor(&self) -> Result<Cbor> {
        Cbor::map_from_text(vec![
            ("action", Cbor::Text(self.action.clone())),
            ("amount_display", Cbor::Text(self.amount_display.clone())),
            (
                "argv",
                Cbor::Array(self.argv.iter().cloned().map(Cbor::Text).collect()),
            ),
            ("content_sha256", Cbor::Text(self.content_sha256.clone())),
            ("cwd", Cbor::Text(self.cwd.clone())),
            ("destination", Cbor::Text(self.destination.clone())),
            (
                "file_snapshot_sha256",
                Cbor::Text(self.file_snapshot_sha256.clone()),
            ),
            ("params_canonical", Cbor::Text(self.params_canonical.clone())),
            ("policy_version", Cbor::Uint(u64::from(self.policy_version))),
            (
                "secret_names",
                Cbor::Array(self.secret_names.iter().cloned().map(Cbor::Text).collect()),
            ),
            ("target_path", Cbor::Text(self.target_path.clone())),
            ("tool_id", Cbor::Text(self.tool_id.clone())),
        ])
    }

    pub fn payload_hash(&self) -> Result<[u8; 32]> {
        let bytes = cbor::encode(&self.to_cbor()?);
        let digest = Sha256::digest(&bytes);
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        Ok(out)
    }
}

/// Canonical hash for a `secret_store` operation binding variable name + full HPKE parameters & ciphertext.
pub fn secret_store_payload_hash(
    var_name: &str,
    kem_id: u16,
    kdf_id: u16,
    aead_id: u16,
    enc: &[u8; 32],
    ciphertext: &[u8],
) -> Result<[u8; 32]> {
    let body = Cbor::map_from_text(vec![
        ("aead_id", Cbor::Uint(u64::from(aead_id))),
        ("ciphertext_sha256", Cbor::Bytes(Sha256::digest(ciphertext).to_vec())),
        ("enc", Cbor::Bytes(enc.to_vec())),
        ("kdf_id", Cbor::Uint(u64::from(kdf_id))),
        ("kem_id", Cbor::Uint(u64::from(kem_id))),
        ("var_name", Cbor::Text(var_name.to_owned())),
    ])?;
    let encoded = cbor::encode(&body);
    let digest = Sha256::digest(&encoded);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

/// Builds the canonical HPKE AAD binding host, device, project, request, and expiry.
pub fn secret_store_aad(
    host_id: &str,
    device_id: &str,
    project_id: &str,
    request_id: &str,
    expires_at: i64,
) -> Result<Vec<u8>> {
    let map = Cbor::map_from_text(vec![
        ("device_id", Cbor::Text(device_id.to_owned())),
        ("domain", Cbor::Text(PROTOCOL_DOMAIN.to_owned())),
        ("expires_at", Cbor::Uint(u64::try_from(expires_at).map_err(|_| anyhow!("negative expires_at"))?)),
        ("host_id", Cbor::Text(host_id.to_owned())),
        ("op_type", Cbor::Text(OP_SECRET_STORE.to_owned())),
        ("project_id", Cbor::Text(project_id.to_owned())),
        ("request_id", Cbor::Text(request_id.to_owned())),
        ("v", Cbor::Uint(PROTOCOL_VERSION)),
    ])?;
    Ok(cbor::encode(&map))
}

impl TrustEnvelope {
    pub fn unsigned_cbor(&self) -> Result<Vec<u8>> {
        ensure!(self.issued_at >= 0 && self.expires_at >= 0, "negative timestamp");
        let map = Cbor::map_from_text(vec![
            ("device_id", Cbor::Text(self.device_id.clone())),
            ("domain", Cbor::Text(self.domain.clone())),
            ("expires_at", Cbor::Uint(self.expires_at as u64)),
            ("host_id", Cbor::Text(self.host_id.clone())),
            ("issued_at", Cbor::Uint(self.issued_at as u64)),
            ("key_id", Cbor::Text(self.key_id.clone())),
            ("nonce", Cbor::Bytes(self.nonce.clone())),
            ("op_type", Cbor::Text(self.op_type.clone())),
            ("payload_hash", Cbor::Bytes(self.payload_hash.to_vec())),
            ("project_id", Cbor::Text(self.project_id.clone())),
            ("request_id", Cbor::Text(self.request_id.clone())),
            ("v", Cbor::Uint(self.version)),
        ])?;
        Ok(cbor::encode(&map))
    }

    #[allow(dead_code)]
    pub fn encode_signed(&self) -> Result<Vec<u8>> {
        ensure!(!self.signature.is_empty(), "missing signature");
        ensure!(self.issued_at >= 0 && self.expires_at >= 0, "negative timestamp");
        let map = Cbor::map_from_text(vec![
            ("device_id", Cbor::Text(self.device_id.clone())),
            ("domain", Cbor::Text(self.domain.clone())),
            ("expires_at", Cbor::Uint(self.expires_at as u64)),
            ("host_id", Cbor::Text(self.host_id.clone())),
            ("issued_at", Cbor::Uint(self.issued_at as u64)),
            ("key_id", Cbor::Text(self.key_id.clone())),
            ("nonce", Cbor::Bytes(self.nonce.clone())),
            ("op_type", Cbor::Text(self.op_type.clone())),
            ("payload_hash", Cbor::Bytes(self.payload_hash.to_vec())),
            ("project_id", Cbor::Text(self.project_id.clone())),
            ("request_id", Cbor::Text(self.request_id.clone())),
            ("signature", Cbor::Bytes(self.signature.clone())),
            ("v", Cbor::Uint(self.version)),
        ])?;
        Ok(cbor::encode(&map))
    }

    pub fn decode_signed_strict(raw: &[u8]) -> Result<Self> {
        let root = cbor::decode_strict(raw)?;
        let map = root.to_text_map()?;
        // Reject unknown or ambiguous extra fields.
        ensure!(
            map.len() == 13,
            "unexpected number of fields in trust envelope ({})",
            map.len()
        );
        let req_text = |k: &str| -> Result<String> {
            let s = map
                .get(k)
                .and_then(Cbor::as_text)
                .ok_or_else(|| anyhow!("missing text field: {k}"))?;
            ensure!(!s.is_empty() && !s.chars().any(char::is_control), "invalid field: {k}");
            Ok(s.to_owned())
        };
        let req_bytes = |k: &str| -> Result<Vec<u8>> {
            map.get(k)
                .and_then(Cbor::as_bytes)
                .map(|b| b.to_vec())
                .ok_or_else(|| anyhow!("missing bytes field: {k}"))
        };
        let req_u64 = |k: &str| -> Result<u64> {
            map.get(k)
                .and_then(Cbor::as_u64)
                .ok_or_else(|| anyhow!("missing uint field: {k}"))
        };

        let version = req_u64("v")?;
        ensure!(version == PROTOCOL_VERSION, "unsupported protocol version: {version}");
        let domain = req_text("domain")?;
        ensure!(domain == PROTOCOL_DOMAIN, "unexpected domain: {domain}");
        let op_type = req_text("op_type")?;
        ensure!(
            op_type == OP_SECRET_STORE || op_type == OP_HITL_APPROVE,
            "unknown op_type: {op_type}"
        );
        let hash_vec = req_bytes("payload_hash")?;
        ensure!(hash_vec.len() == 32, "payload_hash must be 32 bytes");
        let mut payload_hash = [0u8; 32];
        payload_hash.copy_from_slice(&hash_vec);

        let nonce = req_bytes("nonce")?;
        ensure!((16..=64).contains(&nonce.len()), "nonce length out of bounds");
        let signature = req_bytes("signature")?;
        ensure!((64..=80).contains(&signature.len()), "signature length out of bounds");

        let issued_at = i64::try_from(req_u64("issued_at")?)?;
        let expires_at = i64::try_from(req_u64("expires_at")?)?;
        ensure!(expires_at > issued_at, "expires_at must be after issued_at");
        ensure!(
            expires_at - issued_at <= MAX_TTL_MS,
            "envelope TTL exceeds policy maximum"
        );

        Ok(Self {
            version,
            domain,
            host_id: req_text("host_id")?,
            device_id: req_text("device_id")?,
            key_id: req_text("key_id")?,
            project_id: req_text("project_id")?,
            op_type,
            request_id: req_text("request_id")?,
            payload_hash,
            nonce,
            issued_at,
            expires_at,
            signature,
        })
    }

    pub fn verify_p256(&self, public_key_bytes: &[u8]) -> Result<()> {
        let raw_point = extract_p256_uncompressed_point(public_key_bytes)?;
        let message = self.unsigned_cbor()?;
        let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, raw_point);
        verifier
            .verify(&message, &self.signature)
            .map_err(|_| anyhow!("P-256 signature verification failed"))
    }
}

/// Accepts either an X.509 SPKI DER-encoded P-256 public key (91 bytes, as exported by Android Keystore / Java)
/// or a raw uncompressed SEC1 P-256 point (65 bytes starting with 0x04).
pub fn extract_p256_uncompressed_point(key: &[u8]) -> Result<&[u8]> {
    if key.len() == 65 && key[0] == 0x04 {
        return Ok(key);
    }
    if key.len() == 91 && key.starts_with(&P256_SPKI_PREFIX) && key[26] == 0x04 {
        return Ok(&key[26..]);
    }
    anyhow::bail!("unsupported P-256 public key format (expected 91-byte SPKI DER or 65-byte uncompressed point)")
}

#[allow(dead_code)]
pub fn spki_from_uncompressed_p256(point: &[u8]) -> Result<Vec<u8>> {
    ensure!(point.len() == 65 && point[0] == 0x04, "expected 65-byte uncompressed P-256 point");
    let mut out = Vec::with_capacity(91);
    out.extend_from_slice(&P256_SPKI_PREFIX);
    out.extend_from_slice(point);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    #[test]
    fn shared_cross_language_cbor_and_payload_hash_vector() {
        // Fixed vector verified identically in Kotlin (`TrustProtocolTest.kt`).
        let op = HitlOperationPayload {
            policy_version: 1,
            tool_id: "run_command".into(),
            action: "exec".into(),
            argv: vec!["git".into(), "push".into(), "origin".into(), "main".into()],
            cwd: "/workspace/app".into(),
            target_path: "".into(),
            destination: "github.com".into(),
            params_canonical: "{}".into(),
            content_sha256: "".into(),
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec!["GITHUB_TOKEN".into()],
        };
        let payload_hash = op.payload_hash().unwrap();
        assert_eq!(
            hex::encode(payload_hash),
            "49bc9991ad349121cb04a64db0bca5bc532a9b39323a8a78b476d16e48ddcd6b"
        );

        let env = TrustEnvelope {
            version: 1,
            domain: PROTOCOL_DOMAIN.into(),
            host_id: "vetro-host-test".into(),
            device_id: "phone-1".into(),
            key_id: "key-1".into(),
            project_id: "proj-1".into(),
            op_type: OP_HITL_APPROVE.into(),
            request_id: "req-1".into(),
            payload_hash,
            nonce: vec![0x11; 16],
            issued_at: 1_800_000_000_000,
            expires_at: 1_800_000_060_000,
            signature: vec![],
        };
        let unsigned = env.unsigned_cbor().unwrap();
        let unsigned_sha = hex::encode(Sha256::digest(&unsigned));
        assert_eq!(
            unsigned_sha,
            "60fc94992fb2ddf8938fdb07d3fbd4cec3292b87bc941a22dafa52af50c439c5"
        );
    }

    #[test]
    fn p256_sign_verify_and_tamper_rejection() {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let spki = spki_from_uncompressed_p256(kp.public_key().as_ref()).unwrap();

        let mut env = TrustEnvelope {
            version: 1,
            domain: PROTOCOL_DOMAIN.into(),
            host_id: "host-a".into(),
            device_id: "dev-a".into(),
            key_id: "k-1".into(),
            project_id: "p-1".into(),
            op_type: OP_HITL_APPROVE.into(),
            request_id: "req-1".into(),
            payload_hash: [0xAB; 32],
            nonce: vec![0x22; 24],
            issued_at: 1_800_000_000_000,
            expires_at: 1_800_000_060_000,
            signature: vec![],
        };
        let unsigned = env.unsigned_cbor().unwrap();
        env.signature = kp.sign(&rng, &unsigned).unwrap().as_ref().to_vec();

        let wire = env.encode_signed().unwrap();
        let parsed = TrustEnvelope::decode_signed_strict(&wire).unwrap();
        parsed.verify_p256(&spki).unwrap();

        // Tampering with project_id invalidates signature.
        let mut tampered = parsed.clone();
        tampered.project_id = "p-other".into();
        assert!(tampered.verify_p256(&spki).is_err());
    }
}
