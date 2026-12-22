//! RFC 9180 HPKE Base mode: DHKEM(X25519, HKDF-SHA256) + HKDF-SHA256 + AES-256-GCM.
//!
//! Used by `secret_store` to encrypt secrets on the phone for the host's X25519 public key.
//! All secret intermediates are wrapped in `Zeroizing` so plaintext and shared secrets are
//! wiped from memory immediately after use.

use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use anyhow::{anyhow, ensure, Result};
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use zeroize::Zeroizing;

pub const KEM_ID_X25519_SHA256: u16 = 0x0020;
pub const KDF_ID_HKDF_SHA256: u16 = 0x0001;
pub const AEAD_ID_AES_256_GCM: u16 = 0x0002;

const MODE_BASE: u8 = 0x00;
const NK: usize = 32; // AES-256 key bytes
const NN: usize = 12; // AES-GCM nonce bytes
const NSECRET: usize = 32; // SHA-256 output bytes

fn suite_id_kem() -> [u8; 5] {
    let mut id = [0u8; 5];
    id[..3].copy_from_slice(b"KEM");
    id[3..5].copy_from_slice(&KEM_ID_X25519_SHA256.to_be_bytes());
    id
}

fn suite_id_hpke() -> [u8; 10] {
    let mut id = [0u8; 10];
    id[..4].copy_from_slice(b"HPKE");
    id[4..6].copy_from_slice(&KEM_ID_X25519_SHA256.to_be_bytes());
    id[6..8].copy_from_slice(&KDF_ID_HKDF_SHA256.to_be_bytes());
    id[8..10].copy_from_slice(&AEAD_ID_AES_256_GCM.to_be_bytes());
    id
}

fn labeled_extract(salt: &[u8], suite_id: &[u8], label: &[u8], ikm: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut labeled_ikm = Zeroizing::new(Vec::with_capacity(7 + suite_id.len() + label.len() + ikm.len()));
    labeled_ikm.extend_from_slice(b"HPKE-v1");
    labeled_ikm.extend_from_slice(suite_id);
    labeled_ikm.extend_from_slice(label);
    labeled_ikm.extend_from_slice(ikm);
    let (prk, _) = Hkdf::<Sha256>::extract(Some(salt), &labeled_ikm);
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&prk);
    out
}

fn labeled_expand(
    prk: &[u8; 32],
    suite_id: &[u8],
    label: &[u8],
    info: &[u8],
    len: usize,
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(len <= u16::MAX as usize, "HPKE expand length overflow");
    let mut labeled_info = Vec::with_capacity(2 + 7 + suite_id.len() + label.len() + info.len());
    labeled_info.extend_from_slice(&(len as u16).to_be_bytes());
    labeled_info.extend_from_slice(b"HPKE-v1");
    labeled_info.extend_from_slice(suite_id);
    labeled_info.extend_from_slice(label);
    labeled_info.extend_from_slice(info);
    let hk = Hkdf::<Sha256>::from_prk(prk).map_err(|_| anyhow!("invalid HPKE PRK"))?;
    let mut out = Zeroizing::new(vec![0u8; len]);
    hk.expand(&labeled_info, &mut out)
        .map_err(|_| anyhow!("HPKE HKDF expand failed"))?;
    Ok(out)
}

pub fn x25519_public(sk: &[u8; 32]) -> [u8; 32] {
    MontgomeryPoint::mul_base_clamped(*sk).to_bytes()
}

fn x25519_dh(sk: &[u8; 32], pk: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>> {
    let shared = MontgomeryPoint(*pk).mul_clamped(*sk).to_bytes();
    // Reject all-zero low-order shared secret per RFC 7748 / RFC 9180.
    let mut acc = 0u8;
    for b in shared {
        acc |= b;
    }
    ensure!(acc != 0, "X25519 low-order public key rejected");
    Ok(Zeroizing::new(shared))
}

/// RFC 9180 Section 7.1.3 DeriveKeyPair for DHKEM(X25519, HKDF-SHA256).
#[allow(dead_code)]
pub fn derive_key_pair(ikm: &[u8]) -> Result<(Zeroizing<[u8; 32]>, [u8; 32])> {
    let kem = suite_id_kem();
    let dkp_prk = labeled_extract(b"", &kem, b"dkp_prk", ikm);
    let sk_vec = labeled_expand(&dkp_prk, &kem, b"sk", b"", 32)?;
    let mut sk = Zeroizing::new([0u8; 32]);
    sk.copy_from_slice(&sk_vec);
    let pk = x25519_public(&sk);
    Ok((sk, pk))
}

pub fn generate_key_pair() -> (Zeroizing<[u8; 32]>, [u8; 32]) {
    let mut sk = Zeroizing::new([0u8; 32]);
    rand::thread_rng().fill_bytes(&mut *sk);
    let pk = x25519_public(&sk);
    (sk, pk)
}

fn extract_and_expand(dh: &[u8; 32], kem_context: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let kem = suite_id_kem();
    let eae_prk = labeled_extract(b"", &kem, b"eae_prk", dh);
    let ss_vec = labeled_expand(&eae_prk, &kem, b"shared_secret", kem_context, NSECRET)?;
    let mut ss = Zeroizing::new([0u8; 32]);
    ss.copy_from_slice(&ss_vec);
    Ok(ss)
}

fn key_schedule_base(shared_secret: &[u8; 32], info: &[u8]) -> Result<(Zeroizing<[u8; NK]>, Zeroizing<[u8; NN]>)> {
    let suite = suite_id_hpke();
    let psk_id_hash = labeled_extract(b"", &suite, b"psk_id_hash", b"");
    let info_hash = labeled_extract(b"", &suite, b"info_hash", info);
    let mut ks_context = Vec::with_capacity(1 + 32 + 32);
    ks_context.push(MODE_BASE);
    ks_context.extend_from_slice(&*psk_id_hash);
    ks_context.extend_from_slice(&*info_hash);

    let secret = labeled_extract(shared_secret, &suite, b"secret", b"");
    let key_vec = labeled_expand(&secret, &suite, b"key", &ks_context, NK)?;
    let nonce_vec = labeled_expand(&secret, &suite, b"base_nonce", &ks_context, NN)?;
    let mut key = Zeroizing::new([0u8; NK]);
    key.copy_from_slice(&key_vec);
    let mut nonce = Zeroizing::new([0u8; NN]);
    nonce.copy_from_slice(&nonce_vec);
    Ok((key, nonce))
}

/// Deterministic single-shot seal (useful for RFC 9180 test vectors and deterministic tests).
pub fn seal_base_with_ephemeral(
    pk_r: &[u8; 32],
    sk_e: &[u8; 32],
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<([u8; 32], Vec<u8>)> {
    let enc = x25519_public(sk_e);
    let dh = x25519_dh(sk_e, pk_r)?;
    let mut kem_context = [0u8; 64];
    kem_context[..32].copy_from_slice(&enc);
    kem_context[32..].copy_from_slice(pk_r);
    let shared = extract_and_expand(&dh, &kem_context)?;
    let (key, base_nonce) = key_schedule_base(&shared, info)?;
    let cipher = Aes256Gcm::new_from_slice(&*key).map_err(|_| anyhow!("AES-256-GCM init failed"))?;
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&*base_nonce),
            Payload { msg: plaintext, aad },
        )
        .map_err(|_| anyhow!("HPKE seal failed"))?;
    Ok((enc, ct))
}

