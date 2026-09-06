//! The password policy (`design/05_non_functional.md` §6.2).
//!
//! Length and character classes are configurable from the system settings
//! screen, so the rule is evaluated against the stored policy rather than
//! against constants. Only the check lives here — hashing belongs to the
//! server-side database layer.

use crate::error::{CoreError, CoreResult};
use crate::messages;
use crate::models::system::PasswordRequirements;

/// Upper bound on a password, matching the settable range of the minimum.
pub const PASSWORD_MAX: usize = 128;

/// Check a new password against the policy.
///
/// # Errors
/// [`CoreError::Validation`] carrying 「パスワードは<n>文字以上で、…を含む必要
/// があります」 when a rule is unmet.
pub fn check_password(
    field: &str,
    password: &str,
    min_length: usize,
    requirements: &PasswordRequirements,
) -> CoreResult<()> {
    let fail = || {
        CoreError::validation(
            field,
            messages::password_policy(min_length, &requirements.describe()),
        )
    };

    let length = password.chars().count();
    if length < min_length || length > PASSWORD_MAX {
        return Err(fail());
    }
    if requirements.uppercase && !password.chars().any(|c| c.is_ascii_uppercase()) {
        return Err(fail());
    }
    if requirements.lowercase && !password.chars().any(|c| c.is_ascii_lowercase()) {
        return Err(fail());
    }
    if requirements.digit && !password.chars().any(|c| c.is_ascii_digit()) {
        return Err(fail());
    }
    if requirements.symbol && !password.chars().any(|c| c.is_ascii_punctuation()) {
        return Err(fail());
    }
    Ok(())
}

/// Check that a replacement password differs from the current one.
///
/// # Errors
/// [`CoreError::Validation`] with
/// 「新しいパスワードは現在のものと異なる必要があります」.
pub fn check_password_changed(field: &str, current: &str, new: &str) -> CoreResult<()> {
    if current == new {
        return Err(CoreError::validation(field, messages::PASSWORD_UNCHANGED));
    }
    Ok(())
}

/// Check that the confirmation field matches.
///
/// # Errors
/// [`CoreError::Validation`] with 「新しいパスワードが一致しません」.
pub fn check_confirmation(field: &str, password: &str, confirmation: &str) -> CoreResult<()> {
    if password != confirmation {
        return Err(CoreError::validation(field, messages::PASSWORD_MISMATCH));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_policy() -> PasswordRequirements {
        PasswordRequirements::default()
    }

    #[test]
    fn the_default_policy_wants_twelve_mixed_characters() {
        assert!(check_password("pw", "Passw0rdPassw0rd", 12, &default_policy()).is_ok());
        assert!(check_password("pw", "Passw0rd", 12, &default_policy()).is_err());
        assert!(check_password("pw", "passw0rdpassw0rd", 12, &default_policy()).is_err());
        assert!(check_password("pw", "PASSW0RDPASSW0RD", 12, &default_policy()).is_err());
        assert!(check_password("pw", "PasswordPassword", 12, &default_policy()).is_err());
    }

    #[test]
    fn the_message_quotes_the_configured_minimum() {
        let err = check_password("pw", "short", 16, &default_policy()).unwrap_err();
        assert!(err.to_string().contains("16文字以上"));
    }

    #[test]
    fn a_symbol_is_only_required_when_the_policy_says_so() {
        let requirements = PasswordRequirements {
            symbol: true,
            ..default_policy()
        };
        assert!(check_password("pw", "Passw0rdPassw0rd", 12, &requirements).is_err());
        assert!(check_password("pw", "Passw0rdPassw0rd!", 12, &requirements).is_ok());
    }

    #[test]
    fn reusing_the_current_password_is_refused() {
        assert!(check_password_changed("pw", "same", "same").is_err());
        assert!(check_password_changed("pw", "old", "new").is_ok());
    }

    #[test]
    fn the_confirmation_must_match() {
        assert!(check_confirmation("pw", "a", "b").is_err());
        assert!(check_confirmation("pw", "a", "a").is_ok());
    }
}
