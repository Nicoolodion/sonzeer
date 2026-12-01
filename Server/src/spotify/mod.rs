//! Spotify: OAuth, encrypted tokens, import and push.

pub mod client;
pub mod import;
pub mod oauth;
pub mod push;

use anyhow::{anyhow, Result};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;

use crate::config::Config;

pub const SCOPES: &str = "user-read-private user-read-email playlist-read-private playlist-read-collaborative playlist-modify-public playlist-modify-private";

fn cipher(cfg: &Config) -> Result<XChaCha20Poly1305> {
    let key = cfg
        .encryption_key
        .ok_or_else(|| anyhow!("SONZZER_ENCRYPTION_KEY is not configured"))?;
    XChaCha20Poly1305::new_from_slice(&key).map_err(|e| anyhow!("invalid encryption key: {e}"))
}

pub fn encrypt(cfg: &Config, plaintext: &[u8]) -> Result<Vec<u8>> {
    let cipher = cipher(cfg)?;
    let mut nonce = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(&nonce), plaintext)
        .map_err(|_| anyhow!("token encryption failed"))?;
    let mut out = Vec::with_capacity(24 + ciphertext.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn decrypt(cfg: &Config, blob: &[u8]) -> Result<Vec<u8>> {
    if blob.len() < 25 {
        return Err(anyhow!("encrypted token is too short"));
    }
    let cipher = cipher(cfg)?;
    let (nonce, ciphertext) = blob.split_at(24);
    cipher
        .decrypt(XNonce::from_slice(nonce), ciphertext)
        .map_err(|_| anyhow!("token decryption failed"))
}
