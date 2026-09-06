//! Wiki pages (`design/08_authz.md` §6, screens S-11).
//!
//! Two rules shape everything here.
//!
//! **A page one cannot see does not exist.** The listing filters by
//! `wiki_access` after reading, and a direct fetch of an invisible page gives
//! the same refusal as a missing one — so an identifier cannot be used to test
//! whether a private page is there (`design/08_authz.md` §11).
//!
//! **Only the author may change who sees it.** The body is open to delegated
//! editors, but the publication settings and the deletion are the author's
//! alone (§6). The two are separate methods for that reason, rather than one
//! save that guesses which fields the caller meant.

use chrono::{DateTime, Utc};
use cobalt_core::authz::{can_administer_wiki, wiki_access, AuthContext};
use cobalt_core::ids::{DepartmentId, OrganizationId, UserId, WikiPageId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta, PermissionEntry, PermissionLevel, PrincipalRef};
use cobalt_core::models::wiki::{PublishScope, WikiPage, WikiStatus};
use cobalt_core::validation::{validate_wiki_body, validate_wiki_title};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// Which pages the listing shows (C-11-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WikiFilter {
    /// Everything the viewer may read.
    All,
    /// Pages the viewer wrote.
    Mine,
    /// Pages the viewer may rewrite — their own and the delegated ones.
    Editable,
    /// Pages not yet published. Only ever the viewer's own or delegated ones,
    /// since a private page is invisible to everybody else.
    Private,
}

/// What the publication settings may be changed to (S-11-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishSettings {
    pub status: WikiStatus,
    pub scope: Option<PublishScope>,
    pub departments: Vec<DepartmentId>,
    pub include_descendants: bool,
    pub editors: Vec<UserId>,
}

