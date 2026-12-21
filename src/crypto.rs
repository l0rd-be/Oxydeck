//! Encryption of instance secrets at rest (ChaCha20-Poly1305, random nonce as a prefix).
use anyhow::{Result, anyhow};
use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit,
    aead::{Aead, Nonce},
};

use crate::i18n::msg;

pub struct Cipher(ChaCha20Poly1305);

const NONCE_LEN: usize = 12;

impl Cipher {
    pub fn new(key: &[u8; 32]) -> Self {
        Cipher(ChaCha20Poly1305::new(key.into()))
    }

    pub fn seal(&self, plain: &str) -> Vec<u8> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).expect("random generator unavailable");
        let mut out = nonce.to_vec();
        let ct = self.0.encrypt(&Nonce::<ChaCha20Poly1305>::from(nonce), plain.as_bytes()).expect("encryption");
        out.extend(ct);
        out
    }

    pub fn open(&self, sealed: &[u8]) -> Result<String> {
        if sealed.len() < NONCE_LEN {
            return Err(anyhow!(msg!("encrypted secret too short")));
        }
        let (nonce, ct) = sealed.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into()?;
        let plain = self
            .0
            .decrypt(&Nonce::<ChaCha20Poly1305>::from(nonce), ct)
            .map_err(|_| anyhow!(msg!("can't decrypt the secret (did OXYDECK_SECRET_KEY change?)")))?;
        Ok(String::from_utf8(plain)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let c = Cipher::new(&[3; 32]);
        let sealed = c.seal("ma-cle-api");
        assert_ne!(&sealed[NONCE_LEN..], b"ma-cle-api");
        assert_eq!(c.open(&sealed).unwrap(), "ma-cle-api");
    }

    #[test]
    fn wrong_key_fails() {
        let sealed = Cipher::new(&[3; 32]).seal("x");
        assert!(Cipher::new(&[4; 32]).open(&sealed).is_err());
    }
}
