//! Local passwords and the login attempt rules
//! (`design/07_data_model.md` §3.6, `design/09_runtime_spec.md` §9).

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use chrono::{DateTime, Duration, Utc};
use cobalt_core::ids::UserId;
use cobalt_core::models::auth::LocalCredential;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::org::User;

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, SELECT_ID};
use crate::store::Db;

/// Alphabet of a generated temporary password: unambiguous characters only,
/// since it is read off a screen and typed by hand
/// (`design/09_runtime_spec.md` §1.2).
const TEMPORARY_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// Length of a generated temporary password. Comfortably above the 12-character
/// default minimum of `design/05_non_functional.md` §6.2.
const TEMPORARY_LENGTH: usize = 16;

/// How a login attempt ended.
///
/// [`LoginOutcome::Invalid`] deliberately covers "no such user", "wrong
/// password" and "the account is disabled" alike: the screen must not let the
/// two be told apart (`design/screen_login.md` §7).
#[derive(Debug, Clone)]
pub enum LoginOutcome {
    /// Authenticated. `must_change` carries the S-01-2 requirement.
    Success { user: Box<User>, must_change: bool },
    /// Rejected, for a reason the caller must not disclose.
    Invalid,
    /// Too many consecutive failures; locked until the given moment.
    Locked { until: DateTime<Utc> },
}

/// Hash a password with the default argon2 parameters.
fn hash_password(password: &str) -> DbResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| DbError::PasswordHash(error.to_string()))
}

/// Spend roughly the time a real verification would, so a missing user and a
/// wrong password cannot be told apart by how long the answer takes.
fn absorb_timing(password: &str) {
    let salt = SaltString::generate(&mut OsRng);
    let _ = Argon2::default().hash_password(password.as_bytes(), &salt);
}

/// Generate a temporary password to hand to the user once
/// (`design/09_runtime_spec.md` §1.2, §3.1). It is shown a single time and
/// never stored in the clear.
pub fn generate_temporary_password() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..TEMPORARY_LENGTH)
        .map(|_| char::from(TEMPORARY_ALPHABET[rng.gen_range(0..TEMPORARY_ALPHABET.len())]))
        .collect()
}

impl Db {
    /// Fetch one user's local credential.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_credential(&self, user: &UserId) -> DbResult<Option<LocalCredential>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('local_credential', $key)"
            ))
            .bind(("key", user.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Write a credential, keyed by its user.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_credential(&self, credential: &LocalCredential) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('local_credential', $key) CONTENT $body")
            .bind(("key", credential.user.as_str().to_string()))
            .bind(("body", content_of(credential)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Set a user's password, clearing any lock and failure count.
    ///
    /// `must_change` marks a temporary password, which forces S-01-2 at the
    /// next login.
    ///
    /// # Errors
    /// [`DbError::PasswordHash`] when hashing fails, or a database failure.
    pub async fn set_password(
        &self,
        user: &UserId,
        password: &str,
        must_change: bool,
        actor: ActorRef,
    ) -> DbResult<()> {
        let now = Utc::now();
        let hash = hash_password(password)?;
        let credential = match self.find_credential(user).await? {
            Some(mut existing) => {
                existing.password_hash = hash;
                existing.must_change = must_change;
                existing.failed_attempts = 0;
                existing.locked_until = None;
                existing.password_updated_at = now;
                existing.meta.touch(actor, now);
                existing
            }
            None => LocalCredential {
                user: user.clone(),
                password_hash: hash,
                must_change,
                failed_attempts: 0,
                locked_until: None,
                password_updated_at: now,
                meta: Meta::created(actor, now),
            },
        };
        self.save_credential(&credential).await
    }

    /// Verify a password without touching the failure counters. Used by the
    /// forced-change screen, which must compare against the current password
    /// (`design/screen_login.md` E-01-13).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn password_matches(&self, user: &UserId, password: &str) -> DbResult<bool> {
        let Some(credential) = self.find_credential(user).await? else {
            return Ok(false);
        };
        Ok(verify(&credential.password_hash, password))
    }

    /// Run a local login attempt, applying the lockout policy of
    /// `design/05_non_functional.md` §6.2.
    ///
    /// # Errors
    /// Propagates a database failure. A rejected attempt is an outcome, not an
    /// error.
    pub async fn attempt_local_login(
        &self,
        identifier: &str,
        password: &str,
    ) -> DbResult<LoginOutcome> {
        let setting = self.system_setting().await?;
        let now = Utc::now();

        let Some(user) = self.find_user_by_identifier(identifier).await? else {
            absorb_timing(password);
            return Ok(LoginOutcome::Invalid);
        };
        if !user.meta.is_active() {
            absorb_timing(password);
            return Ok(LoginOutcome::Invalid);
        }
        let Some(mut credential) = self.find_credential(&user.id).await? else {
            absorb_timing(password);
            return Ok(LoginOutcome::Invalid);
        };
        if credential.is_locked_at(now) {
            let until = credential.locked_until.unwrap_or(now);
            return Ok(LoginOutcome::Locked { until });
        }

        if !verify(&credential.password_hash, password) {
            credential.failed_attempts += 1;
            if credential.failed_attempts >= setting.login_attempt_limit {
                credential.locked_until =
                    Some(now + Duration::minutes(i64::from(setting.login_lock_minutes)));
                credential.failed_attempts = 0;
            }
            credential.meta.touch(ActorRef::System, now);
            self.save_credential(&credential).await?;
            return match credential.locked_until {
                Some(until) if until > now => Ok(LoginOutcome::Locked { until }),
                _ => Ok(LoginOutcome::Invalid),
            };
        }

        if credential.failed_attempts != 0 || credential.locked_until.is_some() {
            credential.failed_attempts = 0;
            credential.locked_until = None;
            credential.meta.touch(ActorRef::System, now);
            self.save_credential(&credential).await?;
        }
        let must_change = credential.must_change;
        Ok(LoginOutcome::Success {
            user: Box::new(user),
            must_change,
        })
    }
}

/// Whether `password` matches `stored`, treating an unparsable hash as a
/// mismatch rather than an error.
fn verify(stored: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(stored) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_verifies_only_against_its_own_password() {
        let hash = hash_password("Passw0rdPassw0rd").expect("hash");
        assert!(verify(&hash, "Passw0rdPassw0rd"));
        assert!(!verify(&hash, "Passw0rdPassw0rE"));
    }

    #[test]
    fn a_corrupt_hash_is_a_mismatch_not_a_crash() {
        assert!(!verify("not-a-hash", "anything"));
    }

    #[test]
    fn a_temporary_password_avoids_ambiguous_characters() {
        for _ in 0..100 {
            let password = generate_temporary_password();
            assert_eq!(password.chars().count(), TEMPORARY_LENGTH);
            assert!(!password.contains(['l', 'I', 'O', '0', '1']));
        }
    }
}
