//! Organizations and departments — the structure everything else hangs from
//! (`design/07_data_model.md` §3.1–§3.2).

use cobalt_core::ids::{DepartmentId, OrganizationId};
use cobalt_core::messages;
use cobalt_core::models::org::{Department, Organization};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

impl Db {
    // --- 組織 -------------------------------------------------------------

    /// Fetch one organization by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_organization(&self, id: &OrganizationId) -> DbResult<Option<Organization>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('organization', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Fetch one organization by its (unique) name.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_organization_by_name(&self, name: &str) -> DbResult<Option<Organization>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM organization WHERE name = $name LIMIT 1"
            ))
            .bind(("name", name.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// The fixed 「管理者」 organization, once it has been built
    /// (`design/09_runtime_spec.md` §1.2).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn system_admin_organization(&self) -> DbResult<Option<Organization>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM organization WHERE is_system_admin_org = true LIMIT 1"
            ))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Every organization, newest name order, optionally including the ones
    /// that have been disabled.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_organizations(&self, include_disabled: bool) -> DbResult<Vec<Organization>> {
        let filter = if include_disabled {
            ""
        } else {
            "WHERE disabled = false"
        };
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM organization {filter} ORDER BY name ASC"
            ))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Store a new organization.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「同じ名称が既に存在します」 when the name is
    /// taken — the name doubles as a directory name, so it must stay unique
    /// even across disabled organizations.
    pub async fn create_organization(&self, organization: &Organization) -> DbResult<()> {
        if self
            .find_organization_by_name(&organization.name)
            .await?
            .is_some()
        {
            return Err(DbError::conflict(messages::NAME_DUPLICATE));
        }
        self.inner
            .query("CREATE type::record('organization', $key) CONTENT $body")
            .bind(("key", organization.id.as_str().to_string()))
            .bind(("body", content_of(organization)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Overwrite an organization.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the new name belongs to another organization.
    pub async fn save_organization(&self, organization: &Organization) -> DbResult<()> {
        if let Some(existing) = self.find_organization_by_name(&organization.name).await? {
            if existing.id != organization.id {
                return Err(DbError::conflict(messages::NAME_DUPLICATE));
            }
        }
        self.inner
            .query("UPSERT type::record('organization', $key) CONTENT $body")
            .bind(("key", organization.id.as_str().to_string()))
            .bind(("body", content_of(organization)?))
            .await?
            .check()?;
        Ok(())
    }

    // --- 部署 -------------------------------------------------------------

    /// Fetch one department by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_department(&self, id: &DepartmentId) -> DbResult<Option<Department>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('department', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Every active department of one organization.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_departments(
        &self,
        organization: &OrganizationId,
    ) -> DbResult<Vec<Department>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM department \
                 WHERE organization = $org AND disabled = false ORDER BY name ASC"
            ))
            .bind(("org", organization.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Every active department, across all organizations.
    ///
    /// Used to resolve the department tree once per request rather than
    /// walking it with repeated queries; at the assumed scale of ten
    /// organizations (`design/05_non_functional.md` §1) that is the cheaper
    /// shape.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_all_departments(&self) -> DbResult<Vec<Department>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM department WHERE disabled = false"
            ))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Store a new department.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「同じ名称が既に存在します」 when a sibling
    /// already carries the name, or 「「管理者」組織に部署は作成できません」
    /// when the target is the 「管理者」 organization
    /// (`design/07_data_model.md` §3.2).
    pub async fn create_department(&self, department: &Department) -> DbResult<()> {
        let organization = self
            .find_organization(&department.organization)
            .await?
            .ok_or(DbError::NotFound)?;
        if organization.is_system_admin_org {
            return Err(DbError::conflict(messages::SYSTEM_ORG_NO_DEPARTMENT));
        }
        if self.sibling_name_taken(department).await? {
            return Err(DbError::conflict(messages::NAME_DUPLICATE));
        }
        self.inner
            .query("CREATE type::record('department', $key) CONTENT $body")
            .bind(("key", department.id.as_str().to_string()))
            .bind(("body", content_of(department)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Overwrite a department.
    ///
    /// # Errors
    /// [`DbError::Domain`] when a sibling already carries the new name.
    pub async fn save_department(&self, department: &Department) -> DbResult<()> {
        if self.sibling_name_taken(department).await? {
            return Err(DbError::conflict(messages::NAME_DUPLICATE));
        }
        self.inner
            .query("UPSERT type::record('department', $key) CONTENT $body")
            .bind(("key", department.id.as_str().to_string()))
            .bind(("body", content_of(department)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Whether another department directly under the same parent already
    /// carries this name (`design/07_data_model.md` §3.2).
    async fn sibling_name_taken(&self, department: &Department) -> DbResult<bool> {
        let siblings = self.list_departments(&department.organization).await?;
        Ok(siblings.iter().any(|sibling| {
            sibling.id != department.id
                && sibling.parent == department.parent
                && sibling.name == department.name
        }))
    }
}

/// Every department at or below `root`, `root` itself included.
///
/// Takes the whole department list so the tree is walked in memory: an
/// administrative scope is expanded on every request
/// (`design/08_authz.md` §12.1), and one query beats a query per level.
pub(crate) fn collect_descendants(all: &[Department], root: &DepartmentId) -> Vec<DepartmentId> {
    let mut collected = vec![root.clone()];
    let mut frontier = vec![root.clone()];
    while let Some(current) = frontier.pop() {
        for department in all {
            if department.parent.as_ref() == Some(&current) && !collected.contains(&department.id) {
                collected.push(department.id.clone());
                frontier.push(department.id.clone());
            }
        }
    }
    collected
}

/// Every ancestor of `department`, the department itself included.
pub(crate) fn collect_ancestors(
    all: &[Department],
    department: &DepartmentId,
) -> Vec<DepartmentId> {
    let mut collected = vec![department.clone()];
    let mut current = department.clone();
    // The parent chain is finite, but a corrupted cycle must not hang the
    // request: the tree cannot be deeper than the number of departments.
    for _ in 0..all.len() {
        let Some(parent) = all
            .iter()
            .find(|candidate| candidate.id == current)
            .and_then(|found| found.parent.clone())
        else {
            break;
        };
        if collected.contains(&parent) {
            break;
        }
        collected.push(parent.clone());
        current = parent;
    }
    collected
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use cobalt_core::models::common::{ActorRef, Meta};

    fn department(name: &str, parent: Option<&DepartmentId>) -> Department {
        Department {
            id: DepartmentId::generate(),
            organization: OrganizationId::from_stored("ORG-00000001"),
            name: name.to_string(),
            parent: parent.cloned(),
            mailing_list: None,
            extra_info: None,
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    #[test]
    fn descendants_cover_the_whole_subtree() {
        let sales = department("営業部", None);
        let first = department("第一営業課", Some(&sales.id));
        let team = department("第一係", Some(&first.id));
        let other = department("総務部", None);
        let all = vec![sales.clone(), first.clone(), team.clone(), other];

        let collected = collect_descendants(&all, &sales.id);
        assert_eq!(collected.len(), 3);
        assert!(collected.contains(&team.id));
    }

    #[test]
    fn ancestors_walk_up_to_the_organization() {
        let sales = department("営業部", None);
        let first = department("第一営業課", Some(&sales.id));
        let team = department("第一係", Some(&first.id));
        let all = vec![sales.clone(), first.clone(), team.clone()];

        let collected = collect_ancestors(&all, &team.id);
        assert_eq!(collected, vec![team.id, first.id, sales.id]);
    }

    #[test]
    fn a_cycle_in_the_parent_chain_does_not_hang() {
        let mut a = department("A", None);
        let mut b = department("B", Some(&a.id));
        a.parent = Some(b.id.clone());
        b.parent = Some(a.id.clone());
        let all = vec![a.clone(), b];

        // Terminates, and does not repeat a department.
        let collected = collect_ancestors(&all, &a.id);
        assert_eq!(collected.len(), 2);
    }
}
