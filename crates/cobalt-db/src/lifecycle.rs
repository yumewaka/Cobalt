//! Disabling and re-enabling, with the consequences each one carries
//! (`design/09_runtime_spec.md` §3.3).
//!
//! Deletion in cobalt is logical throughout: the record stays so past
//! references keep resolving, and the row is merely taken out of listings,
//! searches and new operations. What differs per type is the fallout —
//! a department releases its people, an organization refuses to strand
//! anyone, a user loses their sessions.

use chrono::Utc;
use cobalt_core::ids::{DepartmentId, OrganizationId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::ActorRef;

use crate::error::{DbError, DbResult};
use crate::organizations::collect_descendants;
use crate::store::Db;

impl Db {
    /// Disable an organization and the departments under it.
    ///
    /// # Errors
    /// [`DbError::Domain`] when a member belongs to no other organization —
    /// that would leave them with no affiliation at all — or when the target is
    /// the 「管理者」 organization, which cannot be removed
    /// (`design/08_authz.md` §2.1).
    pub async fn disable_organization(
        &self,
        organization: &OrganizationId,
        actor: &UserId,
    ) -> DbResult<()> {
        let mut record = self
            .find_organization(organization)
            .await?
            .ok_or(DbError::NotFound)?;
        if record.is_system_admin_org {
            return Err(DbError::conflict(messages::SYSTEM_ORG_IMMUTABLE));
        }

        // Nobody may be left without an affiliation (§3.3).
        for affiliation in self.list_affiliations_of_organization(organization).await? {
            let elsewhere = self
                .list_affiliations_of_user(&affiliation.user)
                .await?
                .into_iter()
                .any(|other| other.organization != *organization);
            if !elsewhere {
                let name = self
                    .find_user(&affiliation.user)
                    .await?
                    .map(|user| user.display_name())
                    .unwrap_or_else(|| affiliation.user.to_string());
                return Err(DbError::conflict(format!(
                    "{name} は他に所属組織がないため、この組織は削除できません"
                )));
            }
        }

        let now = Utc::now();
        let by = ActorRef::User(actor.clone());
        for mut department in self.list_departments(organization).await? {
            department.meta.disable(by.clone(), now);
            self.save_department(&department).await?;
        }
        record.meta.disable(by, now);
        self.save_organization(&record).await?;
        Ok(())
    }

    /// Re-enable an organization.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn enable_organization(
        &self,
        organization: &OrganizationId,
        actor: &UserId,
    ) -> DbResult<()> {
        let mut record = self
            .find_organization(organization)
            .await?
            .ok_or(DbError::NotFound)?;
        record
            .meta
            .enable(ActorRef::User(actor.clone()), Utc::now());
        self.save_organization(&record).await?;
        Ok(())
    }

    /// Disable a department.
    ///
    /// People affiliated with it move to the organization directly, and the
    /// administrative grants it held or was the target of stop applying
    /// (§3.3). `cascade` decides whether the departments below it go too; when
    /// it is false they are lifted to this department's own parent so the tree
    /// stays connected.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn disable_department(
        &self,
        department: &DepartmentId,
        cascade: bool,
        actor: &UserId,
    ) -> DbResult<()> {
        let record = self
            .find_department(department)
            .await?
            .ok_or(DbError::NotFound)?;
        let all = self.list_all_departments().await?;
        let now = Utc::now();
        let by = ActorRef::User(actor.clone());

        let targets = if cascade {
            collect_descendants(&all, department)
        } else {
            // Re-parent the direct children onto this department's parent.
            for mut child in all
                .iter()
                .filter(|candidate| candidate.parent.as_ref() == Some(department))
                .cloned()
            {
                child.parent = record.parent.clone();
                child.meta.touch(by.clone(), now);
                self.save_department(&child).await?;
            }
            vec![department.clone()]
        };

        for target in &targets {
            self.release_department(target, &by, now).await?;
        }
        Ok(())
    }

    /// Disable one department and undo what depended on it.
    async fn release_department(
        &self,
        department: &DepartmentId,
        by: &ActorRef,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<()> {
        // Anyone in it stays in the organization, directly under it.
        for mut affiliation in self.list_affiliations_of_department(department).await? {
            affiliation.department = None;
            affiliation.meta.touch(by.clone(), now);
            self.save_affiliation(&affiliation).await?;
        }

        // Grants this department held, and grants pointing at it, lose effect.
        for mut grant in self.list_grants_of_department(department).await? {
            grant.meta.disable(by.clone(), now);
            self.save_admin_grant_unchecked(&grant).await?;
        }
        for mut grant in self.list_grants_targeting(department).await? {
            grant.meta.disable(by.clone(), now);
            self.save_admin_grant_unchecked(&grant).await?;
        }

        let mut record = self
            .find_department(department)
            .await?
            .ok_or(DbError::NotFound)?;
        record.meta.disable(by.clone(), now);
        self.save_department(&record).await?;
        Ok(())
    }

    /// Re-enable a department.
    ///
    /// # Errors
    /// [`DbError::Domain`] when its organization is still disabled — a record
    /// cannot come back while what it depends on is gone (§3.3).
    pub async fn enable_department(
        &self,
        department: &DepartmentId,
        actor: &UserId,
    ) -> DbResult<()> {
        let mut record = self
            .find_department(department)
            .await?
            .ok_or(DbError::NotFound)?;
        let organization = self
            .find_organization(&record.organization)
            .await?
            .ok_or(DbError::NotFound)?;
        if !organization.meta.is_active() {
            return Err(DbError::conflict("所属組織が無効のため再有効化できません"));
        }
        record
            .meta
            .enable(ActorRef::User(actor.clone()), Utc::now());
        self.save_department(&record).await?;
        Ok(())
    }

    /// Disable a user: no more logins, out of every listing, all sessions gone
    /// (§3.3). Their past messages and files keep showing their name, with
    /// 「（削除済み）」 attached.
    ///
    /// # Errors
    /// [`DbError::Domain`] when they are the last member of the 「管理者」
    /// organization, or when the caller is disabling themselves
    /// (`design/08_authz.md` §3.4).
    pub async fn disable_user(&self, user: &UserId, actor: &UserId) -> DbResult<()> {
        if user == actor {
            return Err(DbError::conflict(messages::CANNOT_DISABLE_SELF));
        }
        self.ensure_system_admin_remains(user).await?;

        let mut record = self.find_user(user).await?.ok_or(DbError::NotFound)?;
        record
            .meta
            .disable(ActorRef::User(actor.clone()), Utc::now());
        self.save_user(&record).await?;
        self.delete_sessions_of_user(user, None).await?;
        Ok(())
    }

    /// Re-enable a user.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「有効な所属組織がないため再有効化できません」
    /// when every organization they belong to is disabled
    /// (`design/screen_user.md` E-04-15).
    pub async fn enable_user(&self, user: &UserId, actor: &UserId) -> DbResult<()> {
        let mut record = self.find_user(user).await?.ok_or(DbError::NotFound)?;
        let mut has_live_organization = false;
        for affiliation in self.list_affiliations_of_user(user).await? {
            if self
                .find_organization(&affiliation.organization)
                .await?
                .is_some_and(|organization| organization.meta.is_active())
            {
                has_live_organization = true;
                break;
            }
        }
        if !has_live_organization {
            return Err(DbError::conflict(
                "有効な所属組織がないため再有効化できません",
            ));
        }
        record
            .meta
            .enable(ActorRef::User(actor.clone()), Utc::now());
        self.save_user(&record).await?;
        Ok(())
    }

    /// Remove one affiliation, keeping the invariant that a user always has at
    /// least one (§3.2).
    ///
    /// The organization's storage permissions are deliberately left in place:
    /// a grant made explicitly is not withdrawn implicitly.
    ///
    /// # Errors
    /// [`DbError::Domain`] when it is the user's last affiliation, or when
    /// dropping it would empty the 「管理者」 organization.
    pub async fn remove_affiliation(
        &self,
        affiliation: &cobalt_core::ids::AffiliationId,
        actor: &UserId,
    ) -> DbResult<()> {
        let mut record = self
            .find_affiliation(affiliation)
            .await?
            .ok_or(DbError::NotFound)?;
        self.ensure_affiliation_remains(&record.user, affiliation)
            .await?;

        let organization = self
            .find_organization(&record.organization)
            .await?
            .ok_or(DbError::NotFound)?;
        if organization.is_system_admin_org {
            self.ensure_system_admin_remains(&record.user).await?;
        }

        let now = Utc::now();
        let by = ActorRef::User(actor.clone());
        record.meta.disable(by.clone(), now);
        self.save_affiliation(&record).await?;

        // Authority over an organization one no longer belongs to cannot be
        // held (§3.2).
        for mut grant in self.list_grants_of_user(&record.user).await? {
            let Some(target) = self.find_department(&grant.target_department).await? else {
                continue;
            };
            if target.organization != record.organization {
                continue;
            }
            let still_affiliated = self
                .list_affiliations_of_user(&record.user)
                .await?
                .into_iter()
                .any(|other| other.organization == record.organization);
            if !still_affiliated {
                grant.meta.disable(by.clone(), now);
                self.save_admin_grant_unchecked(&grant).await?;
            }
        }
        Ok(())
    }

    /// Withdraw an administrative grant.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn disable_admin_grant(
        &self,
        grant: &cobalt_core::ids::AdminGrantId,
        actor: &UserId,
    ) -> DbResult<()> {
        let mut record = self
            .find_admin_grant(grant)
            .await?
            .ok_or(DbError::NotFound)?;
        record
            .meta
            .disable(ActorRef::User(actor.clone()), Utc::now());
        self.save_admin_grant_unchecked(&record).await?;
        Ok(())
    }

    /// Every active grant whose reach is `department`.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_grants_targeting(
        &self,
        department: &DepartmentId,
    ) -> DbResult<Vec<cobalt_core::models::org::AdminGrant>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {} FROM admin_grant \
                 WHERE target_department = $target AND disabled = false",
                crate::rows::SELECT_ID
            ))
            .bind(("target", department.as_str().to_string()))
            .await?
            .take(0)?;
        crate::rows::rows_to_models(rows)
    }
}
