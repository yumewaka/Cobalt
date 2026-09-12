//! Users, their affiliations and their administrative grants
//! (`design/07_data_model.md` §3.3–§3.5).

use cobalt_core::ids::{AdminGrantId, AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::PrincipalRef;
use cobalt_core::models::org::{AdminGrant, Affiliation, User};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

impl Db {
    // --- ユーザ -----------------------------------------------------------

    /// Fetch one user by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_user(&self, id: &UserId) -> DbResult<Option<User>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('user', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Fetch one user by their (unique) mail address.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_user_by_email(&self, email: &str) -> DbResult<Option<User>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            // **既に大文字で入っている行にも当てる。** 保存側を小文字に
            // 畳んだのは今回からで、それ以前に作られた利用者は大文字のまま
            // 残っている（不具合報告 2026-09-12）。
            .query(format!(
                "SELECT {SELECT_ID} FROM user WHERE string::lowercase(email) = $email LIMIT 1"
            ))
            .bind(("email", email.trim().to_lowercase()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Resolve what the login screen calls 「ユーザID または メールアドレス」
    /// (`design/screen_login.md` §2).
    ///
    /// A malformed identifier is not an error here: it simply matches nothing,
    /// so the caller reports the one indistinguishable failure message.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_user_by_identifier(&self, identifier: &str) -> DbResult<Option<User>> {
        if let Ok(id) = UserId::parse(identifier) {
            if let Some(user) = self.find_user(&id).await? {
                return Ok(Some(user));
            }
        }
        self.find_user_by_email(identifier).await
    }

    /// Store a new user.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the mail address already belongs to someone.
    pub async fn create_user(&self, user: &User) -> DbResult<()> {
        if self.find_user_by_email(&user.email).await?.is_some() {
            return Err(DbError::conflict(
                "このメールアドレスは既に登録されています",
            ));
        }
        self.inner
            .query("CREATE type::record('user', $key) CONTENT $body")
            .bind(("key", user.id.as_str().to_string()))
            .bind(("body", content_of(user)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Overwrite a user.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the mail address belongs to someone else.
    pub async fn save_user(&self, user: &User) -> DbResult<()> {
        if let Some(existing) = self.find_user_by_email(&user.email).await? {
            if existing.id != user.id {
                return Err(DbError::conflict(
                    "このメールアドレスは既に登録されています",
                ));
            }
        }
        self.inner
            .query("UPSERT type::record('user', $key) CONTENT $body")
            .bind(("key", user.id.as_str().to_string()))
            .bind(("body", content_of(user)?))
            .await?
            .check()?;
        Ok(())
    }

    // --- 所属 -------------------------------------------------------------

    /// Every active affiliation of one user.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_affiliations_of_user(&self, user: &UserId) -> DbResult<Vec<Affiliation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM affiliation \
                 WHERE user = $user AND disabled = false"
            ))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Everyone affiliated with one organization, disabled users included so
    /// the management screen can show them as 「（削除済み）」
    /// (`design/screen_user.md` C-04-02).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_users_of_organization(
        &self,
        organization: &OrganizationId,
    ) -> DbResult<Vec<User>> {
        let affiliations = self.list_affiliations_of_organization(organization).await?;
        let mut users: Vec<User> = Vec::new();
        for affiliation in affiliations {
            if users.iter().any(|user| user.id == affiliation.user) {
                continue;
            }
            if let Some(user) = self.find_user(&affiliation.user).await? {
                users.push(user);
            }
        }
        users.sort_by_key(|user| user.display_name());
        Ok(users)
    }

    /// Fetch one affiliation by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_affiliation(&self, id: &AffiliationId) -> DbResult<Option<Affiliation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('affiliation', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Every active affiliation with one department.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_affiliations_of_department(
        &self,
        department: &DepartmentId,
    ) -> DbResult<Vec<Affiliation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM affiliation \
                 WHERE department = $dept AND disabled = false"
            ))
            .bind(("dept", department.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Every active affiliation with one organization.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_affiliations_of_organization(
        &self,
        organization: &OrganizationId,
    ) -> DbResult<Vec<Affiliation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM affiliation \
                 WHERE organization = $org AND disabled = false"
            ))
            .bind(("org", organization.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// How many people are actively affiliated with one organization.
    ///
    /// Backs the guard that the 「管理者」 organization can never be emptied
    /// (`design/07_data_model.md` §3.1).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn count_active_members(&self, organization: &OrganizationId) -> DbResult<usize> {
        let affiliations = self.list_affiliations_of_organization(organization).await?;
        let mut members: Vec<&UserId> = Vec::new();
        for affiliation in &affiliations {
            if !members.contains(&&affiliation.user) {
                members.push(&affiliation.user);
            }
        }
        // A disabled user still owns an affiliation row; only live people count.
        let mut live = 0;
        for member in members {
            if self
                .find_user(member)
                .await?
                .is_some_and(|user| user.meta.is_active())
            {
                live += 1;
            }
        }
        Ok(live)
    }

    /// Store a new affiliation.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the same user/organization/department triple
    /// is already recorded (`design/07_data_model.md` §3.4).
    pub async fn create_affiliation(&self, affiliation: &Affiliation) -> DbResult<()> {
        let existing = self.list_affiliations_of_user(&affiliation.user).await?;
        if existing.iter().any(|candidate| {
            candidate.organization == affiliation.organization
                && candidate.department == affiliation.department
        }) {
            return Err(DbError::conflict("同じ所属が既に登録されています"));
        }
        self.write_affiliation(affiliation, "CREATE").await
    }

    /// Overwrite an affiliation.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_affiliation(&self, affiliation: &Affiliation) -> DbResult<()> {
        self.write_affiliation(affiliation, "UPSERT").await
    }

    async fn write_affiliation(&self, affiliation: &Affiliation, verb: &str) -> DbResult<()> {
        self.inner
            .query(format!(
                "{verb} type::record('affiliation', $key) CONTENT $body"
            ))
            .bind(("key", affiliation.id.as_str().to_string()))
            .bind(("body", content_of(affiliation)?))
            .await?;
        Ok(())
    }

    /// Refuse to leave a user with no affiliation at all
    /// (`design/09_runtime_spec.md` §3.2).
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「ユーザは1つ以上の組織に所属している必要が
    /// あります」 when `removing` is the user's last active affiliation.
    pub async fn ensure_affiliation_remains(
        &self,
        user: &UserId,
        removing: &AffiliationId,
    ) -> DbResult<()> {
        let remaining = self
            .list_affiliations_of_user(user)
            .await?
            .into_iter()
            .filter(|affiliation| affiliation.id != *removing)
            .count();
        if remaining == 0 {
            return Err(DbError::conflict(messages::AFFILIATION_REQUIRED));
        }
        Ok(())
    }

    // --- 管理権限付与 -----------------------------------------------------

    /// Every active grant held by one user directly.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_grants_of_user(&self, user: &UserId) -> DbResult<Vec<AdminGrant>> {
        self.list_grants_of_holder(&PrincipalRef::User(user.clone()))
            .await
    }

    /// Every active grant held by one department, which everyone affiliated
    /// with it inherits (`design/08_authz.md` §3.1).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_grants_of_department(
        &self,
        department: &DepartmentId,
    ) -> DbResult<Vec<AdminGrant>> {
        self.list_grants_of_holder(&PrincipalRef::Department(department.clone()))
            .await
    }

    async fn list_grants_of_holder(&self, holder: &PrincipalRef) -> DbResult<Vec<AdminGrant>> {
        let kind = match holder {
            PrincipalRef::User(_) => "user",
            PrincipalRef::Department(_) => "department",
            PrincipalRef::Organization(_) => "organization",
        };
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM admin_grant \
                 WHERE holder.kind = $kind AND holder.ref = $ref AND disabled = false"
            ))
            .bind(("kind", kind))
            .bind(("ref", holder.id_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Store a new administrative grant.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「所属していない組織に対する管理権限は付与
    /// できません」 when the holder is a user with no affiliation in the target
    /// department's organization (`design/08_authz.md` §3.3).
    pub async fn create_admin_grant(&self, grant: &AdminGrant) -> DbResult<()> {
        self.check_grant_holder(grant).await?;
        self.inner
            .query("CREATE type::record('admin_grant', $key) CONTENT $body")
            .bind(("key", grant.id.as_str().to_string()))
            .bind(("body", content_of(grant)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Overwrite an administrative grant.
    ///
    /// # Errors
    /// As [`Db::create_admin_grant`].
    pub async fn save_admin_grant(&self, grant: &AdminGrant) -> DbResult<()> {
        self.check_grant_holder(grant).await?;
        self.inner
            .query("UPSERT type::record('admin_grant', $key) CONTENT $body")
            .bind(("key", grant.id.as_str().to_string()))
            .bind(("body", content_of(grant)?))
            .await?
            .check()?
            .check()?;
        Ok(())
    }

    /// Write a grant without re-checking its holder.
    ///
    /// Used when the change is not a new authority but the withdrawal of one:
    /// a grant being disabled must be writable even if the holder has since
    /// left the organization, which is exactly the situation that prompts the
    /// withdrawal.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_admin_grant_unchecked(&self, grant: &AdminGrant) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('admin_grant', $key) CONTENT $body")
            .bind(("key", grant.id.as_str().to_string()))
            .bind(("body", content_of(grant)?))
            .await?
            // 名前の `unchecked` は権限を確かめないという意味であって、
            // 書けたかどうかを確かめないという意味ではない。
            .check()?;
        Ok(())
    }

    /// Fetch one grant by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_admin_grant(&self, id: &AdminGrantId) -> DbResult<Option<AdminGrant>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('admin_grant', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Enforce the constraint of `design/08_authz.md` §3.3 on a grant's holder.
    async fn check_grant_holder(&self, grant: &AdminGrant) -> DbResult<()> {
        let target = self
            .find_department(&grant.target_department)
            .await?
            .ok_or(DbError::NotFound)?;
        match &grant.holder {
            PrincipalRef::User(user) => {
                let affiliated = self
                    .list_affiliations_of_user(user)
                    .await?
                    .into_iter()
                    .any(|affiliation| affiliation.organization == target.organization);
                if !affiliated {
                    return Err(DbError::conflict(messages::GRANT_OUTSIDE_ORG));
                }
            }
            PrincipalRef::Department(department) => {
                let holder = self
                    .find_department(department)
                    .await?
                    .ok_or(DbError::NotFound)?;
                if holder.organization != target.organization {
                    return Err(DbError::conflict(messages::GRANT_OUTSIDE_ORG));
                }
            }
            PrincipalRef::Organization(_) => {
                return Err(DbError::conflict(
                    "管理権限の保持者にはユーザまたは部署のみを指定できます",
                ));
            }
        }
        Ok(())
    }
}
