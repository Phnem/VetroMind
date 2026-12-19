//! End-to-end encryption for the Cloudflare route. The Worker only ever sees ciphertext frames.
//!
//! Session key = HKDF-SHA256(psk, salt = clientNonce || hostNonce). Each direction has its own nonce space and a strict
//! frame counter, so a relay that replays, drops, duplicates or reorders frames makes decryption fail instead of
//! being accepted.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{anyhow, Result};
use hkdf::Hkdf;
use sha2::Sha256;

pub const NONCE_LEN: usize = 16;
const DIR_CLIENT_TO_HOST: u8 = 1;
const DIR_HOST_TO_CLIENT: u8 = 2;

/// Encrypts the frames this side sends.
pub struct Sealer {
    aead: Aes256Gcm,
    dir: u8,
    ctr: u64,
}

/// Verifies and decrypts the frames the other side sent, in order.
pub struct Opener {
    aead: Aes256Gcm,
    dir: u8,
    ctr: u64,
}

pub struct Cipher {
    pub sealer: Sealer,
    pub opener: Opener,
}

fn nonce(dir: u8, ctr: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[0] = dir;
    n[4..].copy_from_slice(&ctr.to_be_bytes());
    n
}

impl Sealer {
    pub fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let n = nonce(self.dir, self.ctr);
        self.ctr += 1;
        self.aead
            .encrypt(Nonce::from_slice(&n), Payload { msg: plain, aad: &[self.dir] })
            .expect("AES-GCM encryption does not fail for in-memory buffers")
    }
}

impl Opener {
    pub fn open(&mut self, frame: &[u8]) -> Result<Vec<u8>> {
        let n = nonce(self.dir, self.ctr);
        let plain = self
            .aead
            .decrypt(Nonce::from_slice(&n), Payload { msg: frame, aad: &[self.dir] })
            .map_err(|_| anyhow!("relay frame failed authentication (replayed, reordered or forged)"))?;
        self.ctr += 1;
        Ok(plain)
    }
}

impl Cipher {
    pub fn new(psk: &[u8; 32], client_nonce: &[u8], host_nonce: &[u8], is_host: bool) -> Self {
        let mut salt = Vec::with_capacity(client_nonce.len() + host_nonce.len());
        salt.extend_from_slice(client_nonce);
        salt.extend_from_slice(host_nonce);
        let mut key = [0u8; 32];
        Hkdf::<Sha256>::new(Some(&salt), psk)
            .expand(b"vetro-tunnel-v1", &mut key)
            .expect("32 bytes is a valid HKDF output length");
        let (send_dir, recv_dir) = if is_host {
            (DIR_HOST_TO_CLIENT, DIR_CLIENT_TO_HOST)
        } else {
            (DIR_CLIENT_TO_HOST, DIR_HOST_TO_CLIENT)
        };
        let aead = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
        Self {
            sealer: Sealer { aead: aead.clone(), dir: send_dir, ctr: 0 },
            opener: Opener { aead, dir: recv_dir, ctr: 0 },
        }
    }

    pub fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        self.sealer.seal(plain)
    }

    pub fn open(&mut self, frame: &[u8]) -> Result<Vec<u8>> {
        self.opener.open(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Cipher, Cipher) {
        let psk = [7u8; 32];
        let (c, h) = ([1u8; NONCE_LEN], [2u8; NONCE_LEN]);
        (Cipher::new(&psk, &c, &h, false), Cipher::new(&psk, &c, &h, true))
    }

    #[test]
    fn roundtrip_both_directions() {
        let (mut client, mut host) = pair();
        let a = client.seal(b"GET /api/v1/health");
        assert_eq!(host.open(&a).unwrap(), b"GET /api/v1/health");
        let b = host.seal(b"200 OK");
        assert_eq!(client.open(&b).unwrap(), b"200 OK");
    }

    #[test]
    fn replay_reorder_and_wrong_direction_are_rejected() {
        let (mut client, mut host) = pair();
        let first = client.seal(b"one");
        let second = client.seal(b"two");
        assert!(host.open(&second).is_err(), "frame 1 before frame 0 must fail");
        assert_eq!(host.open(&first).unwrap(), b"one");
        assert!(host.open(&first).is_err(), "replayed frame must fail");
        assert_eq!(host.open(&second).unwrap(), b"two");
        // A frame the host produced is not valid input for the host itself (reflection).
        let mut host2 = pair().1;
        let echo = host2.seal(b"x");
        assert!(host2.open(&echo).is_err());
    }

    #[test]
    fn wrong_key_or_tampering_fails() {
        let (mut client, _) = pair();
        let mut other = Cipher::new(&[9u8; 32], &[1u8; NONCE_LEN], &[2u8; NONCE_LEN], true);
        let mut frame = client.seal(b"secret");
        assert!(other.open(&frame).is_err());
        let (_, mut host) = pair();
        let last = frame.len() - 1;
        frame[last] ^= 1;
        assert!(host.open(&frame).is_err());
    }
}
