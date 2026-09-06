//! Encrypting the secrets that have to be usable again
//! (`design/05_non_functional.md` §6.1).
//!
//! A login password is hashed and never recovered; a mail account's connection
//! password is different — the periodic fetch has to present it to the mail
//! server, so it must be stored in a form that can be turned back. That is
//! what this module is for, and it is deliberately the only place that can do
//! it.
//!
//! The key comes from the environment, never from the database, so a copy of
//! the database alone reveals nothing. Without the key the ciphertext stays
//! opaque and the features that need it report themselves unavailable rather
//! than guessing.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use cobalt_core::models::common::EncryptedSecret;
use sha2::{Digest, Sha256};

use crate::error::{DbError, DbResult};

/// Length of the nonce AES-GCM uses, in bytes.
const NONCE_LEN: usize = 12;

/// The cipher that protects the secrets at rest.
///
/// Cloning is cheap and the key never leaves it: there is no accessor, so a
/// caller can encrypt and decrypt but cannot read the key back out.
#[derive(Clone)]
pub struct SecretCipher {
    cipher: Aes256Gcm,
}

impl std::fmt::Debug for SecretCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretCipher(<key withheld>)")
    }
}

impl SecretCipher {
    /// Derive the cipher from the key material supplied to the process.
    ///
    /// The passphrase is hashed to exactly 32 bytes rather than being required
    /// to be 32 bytes long, so an operator may supply a readable phrase. This
    /// is not a password-stretching step and does not need to be: the input is
    /// a machine-held secret from the environment, not something a person
    /// chose and could be guessed.
    pub fn new(key_material: &str) -> Self {
        let digest: [u8; 32] = Sha256::digest(key_material.as_bytes()).into();
        let key = Key::<Aes256Gcm>::from(digest);
        Self {
            cipher: Aes256Gcm::new(&key),
        }
    }

    /// Encrypt `plaintext` into the form stored in the database.
    ///
    /// The nonce is fresh for every call and travels with the ciphertext, so
    /// the same password encrypted twice does not produce the same record.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the cipher refuses, which in practice means
    /// the input is far larger than any secret should be.
    pub fn seal(&self, plaintext: &str) -> DbResult<EncryptedSecret> {
        // A fresh nonce from the OS generator, the same source the
        // identifiers use.
        let mut nonce_bytes = [0_u8; NONCE_LEN];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut nonce_bytes);
        let nonce = Nonce::<aes_gcm::aes::cipher::consts::U12>::from(nonce_bytes);
        let sealed = self
            .cipher
            .encrypt(&nonce, plaintext.as_bytes())
            .map_err(|_| DbError::conflict("秘密情報を暗号化できませんでした"))?;

        let mut carried = Vec::with_capacity(NONCE_LEN + sealed.len());
        carried.extend_from_slice(&nonce_bytes);
        carried.extend_from_slice(&sealed);
        Ok(EncryptedSecret::from_ciphertext(BASE64.encode(carried)))
    }

    /// Recover a secret for use against an external service.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the record was written under a different key,
    /// or has been tampered with — the two are indistinguishable by design,
    /// which is the point of an authenticated cipher.
    pub fn open(&self, secret: &EncryptedSecret) -> DbResult<String> {
        let refuse =
            || DbError::conflict("秘密情報を復号できませんでした。暗号化鍵を確認してください");

        let carried = BASE64.decode(secret.ciphertext()).map_err(|_| refuse())?;
        if carried.len() <= NONCE_LEN {
            return Err(refuse());
        }
        let (nonce, sealed) = carried.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| refuse())?;
        let opened = self
            .cipher
            .decrypt(
                &Nonce::<aes_gcm::aes::cipher::consts::U12>::from(nonce),
                sealed,
            )
            .map_err(|_| refuse())?;
        String::from_utf8(opened).map_err(|_| refuse())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sealed_comes_back() {
        let cipher = SecretCipher::new("test-key");
        let sealed = cipher.seal("s3cret-passphrase").unwrap();
        assert_eq!(cipher.open(&sealed).unwrap(), "s3cret-passphrase");
    }

    #[test]
    fn the_same_secret_does_not_produce_the_same_record() {
        let cipher = SecretCipher::new("test-key");
        let once = cipher.seal("same").unwrap();
        let twice = cipher.seal("same").unwrap();
        assert_ne!(once.ciphertext(), twice.ciphertext());
        // Both still open to the same thing.
        assert_eq!(cipher.open(&once).unwrap(), cipher.open(&twice).unwrap());
    }

    #[test]
    fn another_key_cannot_open_it() {
        let sealed = SecretCipher::new("one-key").seal("secret").unwrap();
        assert!(SecretCipher::new("another-key").open(&sealed).is_err());
    }

    #[test]
    fn a_tampered_record_is_refused_rather_than_half_read() {
        let cipher = SecretCipher::new("test-key");
        let sealed = cipher.seal("secret").unwrap();
        let mut bytes = BASE64.decode(sealed.ciphertext()).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        let tampered = EncryptedSecret::from_ciphertext(BASE64.encode(bytes));
        assert!(cipher.open(&tampered).is_err());
    }

    #[test]
    fn nonsense_is_refused() {
        let cipher = SecretCipher::new("test-key");
        for bad in ["", "not base64 at all!", "c2hvcnQ="] {
            let held = EncryptedSecret::from_ciphertext(bad);
            assert!(cipher.open(&held).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_key_is_never_printed() {
        let shown = format!("{:?}", SecretCipher::new("very-secret-key"));
        assert!(!shown.contains("very-secret-key"), "{shown}");
    }
}
