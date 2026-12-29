//! 課題と申請の添付（E-17-05／E-17-06、`field_type=attachment`）.
//!
//! Both follow the chat attachment (`chat_spaces.rs`): the file sits in a
//! hidden directory under the organization, carries no ACL, and is reached
//! only through the record that lists it (`design/08_authz.md` §4.3,
//! `screen_issue.md` の注記). The directory is `<organization>/<issue id>/`
//! or `<organization>/<form id>/`, made the first time something is put in it.
//!
//! A request does not exist until it is submitted, so its files are taken
//! under the **form** and tied to the request by the submission
//! (`Request::attachments`, filled from the field values). Until then only
//! the person who uploaded them can read them back.

use chrono::Utc;
use cobalt_core::authz::AuthContext;
use cobalt_core::ids::{IssueId, OrganizationId, RequestFormId, StorageNodeId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::storage::{NodeKind, NodeRole, StorageNode};
use cobalt_storage::{join_relative, Staged, StorageRoot};

use crate::error::{DbError, DbResult};
use crate::rows::{rows_to_models, SELECT_ID};
use crate::storage_nodes::DirectorySpec;
use crate::store::Db;

const DIR_FAILED: &str = "添付用の領域を作成できませんでした。ストレージの設定を確認してください";

impl Db {
    /// Put a received file on a ticket (E-17-05).
    ///
    /// The staged bytes are discarded when the file cannot be placed, so a
    /// refusal leaves nothing behind in `.incoming/`.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the ticket is out of reach, the name is
    /// unusable, or the directory cannot be made.
    pub async fn store_staged_issue_attachment(
        &self,
        context: &AuthContext,
        issue: &IssueId,
        name: &str,
        staged: Staged,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let outcome = self
            .place_issue_attachment(context, issue, name, &staged, storage)
            .await;
        if outcome.is_err() {
            storage.discard_staged(&staged).await;
        }
        outcome
    }

    async fn place_issue_attachment(
        &self,
        context: &AuthContext,
        issue: &IssueId,
        name: &str,
        staged: &Staged,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let record = self.require_visible_issue(context, issue).await?;
        let project = self
            .find_project(&record.project)
            .await?
            .ok_or_else(|| DbError::conflict(messages::NOT_FOUND))?;
        let directory = self
            .hidden_directory(
                &project.organization,
                issue.as_str(),
                NodeRole::IssueAttachment,
                &context.user,
                storage,
            )
            .await?;
        let node = self
            .place_hidden_file(&context.user, &directory, name, staged, storage)
            .await?;
        self.attach_to_issue(context, issue, node.id.clone())
            .await?;
        Ok(node)
    }

    /// The attachment, if the caller can reach the ticket that lists it
    /// (E-17-06).
    ///
    /// # Errors
    /// [`DbError::Domain`] with the same refusal whether the file is missing,
    /// not a ticket's attachment, or on a ticket out of reach
    /// (`design/08_authz.md` §11).
    pub async fn readable_issue_attachment(
        &self,
        context: &AuthContext,
        node: &StorageNodeId,
    ) -> DbResult<StorageNode> {
        let refuse = || DbError::conflict(messages::FORBIDDEN);
        let record = self
            .hidden_file(node, NodeRole::IssueAttachment)
            .await?
            .ok_or_else(refuse)?;
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM issue WHERE $node IN attachments LIMIT 1"
            ))
            .bind(("node", node.as_str().to_string()))
            .await?
            .take(0)?;
        let issues: Vec<cobalt_core::models::issue::Issue> = rows_to_models(rows)?;
        let issue = issues.into_iter().next().ok_or_else(refuse)?;
        self.require_visible_issue(context, &issue.id).await?;
        Ok(record)
    }

    /// Take a file for an `attachment` field of a form the caller may use.
    ///
    /// The request it will belong to does not exist yet; the submission ties
    /// them together (`cobalt_core::models::request::attachments_in`).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the form is gone, belongs to an organization
    /// the caller is not in, or the file cannot be placed.
    pub async fn store_staged_request_attachment(
        &self,
        context: &AuthContext,
        form: &RequestFormId,
        name: &str,
        staged: Staged,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let outcome = self
            .place_request_attachment(context, form, name, &staged, storage)
            .await;
        if outcome.is_err() {
            storage.discard_staged(&staged).await;
        }
        outcome
    }

    async fn place_request_attachment(
        &self,
        context: &AuthContext,
        form: &RequestFormId,
        name: &str,
        staged: &Staged,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let form = self
            .find_request_form(form)
            .await?
            .filter(|form| form.meta.is_active())
            .ok_or_else(|| DbError::conflict(messages::NOT_FOUND))?;
        if !context.is_system_admin && !context.organizations.contains(&form.organization) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        let directory = self
            .hidden_directory(
                &form.organization,
                form.id.as_str(),
                NodeRole::RequestAttachment,
                &context.user,
                storage,
            )
            .await?;
        self.place_hidden_file(&context.user, &directory, name, staged, storage)
            .await
    }

    /// The attachment, if the caller uploaded it or can reach the request
    /// that lists it.
    ///
    /// # Errors
    /// [`DbError::Domain`] with one refusal for every way of not reaching it.
    pub async fn readable_request_attachment(
        &self,
        context: &AuthContext,
        node: &StorageNodeId,
    ) -> DbResult<StorageNode> {
        let refuse = || DbError::conflict(messages::FORBIDDEN);
        let record = self
            .hidden_file(node, NodeRole::RequestAttachment)
            .await?
            .ok_or_else(refuse)?;
        // 上げた本人は、提出の前でも読み返せる。
        if matches!(&record.meta.created_by, ActorRef::User(who) if *who == context.user) {
            return Ok(record);
        }
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM request WHERE $node IN attachments LIMIT 1"
            ))
            .bind(("node", node.as_str().to_string()))
            .await?
            .take(0)?;
        let requests: Vec<cobalt_core::models::request::Request> = rows_to_models(rows)?;
        let request = requests.into_iter().next().ok_or_else(refuse)?;
        self.require_visible_request(&context.user, &request.id)
            .await?;
        Ok(record)
    }

    /// A live file whose directory has the given hidden role.
    async fn hidden_file(
        &self,
        node: &StorageNodeId,
        role: NodeRole,
    ) -> DbResult<Option<StorageNode>> {
        let Some(record) = self
            .find_storage_node(node)
            .await?
            .filter(|record| record.meta.is_active() && record.kind == NodeKind::File)
        else {
            return Ok(None);
        };
        let Some(parent) = record.parent.clone() else {
            return Ok(None);
        };
        let Some(directory) = self.find_storage_node(&parent).await? else {
            return Ok(None);
        };
        Ok((directory.node_role == role).then_some(record))
    }

    /// `<organization>/<name>/` with the given role, made if absent.
    ///
    /// Mirrors `provision_attachment_directory` in `chat_spaces.rs`, except
    /// that it is lazy: most tickets never get a file.
    async fn hidden_directory(
        &self,
        organization: &OrganizationId,
        name: &str,
        role: NodeRole,
        actor: &UserId,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let record = self
            .find_organization(organization)
            .await?
            .ok_or_else(|| DbError::conflict(DIR_FAILED))?;
        let parent = self
            .find_storage_node_by_path(&record.name)
            .await?
            .ok_or_else(|| DbError::conflict(DIR_FAILED))?;
        if let Some(existing) = self.find_child_by_name(&parent.id, name).await? {
            // 同じ名前が別の用途で使われていたら作らない。ID は衝突しない
            // 前提だが、黙って混ぜるよりは断る。
            if existing.node_role == role && existing.kind == NodeKind::Directory {
                return Ok(existing);
            }
            return Err(DbError::conflict(DIR_FAILED));
        }

        let fs_path =
            join_relative(&record.name, name).map_err(|_| DbError::conflict(DIR_FAILED))?;
        storage
            .create_directory(&fs_path)
            .await
            .map_err(|_| DbError::conflict(DIR_FAILED))?;
        self.ensure_directory_node(
            DirectorySpec {
                fs_path: &fs_path,
                name,
                parent: Some(&parent.id),
                organization: Some(organization),
                node_role: role,
                owner_user: None,
            },
            ActorRef::User(actor.clone()),
        )
        .await
    }

    /// Move staged bytes into a hidden directory and record the file.
    ///
    /// No ACL: reaching the file goes through the ticket or the request.
    async fn place_hidden_file(
        &self,
        actor: &UserId,
        directory: &StorageNode,
        name: &str,
        staged: &Staged,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let name = cobalt_core::files::validate_file_name(name)?;
        let limit = self.system_setting().await?.max_file_size_gb;
        if cobalt_core::files::exceeds_size_limit(staged.size, limit) {
            return Err(DbError::conflict("ファイルサイズが上限を超えています"));
        }
        let name = self.free_hidden_name(&directory.id, &name).await?;

        let fs_path = join_relative(&directory.fs_path, &name)
            .map_err(|error| DbError::conflict(error.to_string()))?;
        storage
            .place_staged(staged, &fs_path)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;

        let now = Utc::now();
        let node = StorageNode {
            id: StorageNodeId::generate(),
            kind: NodeKind::File,
            name: name.clone(),
            parent: Some(directory.id.clone()),
            organization: directory.organization.clone(),
            node_role: NodeRole::Normal,
            owner_user: None,
            acl: Vec::new(),
            size: Some(staged.size),
            content_type: Some(cobalt_storage::content_type_for(&name)),
            editable_text: false,
            fs_path,
            content_hash: Some(staged.hash.clone()),
            meta: Meta::created(ActorRef::User(actor.clone()), now),
        };
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// A name free inside the directory, numbered if need be.
    async fn free_hidden_name(&self, directory: &StorageNodeId, name: &str) -> DbResult<String> {
        if self.find_child_by_name(directory, name).await?.is_none() {
            return Ok(name.to_string());
        }
        let (stem, suffix) = match name.rfind('.') {
            Some(at) if at > 0 => name.split_at(at),
            _ => (name, ""),
        };
        for number in 2..1000 {
            let candidate = format!("{stem} ({number}){suffix}");
            if self
                .find_child_by_name(directory, &candidate)
                .await?
                .is_none()
            {
                return Ok(candidate);
            }
        }
        Err(DbError::conflict(messages::NAME_DUPLICATE))
    }
}
