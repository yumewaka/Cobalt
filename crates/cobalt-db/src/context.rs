//! Assembling the permission snapshot.
//!
//! [`cobalt_core::authz`] decides everything from an [`AuthContext`], and this
//! is where that context is built from stored rows: active affiliations, the
//! department tree, and the administrative grants resolved down it
//! (`design/08_authz.md` §3.1).
//!
//! It is rebuilt per request. At the assumed scale — 500 users, 10
//! organizations, a shallow hierarchy (`design/05_non_functional.md` §1) — that
//! is a handful of indexed reads, which §12.1 of the authorization
//! specification accepts in exchange for never serving a stale permission.

use cobalt_core::authz::AuthContext;
use cobalt_core::ids::UserId;
use cobalt_core::models::auth::{AuthMethod, CurrentUser, OrganizationSummary};
use cobalt_core::models::common::PrincipalRef;
use cobalt_core::models::org::Department;

use crate::error::{DbError, DbResult};
use crate::organizations::{collect_ancestors, collect_descendants};
use crate::store::Db;

impl Db {
    /// Build the permission snapshot for `user`.
    ///
    /// # Errors
    /// [`DbError::NotFound`] when the user does not exist, or a database
    /// failure.
    pub async fn auth_context(&self, user: &UserId) -> DbResult<AuthContext> {
        let record = self.find_user(user).await?.ok_or(DbError::NotFound)?;
        let mut context = AuthContext::new(record.id.clone());

        // A disabled user holds no permission at all (`08_authz.md` §2.2), so
        // the snapshot stays empty and every check falls through to "no".
        if !record.meta.is_active() {
            return Ok(context);
        }

        let affiliations = self.list_affiliations_of_user(user).await?;
        let departments = self.list_all_departments().await?;

        for affiliation in &affiliations {
            let organization = self.find_organization(&affiliation.organization).await?;
            let Some(organization) = organization.filter(|o| o.meta.is_active()) else {
                // An affiliation with a disabled organization carries nothing.
                continue;
            };
            context.organizations.insert(organization.id.clone());
            if organization.is_system_admin_org {
                context.is_system_admin = true;
            }
            if let Some(department) = &affiliation.department {
                if departments.iter().any(|active| active.id == *department) {
                    context.departments.insert(department.clone());
                    for ancestor in collect_ancestors(&departments, department) {
                        context.department_ancestors.insert(ancestor);
                    }
                }
            }
        }

        // 「管理者」 organization: reach is universal, so the per-department sets
        // are left empty and `is_system_admin` short-circuits every check.
        if context.is_system_admin {
            return Ok(context);
        }

        let mut grants = self.list_grants_of_user(user).await?;
        for department in &context.departments {
            grants.extend(self.list_grants_of_department(department).await?);
        }

        for grant in grants {
            // A grant whose holder is a department only applies while the user
            // is still affiliated with it, which the collection above ensures.
            if !matches!(
                grant.holder,
                PrincipalRef::User(_) | PrincipalRef::Department(_)
            ) {
                continue;
            }
            let Some(target) = departments
                .iter()
                .find(|candidate| candidate.id == grant.target_department)
            else {
                // The target was disabled; the grant has no effect.
                continue;
            };
            context
                .admin_organizations
                .insert(target.organization.clone());
            if grant.include_descendants {
                for descendant in collect_descendants(&departments, &target.id) {
                    context.admin_departments.insert(descendant);
                }
            } else {
                context.admin_departments.insert(target.id.clone());
            }
        }

        Ok(context)
    }

    /// Build what the shell needs to draw itself for `user`
    /// (`design/screen_common.md` §1.1).
    ///
    /// # Errors
    /// [`DbError::NotFound`] when the user does not exist, or a database
    /// failure.
    pub async fn current_user(
        &self,
        user: &UserId,
        auth_method: AuthMethod,
    ) -> DbResult<CurrentUser> {
        let record = self.find_user(user).await?.ok_or(DbError::NotFound)?;
        let context = self.auth_context(user).await?;
        let affiliations = self.list_affiliations_of_user(user).await?;

        let mut organizations: Vec<OrganizationSummary> = Vec::new();
        // The primary affiliation leads, since it is what the header shows.
        let mut ordered = affiliations.clone();
        ordered.sort_by_key(|affiliation| !affiliation.is_primary);
        for affiliation in ordered {
            if organizations
                .iter()
                .any(|summary| summary.id == affiliation.organization)
            {
                continue;
            }
            let Some(organization) = self.find_organization(&affiliation.organization).await?
            else {
                continue;
            };
            if !organization.meta.is_active() {
                continue;
            }
            organizations.push(OrganizationSummary {
                id: organization.id,
                name: organization.name,
                is_system_admin_org: organization.is_system_admin_org,
            });
        }

        let must_change_password = self
            .find_credential(user)
            .await?
            .is_some_and(|credential| credential.must_change);
        let preference = self.notification_preference(user).await?;

        Ok(CurrentUser {
            user_id: record.id.clone(),
            display_name: record.display_name(),
            email: record.email.clone(),
            organizations,
            is_system_admin: context.is_system_admin,
            has_admin_scope: context.has_admin_scope(),
            must_change_password,
            auth_method,
            theme: preference.theme,
            density: preference.density,
            week_start: preference.week_start,
        })
    }

    /// The departments of one organization, as a tree walk needs them.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn department_tree(
        &self,
        organization: &cobalt_core::ids::OrganizationId,
    ) -> DbResult<Vec<Department>> {
        self.list_departments(organization).await
    }
}
