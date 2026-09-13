//! Member search (F-06, screen S-05).
//!
//! One rule shapes this whole module: the tenant boundary
//! (`design/08_authz.md` §10). An ordinary search never leaves the searcher's
//! own organizations. Another organization is reachable only by naming its
//! identifier outright, and what comes back from there is names, departments
//! and identifiers — never a mail address or 付加情報, which are therefore not
//! matched against either. Guessing an address must not be a way to confirm
//! it.

use cobalt_core::authz::{can_view_organization, AuthContext};
use cobalt_core::ids::{DepartmentId, OrganizationId};
use cobalt_core::models::common::PrincipalKind;
use cobalt_core::models::org::Department;
use cobalt_core::search::matches;

use crate::error::DbResult;
use crate::store::Db;

/// What to look for.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    /// Already normalised by [`cobalt_core::search::normalize_query`].
    pub needle: String,
    /// Which kinds may appear in the results.
    pub kinds: Vec<PrincipalKind>,
    /// Organizations to search. Empty means every organization the searcher
    /// may see.
    pub organizations: Vec<OrganizationId>,
    /// One further organization, named outright, searched with the reduced
    /// projection.
    pub cross_organization: Option<OrganizationId>,
    /// Organizations whose departments may appear. Empty means the same as
    /// [`Self::organizations`].
    ///
    /// 組織へメンバーを足す場面（S-03）のためにある。**部署はその組織のもの
    /// だけを出しつつ、ユーザは別組織からも選べる**ようにする。両方をその
    /// 組織に閉じると、まだ所属していない人が候補に出ず、追加そのものが
    /// 成立しない（不具合報告 2026-09-12）。
    pub department_organizations: Vec<OrganizationId>,
    /// Search every organization, not only the ones the searcher may see.
    ///
    /// **呼ぶ側が権限を確かめてから立てること。** 組織のメンバーを足し引き
    /// する管理者だけが使う（要望 2026-09-13）。通常の検索は自組織に閉じる
    /// という原則（`design/screen_search.md` §7）の、ただ一つの例外である。
    pub all_organizations: bool,
}

/// One thing found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundPrincipal {
    pub kind: PrincipalKind,
    pub id: String,
    pub name: String,
    /// Where it sits: the department path for a person, the parent path for a
    /// department.
    pub detail: Option<String>,
}

/// The hits from one organization, kept apart from the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundGroup {
    pub organization: OrganizationId,
    pub organization_name: String,
    /// False for an organization reached across the boundary.
    pub is_own: bool,
    pub hits: Vec<FoundPrincipal>,
}

/// What one search produced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOutcome {
    pub groups: Vec<FoundGroup>,
    /// The named organization does not exist, or is disabled. The caller says
    /// only that — never whether it might have existed
    /// (`design/08_authz.md` §10).
    pub cross_organization_missing: bool,
    /// The named organization exists but held nothing matching.
    pub cross_organization_empty: bool,
}

