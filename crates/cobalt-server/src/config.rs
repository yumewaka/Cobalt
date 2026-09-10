//! What the process needs before the database is open.
//!
//! `design/05_non_functional.md` §8 keeps configuration in the settings screen
//! and the database; only what is needed to *reach* those — the data
//! directory and the encryption key — comes from the environment.

use std::path::PathBuf;

/// Where the embedded database lives.
const ENV_DATA_DIR: &str = "COBALT_DATA_DIR";
/// The key that protects the secrets held at rest.
const ENV_ENCRYPTION_KEY: &str = "COBALT_ENCRYPTION_KEY";
/// Address to listen on.
const ENV_BIND: &str = "COBALT_BIND";
/// Web storage root, until the initial setup screen can name one.
const ENV_STORAGE_ROOT: &str = "COBALT_STORAGE_ROOT";
/// Identity of the administrator built on the very first start.
const ENV_ADMIN_EMAIL: &str = "COBALT_ADMIN_EMAIL";
const ENV_ADMIN_PASSWORD: &str = "COBALT_ADMIN_PASSWORD";
const ENV_ADMIN_FAMILY_NAME: &str = "COBALT_ADMIN_FAMILY_NAME";
const ENV_ADMIN_GIVEN_NAME: &str = "COBALT_ADMIN_GIVEN_NAME";

/// The placeholder values shipped in the manifests and the documentation.
///
/// `deploy/k8s/README.md` promised that the default would not start, and it
/// did start — the value is not empty, only meaningless (改善計画 2026-09-10
/// P1). Checking here makes the promise true in code rather than in prose.
const PLACEHOLDER_KEYS: [&str; 4] = ["置き換えること", "changeme", "...", "CHANGE_ME"];

/// Whether this is one of the values the operator was told to replace.
fn is_placeholder(value: &str) -> bool {
    let trimmed = value.trim();
    PLACEHOLDER_KEYS
        .iter()
        .any(|candidate| trimmed.eq_ignore_ascii_case(candidate))
}

/// Startup configuration read from the environment.
#[derive(Debug, Clone)]
pub struct BootConfig {
    pub data_dir: PathBuf,
    /// Present or the process refuses to start
    /// (`design/09_runtime_spec.md` §1.1 step 1).
    pub encryption_key: String,
    pub bind: String,
    /// Where the web storage lives, when the operator supplies it here.
    ///
    /// The setting belongs to the initial setup screen (S-14-5,
    /// `design/09_runtime_spec.md` §1.2), which is part of F-14 and not built
    /// yet. Until it is, this fills the gap: it is written into the system
    /// settings on the first start that finds them empty, and ignored
    /// afterwards, so the screen will take over cleanly.
    pub storage_root: Option<PathBuf>,
    pub admin: cobalt_db::InitialAdmin,
}

impl BootConfig {
    /// Read the environment.
    ///
    /// # Errors
    /// When the encryption key is absent: without it the secrets kept at rest
    /// cannot be read, and starting anyway would silently disable mail, SSO
    /// and push (`design/05_non_functional.md` §6.1).
    pub fn from_env() -> anyhow::Result<Self> {
        let encryption_key = std::env::var(ENV_ENCRYPTION_KEY).map_err(|_| {
            anyhow::anyhow!(
                "環境変数 {ENV_ENCRYPTION_KEY} が設定されていません。\
                 暗号化鍵が無い状態では起動できません（05_non_functional §6.1）"
            )
        })?;
        if encryption_key.trim().is_empty() {
            anyhow::bail!("環境変数 {ENV_ENCRYPTION_KEY} が空です");
        }
        if is_placeholder(&encryption_key) {
            anyhow::bail!(
                "環境変数 {ENV_ENCRYPTION_KEY} が雛形の値のままです。\n\
                 `deploy/k8s/secret.example.yaml` は雛形であり、そのまま配ると\n\
                 保存済みの秘密を守れません。次で作ってください:\n\
                 \n\
                   kubectl create secret generic cobalt-secrets -n cobalt --from-literal={ENV_ENCRYPTION_KEY}=\"$(openssl rand -base64 32)\""
            );
        }

        Ok(Self {
            data_dir: std::env::var(ENV_DATA_DIR)
                .unwrap_or_else(|_| "data/cobalt-db".to_string())
                .into(),
            encryption_key,
            bind: std::env::var(ENV_BIND).unwrap_or_else(|_| "0.0.0.0:3000".to_string()),
            storage_root: non_empty(ENV_STORAGE_ROOT).map(PathBuf::from),
            admin: cobalt_db::InitialAdmin {
                email: non_empty(ENV_ADMIN_EMAIL),
                family_name: non_empty(ENV_ADMIN_FAMILY_NAME),
                given_name: non_empty(ENV_ADMIN_GIVEN_NAME),
                password: non_empty(ENV_ADMIN_PASSWORD),
            },
        })
    }
}

/// An environment variable, treating an empty value as absent.
fn non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 雛形の値を弾く。**`deploy/k8s/secret.example.yaml` と対応している。**
    ///
    /// `deploy/k8s/README.md` は「置き換えないと起動しない」と謳っていたが、
    /// 値が空でないだけで通っていた（改善計画 2026-09-10 P1）。文言と実装が
    /// ずれたらここで気づけるようにする。
    #[test]
    fn the_shipped_placeholder_is_refused() {
        assert!(is_placeholder("置き換えること"));
        assert!(is_placeholder("  置き換えること  "));
        assert!(is_placeholder("changeme"));
        assert!(is_placeholder("CHANGEME"));
        assert!(is_placeholder("..."));
    }

    /// 本物の鍵は通す。`openssl rand -base64 32` の形。
    #[test]
    fn a_real_key_passes() {
        assert!(!is_placeholder(
            "Zt7Qk9wX2mL4pR8vN1cH6yJ3bF5sA0dG7uT2eI4oK8w="
        ));
        assert!(!is_placeholder("置き換えることにした鍵"));
    }
}