impl Db {
    /// The pages this viewer may read, newest first.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_wiki_pages(
        &self,
        context: &AuthContext,
        filter: WikiFilter,
    ) -> DbResult<Vec<WikiPage>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM wiki_page ORDER BY updated_at DESC"
            ))
            .await?
            .take(0)?;
        let pages: Vec<WikiPage> = rows_to_models(rows)?;

        Ok(pages
            .into_iter()
            .filter(|page| page.meta.is_active())
            // 参照できないものは、そもそも一覧に出さない（§6）。
            .filter(|page| wiki_access(context, page).can_view())
            .filter(|page| match filter {
                WikiFilter::All => true,
                WikiFilter::Mine => page.author == context.user,
                WikiFilter::Editable => wiki_access(context, page).can_edit(),
                WikiFilter::Private => page.status != WikiStatus::Published,
            })
            .collect())
    }

    /// One page, if this viewer may read it.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal whether the page is missing
    /// or merely invisible.
    pub async fn require_visible_wiki(
        &self,
        context: &AuthContext,
        id: &WikiPageId,
    ) -> DbResult<WikiPage> {
        self.find_wiki_page(id)
            .await?
            .filter(|page| page.meta.is_active())
            .filter(|page| wiki_access(context, page).can_view())
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))
    }

    /// One page this viewer may rewrite.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal as an invisible page, so the
    /// two cannot be told apart.
    pub async fn require_editable_wiki(
        &self,
        context: &AuthContext,
        id: &WikiPageId,
    ) -> DbResult<WikiPage> {
        let page = self.require_visible_wiki(context, id).await?;
        if !wiki_access(context, &page).can_edit() {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        Ok(page)
    }

    /// Read one page without judging who may see it.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_wiki_page(&self, id: &WikiPageId) -> DbResult<Option<WikiPage>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('wiki_page', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Create a page (E-11-01).
    ///
    /// Always private to begin with (§7 公開の基本形): publishing it is a
    /// deliberate second act.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the title is not acceptable.
    pub async fn create_wiki_page(&self, context: &AuthContext, title: &str) -> DbResult<WikiPage> {
        let title = validate_wiki_title("title", title)?;
        // 所属は集合なので順序が無い。作るたびに違う組織に入ると困るので、
        // 並べてから先頭を採る。複数所属の人がどこに書くかを選べる形は、
        // 仕様が求めていない（S-11 に組織の選択は無い）。
        let mut organizations: Vec<_> = context.organizations.iter().cloned().collect();
        organizations.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        let organization = organizations
            .into_iter()
            .next()
            .ok_or_else(|| DbError::conflict(messages::AFFILIATION_REQUIRED))?;

        let now = Utc::now();
        let page = WikiPage {
            id: WikiPageId::generate(),
            organization,
            author: context.user.clone(),
            title,
            body: String::new(),
            status: WikiStatus::Private,
            publish_scope: None,
            publish_departments: Vec::new(),
            include_descendant_departments: true,
            editors: Vec::new(),
            body_updated_at: Some(now),
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_wiki_page(&page).await?;
        Ok(page)
    }

    /// Rewrite the body and title (E-11-06).
    ///
    /// `seen_at` is the `body_updated_at` the editor started from. When the
    /// stored one has moved on, somebody else saved first and this refuses
    /// (E-11-07) — unless `overwrite` says the person chose 「上書き保存」
    /// after being shown the clash.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the page may not be edited, the input is not
    /// acceptable, or another save landed first.
    pub async fn update_wiki_body(
        &self,
        context: &AuthContext,
        id: &WikiPageId,
        title: &str,
        body: &str,
        seen_at: Option<DateTime<Utc>>,
        overwrite: bool,
    ) -> DbResult<WikiPage> {
        let mut page = self.require_editable_wiki(context, id).await?;
        let title = validate_wiki_title("title", title)?;
        validate_wiki_body("body", body)?;

        // 競合の判定は「見ていた版」と「いまの版」を比べるだけ。時刻が
        // 同じなら誰も割り込んでいない。
        if !overwrite {
            if let (Some(stored), Some(seen)) = (page.body_updated_at, seen_at) {
                if stored > seen {
                    return Err(DbError::conflict(messages::WIKI_CONFLICT));
                }
            }
        }

        let now = Utc::now();
        page.title = title;
        page.body = body.to_string();
        page.body_updated_at = Some(now);
        page.meta.touch(ActorRef::User(context.user.clone()), now);
        self.save_wiki_page(&page).await?;
        Ok(page)
    }

    /// Change who may see and edit the page (S-11-4).
    ///
    /// The author alone (§6). Every department and every editor is checked
    /// against the page's own organization: publication stops at the
    /// organization boundary, and no setting can carry it further.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the author, the scope is
    /// missing, or a principal sits outside the organization.
    pub async fn update_wiki_publication(
        &self,
        context: &AuthContext,
        id: &WikiPageId,
        settings: &PublishSettings,
    ) -> DbResult<WikiPage> {
        let mut page = self.require_visible_wiki(context, id).await?;
        if !can_administer_wiki(context, &page) {
            return Err(DbError::conflict(messages::OPERATION_FORBIDDEN));
        }

        if settings.status == WikiStatus::Published {
            match settings.scope {
                Some(PublishScope::Organization) => {}
                Some(PublishScope::Departments) if !settings.departments.is_empty() => {}
                // 公開にするなら、届く範囲が要る（E-11-15）。
                _ => return Err(DbError::conflict(messages::WIKI_SCOPE_REQUIRED)),
            }
        }

        for department in &settings.departments {
            let inside = self
                .find_department(department)
                .await?
                .is_some_and(|found| found.organization == page.organization);
            if !inside {
                return Err(DbError::conflict(messages::WIKI_SCOPE_OUTSIDE_ORG));
            }
        }
        for editor in &settings.editors {
            if !self.user_belongs_to(editor, &page.organization).await? {
                return Err(DbError::conflict(messages::WIKI_EDITOR_OUTSIDE_ORG));
            }
        }

        let now = Utc::now();
        page.status = settings.status;
        page.publish_scope = settings.scope;
        page.publish_departments = settings
            .departments
            .iter()
            .map(|department| {
                PermissionEntry::direct(
                    PrincipalRef::Department(department.clone()),
                    PermissionLevel::View,
                    context.user.clone(),
                    now,
                )
            })
            .collect();
        page.include_descendant_departments = settings.include_descendants;
        page.editors = settings
            .editors
            .iter()
            .map(|user| {
                PermissionEntry::direct(
                    PrincipalRef::User(user.clone()),
                    PermissionLevel::Edit,
                    context.user.clone(),
                    now,
                )
            })
            .collect();
        page.meta.touch(ActorRef::User(context.user.clone()), now);
        self.save_wiki_page(&page).await?;
        Ok(page)
    }

    /// Disable a page (E-11-19). Deletion is logical throughout cobalt.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the author.
    pub async fn delete_wiki_page(&self, context: &AuthContext, id: &WikiPageId) -> DbResult<()> {
        let mut page = self.require_visible_wiki(context, id).await?;
        if !can_administer_wiki(context, &page) {
            return Err(DbError::conflict(messages::OPERATION_FORBIDDEN));
        }
        page.meta
            .disable(ActorRef::User(context.user.clone()), Utc::now());
        self.save_wiki_page(&page).await
    }

    /// Whether a user has an active affiliation with an organization.
    async fn user_belongs_to(
        &self,
        user: &UserId,
        organization: &OrganizationId,
    ) -> DbResult<bool> {
        Ok(self
            .list_affiliations_of_user(user)
            .await?
            .iter()
            .any(|affiliation| {
                affiliation.meta.is_active() && &affiliation.organization == organization
            }))
    }

    /// Write the record, whatever changed.
    async fn save_wiki_page(&self, page: &WikiPage) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('wiki_page', $key) CONTENT $content")
            .bind(("key", page.id.as_str().to_string()))
            .bind(("content", content_of(page)?))
            .await?
            .check()?;
        Ok(())
    }
}