impl Db {
    /// Search organizations, departments and people.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn search_principals(
        &self,
        context: &AuthContext,
        request: &SearchRequest,
    ) -> DbResult<SearchOutcome> {
        let mut outcome = SearchOutcome::default();
        if request.needle.is_empty() {
            return Ok(outcome);
        }

        // With nothing named, the search covers what the searcher may see.
        // For almost everyone that is their own organizations and nothing
        // else — authority is only ever held inside an organization one
        // belongs to (`design/08_authz.md` §3.3), so the tenant boundary of
        // §10 holds. A member of the 「管理者」 organization sees all, which is
        // the single exception §2.1 grants.
        let mut scope: Vec<OrganizationId> = if request.all_organizations {
            // 組織のメンバーを足し引きする管理者だけがここに来る。権限は
            // 呼ぶ側（`search_members`）が確かめている。
            self.list_organizations(false)
                .await?
                .into_iter()
                .map(|organization| organization.id)
                .collect()
        } else if request.organizations.is_empty() {
            self.list_organizations(false)
                .await?
                .into_iter()
                .filter(|organization| can_view_organization(context, &organization.id))
                .map(|organization| organization.id)
                .collect()
        } else {
            request
                .organizations
                .iter()
                .filter(|organization| can_view_organization(context, organization))
                .cloned()
                .collect()
        };
        scope.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        scope.dedup();

        let departments = self.list_all_departments().await?;
        for organization in &scope {
            if let Some(group) = self
                .search_one(&departments, organization, request, true)
                .await?
            {
                outcome.groups.push(group);
            }
        }

        let Some(named) = &request.cross_organization else {
            return Ok(outcome);
        };
        // Searching one's own organization again by identifier adds nothing.
        if scope.contains(named) {
            return Ok(outcome);
        }
        let exists = self
            .find_organization(named)
            .await?
            .is_some_and(|organization| organization.meta.is_active());
        if !exists {
            outcome.cross_organization_missing = true;
            return Ok(outcome);
        }
        match self.search_one(&departments, named, request, false).await? {
            Some(group) => outcome.groups.push(group),
            None => outcome.cross_organization_empty = true,
        }
        Ok(outcome)
    }

    /// Search inside one organization.
    ///
    /// `full_detail` is false across the boundary: the mail address and
    /// 付加情報 are then neither matched against nor returned.
    async fn search_one(
        &self,
        departments: &[Department],
        organization: &OrganizationId,
        request: &SearchRequest,
        full_detail: bool,
    ) -> DbResult<Option<FoundGroup>> {
        let Some(record) = self.find_organization(organization).await? else {
            return Ok(None);
        };
        if !record.meta.is_active() {
            return Ok(None);
        }
        let needle = &request.needle;
        let mut hits: Vec<FoundPrincipal> = Vec::new();

        if request.kinds.contains(&PrincipalKind::Organization)
            && matches(&[&record.name, record.id.as_str()], needle)
        {
            hits.push(FoundPrincipal {
                kind: PrincipalKind::Organization,
                id: record.id.as_str().to_string(),
                name: record.name.clone(),
                detail: None,
            });
        }

        let departments_here = request.department_organizations.is_empty()
            || request.department_organizations.contains(organization);
        if request.kinds.contains(&PrincipalKind::Department) && departments_here {
            for department in departments
                .iter()
                .filter(|candidate| candidate.organization == *organization)
            {
                if !matches(&[&department.name, department.id.as_str()], needle) {
                    continue;
                }
                hits.push(FoundPrincipal {
                    kind: PrincipalKind::Department,
                    id: department.id.as_str().to_string(),
                    name: department.name.clone(),
                    detail: department
                        .parent
                        .as_ref()
                        .map(|parent| format!("{}配下", department_path(departments, parent))),
                });
            }
        }

        if request.kinds.contains(&PrincipalKind::User) {
            for affiliation in self.list_affiliations_of_organization(organization).await? {
                let Some(user) = self.find_user(&affiliation.user).await? else {
                    continue;
                };
                // A disabled person is out of every result and every candidate
                // list (`design/screen_search.md` §7).
                if !user.meta.is_active() {
                    continue;
                }
                if hits
                    .iter()
                    .any(|hit| hit.kind == PrincipalKind::User && hit.id == user.id.as_str())
                {
                    continue;
                }
                let display_name = user.display_name();
                let extra = user.extra_info.clone().unwrap_or_default();
                let mut fields: Vec<&str> = vec![&display_name, user.id.as_str()];
                if full_detail {
                    fields.push(&user.email);
                    fields.push(&extra);
                }
                if !matches(&fields, needle) {
                    continue;
                }
                hits.push(FoundPrincipal {
                    kind: PrincipalKind::User,
                    id: user.id.as_str().to_string(),
                    name: display_name,
                    detail: affiliation
                        .department
                        .as_ref()
                        .map(|department| department_path(departments, department)),
                });
            }
        }

        if hits.is_empty() {
            return Ok(None);
        }
        hits.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(Some(FoundGroup {
            organization: record.id,
            organization_name: record.name,
            is_own: full_detail,
            hits,
        }))
    }
}

/// The full path of a department, e.g. 「営業部 / 第一営業課」
/// (`design/10_standard_ui.md` §3.5).
pub fn department_path(all: &[Department], id: &DepartmentId) -> String {
    let mut segments: Vec<&str> = Vec::new();
    let mut current = Some(id.clone());
    // The chain is finite; the bound guards against a corrupted parent cycle.
    for _ in 0..=all.len() {
        let Some(at) = current.clone() else { break };
        let Some(department) = all.iter().find(|candidate| candidate.id == at) else {
            break;
        };
        segments.push(&department.name);
        current = department.parent.clone();
    }
    segments.reverse();
    segments.join(" / ")
}
