//! Credentials of connected pages, sealed before they reach the database (ADR-030): a copy of the database, or of a
//! backup, gives no token without CHANNEL_SECRET_KEY, which lives only in the environment of the API and the worker.
//!
//! AES-256-GCM. A sealed value is `version (1) || nonce (12) || ciphertext + tag`. The page's channel id is the
//! associated data: a value moved to another page's row does not open.

use std::fmt;

use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload},
};
use anyhow::{Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;

/// The key of `CHANNEL_SECRET_KEY`: 32 random bytes in base64 (`openssl rand -base64 32`). Never printed.
#[derive(Clone)]
pub struct SecretKey(Key<Aes256Gcm>);

impl SecretKey {
    pub fn from_base64(raw: &str) -> Result<Self> {
        let bytes = STANDARD
            .decode(raw.trim())
            .map_err(|_| anyhow!("CHANNEL_SECRET_KEY must be base64 (openssl rand -base64 32)"))?;
        if bytes.len() != 32 {
            bail!(
                "CHANNEL_SECRET_KEY must be 32 bytes, got {} (openssl rand -base64 32)",
                bytes.len()
            );
        }
        Ok(Self(*Key::<Aes256Gcm>::from_slice(&bytes)))
    }

    /// `secret` sealed for the page `channel_id`: a new nonce every time.
    pub fn seal(&self, channel_id: &str, secret: &[u8]) -> Result<Vec<u8>> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let sealed = Aes256Gcm::new(&self.0)
            .encrypt(
                &nonce,
                Payload {
                    msg: secret,
                    aad: channel_id.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("could not seal the credentials"))?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Err when the value was sealed with another key, for another page, or changed since.
    pub fn open(&self, channel_id: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        let Some((&VERSION, rest)) = sealed.split_first() else {
            bail!("credentials of page '{channel_id}' are of an unknown format");
        };
        if rest.len() <= NONCE_LEN {
            bail!("credentials of page '{channel_id}' are cut short");
        }
        let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
        Aes256Gcm::new(&self.0)
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ciphertext,
                    aad: channel_id.as_bytes(),
                },
            )
            .map_err(|_| {
                anyhow!("credentials of page '{channel_id}' do not open: another CHANNEL_SECRET_KEY, or another page's")
            })
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

/// What a connected page signs in with, sealed as JSON in `pages.credentials`. Never printed.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PageCredentials {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

impl PageCredentials {
    pub fn seal(&self, key: &SecretKey, channel_id: &str) -> Result<Vec<u8>> {
        let json = serde_json::to_vec(self).map_err(|_| anyhow!("could not write the credentials"))?;
        key.seal(channel_id, &json)
    }

    pub fn open(key: &SecretKey, channel_id: &str, sealed: &[u8]) -> Result<Self> {
        // The parser's message could quote the token: never pass it on.
        serde_json::from_slice(&key.open(channel_id, sealed)?)
            .map_err(|_| anyhow!("credentials of page '{channel_id}' are not in the expected form"))
    }
}

impl fmt::Debug for PageCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PageCredentials(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> SecretKey {
        SecretKey::from_base64(&STANDARD.encode([byte; 32])).unwrap()
    }

    #[test]
    fn sealed_opens_with_the_same_key_and_page_only() {
        let k = key(7);
        let sealed = k.seal("page-a", b"token-123").unwrap();
        assert_eq!(k.open("page-a", &sealed).unwrap(), b"token-123");
        assert!(k.open("page-b", &sealed).is_err(), "another page");
        assert!(key(8).open("page-a", &sealed).is_err(), "another key");
        assert!(!sealed.windows(9).any(|w| w == b"token-123"), "not in clear");
    }

    #[test]
    fn every_seal_differs() {
        let k = key(1);
        assert_ne!(k.seal("p", b"same").unwrap(), k.seal("p", b"same").unwrap());
    }

    #[test]
    fn changed_or_cut_values_are_refused() {
        let k = key(3);
        let mut sealed = k.seal("p", b"secret").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(k.open("p", &sealed).is_err());
        assert!(k.open("p", &sealed[..5]).is_err());
        assert!(k.open("p", &[]).is_err());
        assert!(k.open("p", &[9, 0, 0]).is_err(), "unknown version");
    }

    #[test]
    fn page_credentials_round_trip_and_never_print() {
        let k = key(5);
        let c = PageCredentials {
            access_token: "at-1".into(),
            refresh_token: None,
        };
        let sealed = c.seal(&k, "oa-1").unwrap();
        assert!(PageCredentials::open(&k, "oa-1", &sealed).unwrap() == c);
        assert!(PageCredentials::open(&k, "oa-2", &sealed).is_err());
        let not_json = k.seal("oa-1", b"at-1").unwrap();
        let e = PageCredentials::open(&k, "oa-1", &not_json).unwrap_err().to_string();
        assert!(!e.contains("at-1"), "{e}");
        assert_eq!(format!("{c:?}"), "PageCredentials(..)");
    }

    #[test]
    fn a_key_must_be_32_bytes_of_base64() {
        assert!(SecretKey::from_base64("not base64!").is_err());
        assert!(SecretKey::from_base64(&STANDARD.encode([0u8; 16])).is_err());
        assert!(SecretKey::from_base64(&format!(" {} ", STANDARD.encode([0u8; 32]))).is_ok());
        assert_eq!(format!("{:?}", key(1)), "SecretKey(..)");
    }
}