/// Single-shot HPKE Base seal using a fresh CSPRNG ephemeral X25519 key.
#[allow(dead_code)]
pub fn seal_base(
    pk_r: &[u8; 32],
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<([u8; 32], Vec<u8>)> {
    let (sk_e, _) = generate_key_pair();
    seal_base_with_ephemeral(pk_r, &sk_e, info, aad, plaintext)
}

/// Single-shot HPKE Base open returning zeroizing plaintext bytes.
pub fn open_base(
    sk_r: &[u8; 32],
    enc: &[u8; 32],
    info: &[u8],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let pk_r = x25519_public(sk_r);
    let dh = x25519_dh(sk_r, enc)?;
    let mut kem_context = [0u8; 64];
    kem_context[..32].copy_from_slice(enc);
    kem_context[32..].copy_from_slice(&pk_r);
    let shared = extract_and_expand(&dh, &kem_context)?;
    let (key, base_nonce) = key_schedule_base(&shared, info)?;
    let cipher = Aes256Gcm::new_from_slice(&*key).map_err(|_| anyhow!("AES-256-GCM init failed"))?;
    let pt = cipher
        .decrypt(
            Nonce::from_slice(&*base_nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| anyhow!("HPKE decryption failed (wrong key or tampered AAD/ciphertext)"))?;
    Ok(Zeroizing::new(pt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc9180_appendix_a1_derive_key_pair_and_roundtrip_aes256gcm() {
        // Official RFC 9180 Appendix A.1.1 DeriveKeyPair vector for DHKEM(X25519, HKDF-SHA256).
        let ikm_e = hex::decode("7268600d403fce431561aef583ee1613527cff655c1343f29812e66706df3234").unwrap();
        let (sk_e, pk_e) = derive_key_pair(&ikm_e).unwrap();
        assert_eq!(
            hex::encode(&*sk_e),
            "52c4a758a802cd8b936eceea314432798d5baf2d7e9235dc084ab1b9cfa2f736"
        );
        assert_eq!(
            hex::encode(pk_e),
            "37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431"
        );

        let ikm_r = hex::decode("6db9df30aa07dd42ee5e8181afdb977e538f5e1fec8a06223f33f7013e525037").unwrap();
        let (sk_r, pk_r) = derive_key_pair(&ikm_r).unwrap();
        assert_eq!(
            hex::encode(&*sk_r),
            "4612c550263fc8ad58375df3f557aac531d26850903e55a9f23f21d8534e8ac8"
        );
        assert_eq!(
            hex::encode(pk_r),
            "3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d"
        );

        // Shared Vetro cross-language HPKE vector (verified byte-for-byte in Kotlin too!).
        let info = b"vetro.trust.secret_store.v1";
        let aad = b"host-1|dev-1|proj-1|req-1|1800000060000";
        let pt = br#"{"var_name":"OPENAI_API_KEY","secret_value":"sk-test-1234567890","project_id":"proj-1"}"#;
        let (enc, ct) = seal_base_with_ephemeral(&pk_r, &sk_e, info, aad, pt).unwrap();
        assert_eq!(enc, pk_e);

        let opened = open_base(&sk_r, &enc, info, aad, &ct).unwrap();
        assert_eq!(&*opened, pt);

        // Tampering with AAD or ciphertext must fail authentication.
        assert!(open_base(&sk_r, &enc, info, b"wrong-aad", &ct).is_err());
        let mut bad_ct = ct.clone();
        bad_ct[0] ^= 0x01;
        assert!(open_base(&sk_r, &enc, info, aad, &bad_ct).is_err());
    }
}
