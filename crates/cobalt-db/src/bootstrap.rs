//! First-run construction (`design/09_runtime_spec.md` §1.2).
//!
//! On the very first start there is no organization, no user and nobody who
//! could create one. cobalt therefore builds the fixed 「管理者」 organization
//! and a single administrator inside it, marked as holding a temporary
//! password so the first thing that administrator does is replace it (S-01-2).
//!
//! Nothing is written to the web storage here: the root is not configured yet
//! at this point. The organization directory and the administrator's personal
//! area are created by the startup reconciliation once the root has been set
//! (§1.1 step 5).

use chrono::Utc;
use cobalt_core::ids::{AffiliationId, OrganizationId, UserId};
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::org::{Affiliation, Organization, User};
use cobalt_core::models::system::{AuditCategory, AuditResult};
use tracing::{info, warn};

use crate::audit::NewAuditEntry;
use crate::credentials::generate_temporary_password;
use crate::error::DbResult;
use crate::store::Db;

/// Name of the fixed organization whose members administer everything
/// (`design/01_requirements.md` §6).
pub const SYSTEM_ADMIN_ORG_NAME: &str = "管理者";

/// Identity of the administrator to create, supplied by the operator through
/// the environment. Anything absent is filled in with a default.
#[derive(Debug, Clone, Default)]
pub struct InitialAdmin {
    /// Mail address, which doubles as a login identifier.
    pub email: Option<String>,
    pub family_name: Option<String>,
    pub given_name: Option<String>,
    /// When absent, a temporary password is generated and returned once.
    pub password: Option<String>,
}

/// What the first-run check decided.
#[derive(Debug, Clone)]
pub enum BootstrapOutcome {
    /// The 「管理者」 organization was already there; nothing was written.
    AlreadyInitialized,
    /// A fresh instance was built.
    Created {
        organization: OrganizationId,
        user: UserId,
        /// Present only when cobalt generated the password. It is shown once,
        /// in the startup log, and never stored in the clear.
        temporary_password: Option<String>,
    },
}

impl Db {
    /// Build the 「管理者」 organization and its first member when they are
    /// missing.
    ///
    /// Safe to call on every start: a lock serialises concurrent callers and
    /// the check runs inside it, so two starts cannot both decide the
    /// organization is absent.
    ///
    /// # Errors
    /// Propagates a database, hashing or serialisation failure.
    pub async fn bootstrap(&self, admin: &InitialAdmin) -> DbResult<BootstrapOutcome> {
        let _guard = self.bootstrap_lock.lock().await;

        if self.system_admin_organization().await?.is_some() {
            return Ok(BootstrapOutcome::AlreadyInitialized);
        }

        let now = Utc::now();
        let system = ActorRef::System;

        let organization = Organization {
            id: OrganizationId::generate(),
            name: SYSTEM_ADMIN_ORG_NAME.to_string(),
            mailing_list: None,
            is_system_admin_org: true,
            storage_quota_bytes: None,
            meta: Meta::created(system.clone(), now),
            working_hours: cobalt_core::models::org::WorkingHours::default(),
        };
        self.create_organization(&organization).await?;

        let email = admin
            .email
            .clone()
            .unwrap_or_else(|| "admin@example.invalid".to_string());
        let user = User {
            id: UserId::generate(),
            family_name: admin
                .family_name
                .clone()
                .unwrap_or_else(|| "システム".to_string()),
            given_name: admin
                .given_name
                .clone()
                .unwrap_or_else(|| "管理者".to_string()),
            title: None,
            email,
            extra_info: None,
            locale_timezone: None,
            meta: Meta::created(system.clone(), now),
        };
        self.create_user(&user).await?;

        let affiliation = Affiliation {
            id: AffiliationId::generate(),
            user: user.id.clone(),
            organization: organization.id.clone(),
            department: None,
            is_primary: true,
            meta: Meta::created(system.clone(), now),
        };
        self.create_affiliation(&affiliation).await?;

        // A supplied password still forces a change: the operator typed it into
        // an environment variable, so it is a temporary secret either way.
        let generated = admin.password.is_none();
        let password = admin
            .password
            .clone()
            .unwrap_or_else(generate_temporary_password);
        self.set_password(&user.id, &password, true, system).await?;

        // Leave `setup_completed` false: the initial setup finishes when the
        // storage root is configured (§1.2 step 5).
        self.system_setting().await?;

        self.append_audit(
            NewAuditEntry::success(AuditCategory::SystemSetting, "bootstrap", "システム")
                .on("organization", organization.id.as_str(), &organization.name)
                .detail("初期構築: 「管理者」組織と初期管理ユーザを作成しました"),
        )
        .await?;

        info!(
            organization = %organization.id,
            user = %user.id,
            email = %user.email,
            "初期構築を実行しました"
        );
        if generated {
            // Shown once, deliberately, because there is no other way for the
            // operator to get in (§1.2 step 2).
            warn!(
                user = %user.id,
                "初期管理ユーザの仮パスワード: {password}（初回ログイン後に変更してください）"
            );
        }

        Ok(BootstrapOutcome::Created {
            organization: organization.id,
            user: user.id,
            temporary_password: generated.then_some(password),
        })
    }

    /// Refuse to leave the 「管理者」 organization without a member
    /// (`design/07_data_model.md` §3.1, `design/08_authz.md` §2.1).
    ///
    /// # Errors
    /// [`DbError::Domain`](crate::DbError::Domain) with
    /// 「「管理者」組織のメンバーを0人にすることはできません」 when `leaving`
    /// is the last one.
    pub async fn ensure_system_admin_remains(&self, leaving: &UserId) -> DbResult<()> {
        let Some(organization) = self.system_admin_organization().await? else {
            return Ok(());
        };
        let affiliations = self
            .list_affiliations_of_organization(&organization.id)
            .await?;
        let mut remaining = 0;
        for affiliation in affiliations {
            if affiliation.user == *leaving {
                continue;
            }
            if self
                .find_user(&affiliation.user)
                .await?
                .is_some_and(|user| user.meta.is_active())
            {
                remaining += 1;
            }
        }
        if remaining == 0 {
            return Err(crate::DbError::conflict(
                cobalt_core::messages::LAST_SYSTEM_ADMIN,
            ));
        }
        Ok(())
    }

    /// Record a login attempt (`design/09_runtime_spec.md` §9). The identifier
    /// is kept; the password never is.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn record_login_attempt(
        &self,
        identifier: &str,
        user: Option<&UserId>,
        succeeded: bool,
        remote_addr: Option<String>,
    ) -> DbResult<()> {
        let mut entry = NewAuditEntry {
            actor: user.cloned(),
            actor_label: identifier.to_string(),
            category: AuditCategory::Login,
            action: "login".to_string(),
            target_kind: None,
            target: None,
            target_label: None,
            result: if succeeded {
                AuditResult::Success
            } else {
                AuditResult::Failure
            },
            detail: None,
            remote_addr,
        };
        if let Some(user) = user {
            entry.target_kind = Some("user".to_string());
            entry.target = Some(user.as_str().to_string());
        }
        self.append_audit(entry).await?;
        Ok(())
    }
}
