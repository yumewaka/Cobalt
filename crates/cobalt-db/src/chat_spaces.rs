//! Chat spaces (F-07, screen S-06).
//!
//! Membership is resolved, never materialised: an organization or a department
//! may be a member, and who that covers follows the affiliations of the moment
//! (`design/09_runtime_spec.md` §4.3). Nothing here writes a member list out,
//! so a transfer takes effect on the next read without a sweep.
//!
//! Attachments live in `<organization name>/<space id>/`, made together with
//! the space. That directory is never listed in the storage screen; access to
//! what is inside is decided by the space's permission, not by a storage ACL
//! (`design/08_authz.md` §4.3).

use chrono::Utc;
use cobalt_core::authz::{can_administer_space, chat_space_level, AuthContext};
use cobalt_core::ids::{ChatSpaceId, OrganizationId, StorageNodeId, UserId};
use cobalt_core::messages;
use cobalt_core::models::chat::ChatSpace;
use cobalt_core::models::common::{ActorRef, Meta, PermissionEntry, PermissionLevel, PrincipalRef};
use cobalt_core::models::storage::NodeRole;
use cobalt_storage::{join_relative, StorageRoot};

use crate::error::{DbError, DbResult};
use crate::rows::{first_row_to_model, rows_to_models, SELECT_ID};
use crate::storage_nodes::DirectorySpec;
use crate::store::Db;

impl Db {
    /// Fetch one space by identifier, disabled ones included.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_chat_space(&self, id: &ChatSpaceId) -> DbResult<Option<ChatSpace>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('chat_space', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Every active space, for the caller to filter by permission.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    async fn all_active_spaces(&self) -> DbResult<Vec<ChatSpace>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM chat_space WHERE disabled = false"
            ))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// The spaces the viewer may open, by name.
    ///
    /// Membership is resolved here rather than queried, because an
    /// organization or department entry covers whoever belongs to it right now
    /// (`design/09_runtime_spec.md` §4.3).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn visible_chat_spaces(&self, context: &AuthContext) -> DbResult<Vec<ChatSpace>> {
        let mut spaces = self.all_active_spaces().await?;
        spaces.retain(|space| chat_space_level(context, space).is_some());
        spaces.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(spaces)
    }

    /// Fetch a space the viewer may open, refusing without revealing whether
    /// it exists (`design/08_authz.md` §11).
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」.
    pub async fn require_visible_space(
        &self,
        context: &AuthContext,
        id: &ChatSpaceId,
    ) -> DbResult<ChatSpace> {
        self.find_chat_space(id)
            .await?
            .filter(|space| space.meta.is_active())
            .filter(|space| chat_space_level(context, space).is_some())
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))
    }

    /// Fetch a space the viewer may rename, delete or re-staff (§4.1).
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」 — the
    /// same refusal as an invisible space, so the two cannot be told apart.
    pub async fn require_administrable_space(
        &self,
        context: &AuthContext,
        id: &ChatSpaceId,
    ) -> DbResult<ChatSpace> {
        let space = self.require_visible_space(context, id).await?;
        if !can_administer_space(context, &space) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        Ok(space)
    }

    /// Create a space and the directory its attachments will go to (E-06-02).
    ///
    /// The directory comes first: if it cannot be made, no space is written
    /// (E-06-03). The creator always ends up with an edit entry, whatever the
    /// caller passed.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「添付用の領域を作成できませんでした…」 when the
    /// storage root is unusable, or when the creator belongs to no
    /// organization and there is nowhere to put the directory.
    pub async fn create_chat_space(
        &self,
        context: &AuthContext,
        name: &str,
        members: Vec<PermissionEntry>,
        storage: Option<&StorageRoot>,
    ) -> DbResult<ChatSpace> {
        let name = cobalt_core::validation::validate_name("name", name)?;
        let organization = self.home_organization_of(context).await?;
        self.check_member_targets(&organization, &members).await?;

        let id = ChatSpaceId::generate();
        let attachment_dir = self
            .provision_attachment_directory(&organization, &id, &context.user, storage)
            .await?;

        let mut members = members;
        grant_edit_to_creator(&mut members, &context.user);

        let space = ChatSpace {
            id,
            name,
            owner_organization: organization,
            members,
            attachment_dir,
            meta: Meta::created(ActorRef::User(context.user.clone()), Utc::now()),
        };
        self.save_chat_space(&space).await?;
        Ok(space)
    }

    /// Make `<organization name>/<space id>/` on disk and record it.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「添付用の領域を作成できませんでした…」 when the
    /// root is absent or the directory cannot be made.
    async fn provision_attachment_directory(
        &self,
        organization: &OrganizationId,
        space: &ChatSpaceId,
        actor: &UserId,
        storage: Option<&StorageRoot>,
    ) -> DbResult<StorageNodeId> {
        let Some(storage) = storage else {
            return Err(DbError::conflict(messages::SPACE_DIR_FAILED));
        };
        let record = self
            .find_organization(organization)
            .await?
            .ok_or_else(|| DbError::conflict(messages::SPACE_DIR_FAILED))?;
        let parent = self
            .find_storage_node_by_path(&record.name)
            .await?
            .ok_or_else(|| DbError::conflict(messages::SPACE_DIR_FAILED))?;

        let fs_path = join_relative(&record.name, space.as_str())
            .map_err(|_| DbError::conflict(messages::SPACE_DIR_FAILED))?;
        storage
            .create_directory(&fs_path)
            .await
            .map_err(|_| DbError::conflict(messages::SPACE_DIR_FAILED))?;

        let node = self
            .ensure_directory_node(
                DirectorySpec {
                    fs_path: &fs_path,
                    name: space.as_str(),
                    parent: Some(&parent.id),
                    organization: Some(organization),
                    node_role: NodeRole::ChatAttachment,
                    owner_user: None,
                },
                ActorRef::User(actor.clone()),
            )
            .await?;
        Ok(node.id)
    }

    /// The organization a new space belongs to: the creator's own.
    ///
    /// A member of more than one gets the first by identifier, which is stable
    /// and does not depend on the order affiliations were written in.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the creator belongs to no active organization.
    async fn home_organization_of(&self, context: &AuthContext) -> DbResult<OrganizationId> {
        let mut organizations: Vec<&OrganizationId> = context.organizations.iter().collect();
        organizations.sort_by_key(|organization| organization.as_str());
        organizations
            .first()
            .map(|organization| (*organization).clone())
            .ok_or_else(|| DbError::conflict(messages::SPACE_DIR_FAILED))
    }

    /// Put a file into a space's attachment directory, from bytes in hand
    /// (`design/09_runtime_spec.md` §4.3).
    ///
    /// # Errors
    /// As [`Self::store_staged_space_attachment`].
    pub async fn store_space_attachment(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        name: &str,
        content: &[u8],
        storage: &StorageRoot,
    ) -> DbResult<cobalt_core::models::storage::StorageNode> {
        let staged = storage
            .stage_bytes(content)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;
        self.store_staged_space_attachment(context, space, name, staged, storage)
            .await
    }

    /// Put a file that has arrived into the incoming area in a space's
    /// attachment directory (`design/09_runtime_spec.md` §4.3). A name already
    /// taken is numbered rather than refused — the sender cannot see the
    /// directory to choose another.
    ///
    /// The staged bytes are removed whether or not this succeeds.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller may not see the space, the name is
    /// unusable or the size passes the configured limit.
    pub async fn store_staged_space_attachment(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        name: &str,
        staged: cobalt_storage::Staged,
        storage: &StorageRoot,
    ) -> DbResult<cobalt_core::models::storage::StorageNode> {
        let outcome = self
            .place_space_attachment(context, space, name, &staged, storage)
            .await;
        if outcome.is_err() {
            storage.discard_staged(&staged).await;
        }
        outcome
    }

    async fn place_space_attachment(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        name: &str,
        staged: &cobalt_storage::Staged,
        storage: &StorageRoot,
    ) -> DbResult<cobalt_core::models::storage::StorageNode> {
        use cobalt_core::models::storage::{NodeKind, StorageNode};

        let record = self.require_visible_space(context, space).await?;
        let directory = self
            .find_storage_node(&record.attachment_dir)
            .await?
            .ok_or_else(|| DbError::conflict(messages::SPACE_DIR_FAILED))?;

        let name = cobalt_core::files::validate_file_name(name)?;
        let limit = self.system_setting().await?.max_file_size_gb;
        if cobalt_core::files::exceeds_size_limit(staged.size, limit) {
            return Err(DbError::conflict("ファイルサイズが上限を超えています"));
        }
        let name = self.free_attachment_name(&directory.id, &name).await?;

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
            node_role: cobalt_core::models::storage::NodeRole::Normal,
            owner_user: None,
            // No ACL: reaching this file goes through the space (§4.3).
            acl: Vec::new(),
            size: Some(staged.size),
            content_type: Some(cobalt_storage::content_type_for(&name)),
            editable_text: false,
            fs_path,
            content_hash: Some(staged.hash.clone()),
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// A name free inside the attachment directory, numbered if need be.
    async fn free_attachment_name(
        &self,
        directory: &StorageNodeId,
        name: &str,
    ) -> DbResult<String> {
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

    /// Fetch an attachment the viewer may read, judged by the space it hangs
    /// in rather than by a storage ACL (§4.3).
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」, the
    /// same refusal whether the file is absent or merely out of reach.
    pub async fn readable_attachment(
        &self,
        context: &AuthContext,
        node: &StorageNodeId,
    ) -> DbResult<cobalt_core::models::storage::StorageNode> {
        let refuse = || DbError::conflict(messages::FORBIDDEN);
        let record = self
            .find_storage_node(node)
            .await?
            .filter(|record| record.meta.is_active())
            .ok_or_else(refuse)?;
        let parent = record.parent.clone().ok_or_else(refuse)?;
        let directory = self.find_storage_node(&parent).await?.ok_or_else(refuse)?;
        if directory.node_role != NodeRole::ChatAttachment {
            return Err(refuse());
        }
        let space = self
            .space_of_attachment_directory(&directory.id)
            .await?
            .ok_or_else(refuse)?;
        self.require_visible_space(context, &space).await?;
        Ok(record)
    }

    /// Which space owns an attachment directory.
    async fn space_of_attachment_directory(
        &self,
        directory: &StorageNodeId,
    ) -> DbResult<Option<ChatSpaceId>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM chat_space WHERE attachment_dir = $directory LIMIT 1"
            ))
            .bind(("directory", directory.as_str().to_string()))
            .await?
            .take(0)?;
        let found: Option<ChatSpace> = first_row_to_model(rows)?;
        Ok(found.map(|space| space.id))
    }

    /// Rename a space (E-06-19 → 保存).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller may not administer the space or the
    /// name is invalid.
    pub async fn rename_chat_space(
        &self,
        context: &AuthContext,
        id: &ChatSpaceId,
        name: &str,
    ) -> DbResult<ChatSpace> {
        let mut space = self.require_administrable_space(context, id).await?;
        space.name = cobalt_core::validation::validate_name("name", name)?;
        space
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_chat_space(&space).await?;
        Ok(space)
    }

    /// Replace the membership (E-06-20 to E-06-22).
    ///
    /// The list is taken whole, so a removal is simply an absence. What it
    /// must never produce is a space nobody can administer, which would leave
    /// the settings unreachable for good.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「編集権限を持つメンバーが必要です」 when no edit
    /// entry survives, or when an entry names a principal that does not exist.
    pub async fn set_chat_space_members(
        &self,
        context: &AuthContext,
        id: &ChatSpaceId,
        members: Vec<PermissionEntry>,
    ) -> DbResult<ChatSpace> {
        let mut space = self.require_administrable_space(context, id).await?;
        if !members
            .iter()
            .any(|entry| entry.level == PermissionLevel::Edit)
        {
            return Err(DbError::conflict(messages::SPACE_NEEDS_EDITOR));
        }
        self.check_member_targets(&space.owner_organization, &members)
            .await?;
        // An edit entry that covers nobody is the same as none at all.
        if self.editors_of(&members).await?.is_empty() {
            return Err(DbError::conflict(messages::SPACE_NEEDS_EDITOR));
        }

        space.members = members;
        space
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_chat_space(&space).await?;
        Ok(space)
    }

    /// Disable a space (E-06-23).
    ///
    /// The messages and the attachment directory are left as they are: the
    /// history stays readable to an audit, and nothing is removed from disk on
    /// the system's own initiative (`design/09_runtime_spec.md` §2.3).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller may not administer the space.
    pub async fn disable_chat_space(
        &self,
        context: &AuthContext,
        id: &ChatSpaceId,
    ) -> DbResult<()> {
        let mut space = self.require_administrable_space(context, id).await?;
        space
            .meta
            .disable(ActorRef::User(context.user.clone()), Utc::now());
        self.save_chat_space(&space).await
    }

    /// Write a space back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_chat_space(&self, space: &ChatSpace) -> DbResult<()> {
        let content = crate::rows::content_of(space)?;
        self.inner
            .query("UPSERT type::record('chat_space', $key) CONTENT $content")
            .bind(("key", space.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// Refuse a member entry whose principal does not exist or is disabled.
    ///
    /// Unlike a storage ACL, a space may name another organization's people on
    /// purpose (`design/screen_chat.md` §7, 越境メンバー), so belonging
    /// elsewhere is not by itself a reason to refuse.
    ///
    /// # Errors
    /// [`DbError::Domain`] naming no principal in particular, so the check
    /// cannot be used to discover who exists.
    async fn check_member_targets(
        &self,
        _organization: &OrganizationId,
        members: &[PermissionEntry],
    ) -> DbResult<()> {
        for entry in members {
            let exists = match &entry.principal {
                PrincipalRef::Organization(id) => self
                    .find_organization(id)
                    .await?
                    .is_some_and(|record| record.meta.is_active()),
                PrincipalRef::Department(id) => self
                    .find_department(id)
                    .await?
                    .is_some_and(|record| record.meta.is_active()),
                PrincipalRef::User(id) => self
                    .find_user(id)
                    .await?
                    .is_some_and(|record| record.meta.is_active()),
            };
            if !exists {
                return Err(DbError::conflict(messages::NOT_FOUND));
            }
        }
        Ok(())
    }

    /// The users a set of entries covers right now, at `level` or better.
    ///
    /// Organization and department entries are expanded through the current
    /// affiliations, and a user reached by more than one entry appears once
    /// (`design/08_notification.md` §1).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn members_at_least(
        &self,
        members: &[PermissionEntry],
        level: PermissionLevel,
    ) -> DbResult<Vec<UserId>> {
        let mut found: Vec<UserId> = Vec::new();
        for entry in members {
            if !entry.level.satisfies(level) {
                continue;
            }
            for user in self.expand_principal(&entry.principal).await? {
                if !found.contains(&user) {
                    found.push(user);
                }
            }
        }
        found.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        Ok(found)
    }

    /// The users an entry list can administer with.
    async fn editors_of(&self, members: &[PermissionEntry]) -> DbResult<Vec<UserId>> {
        self.members_at_least(members, PermissionLevel::Edit).await
    }

    /// The active users one principal stands for.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn expand_principal(&self, principal: &PrincipalRef) -> DbResult<Vec<UserId>> {
        let affiliations = match principal {
            PrincipalRef::User(id) => {
                let active = self
                    .find_user(id)
                    .await?
                    .is_some_and(|record| record.meta.is_active());
                return Ok(if active { vec![id.clone()] } else { Vec::new() });
            }
            PrincipalRef::Organization(id) => self.list_affiliations_of_organization(id).await?,
            PrincipalRef::Department(id) => self.list_affiliations_of_department(id).await?,
        };

        let mut found: Vec<UserId> = Vec::new();
        for affiliation in affiliations {
            if found.contains(&affiliation.user) {
                continue;
            }
            let active = self
                .find_user(&affiliation.user)
                .await?
                .is_some_and(|record| record.meta.is_active());
            if active {
                found.push(affiliation.user);
            }
        }
        Ok(found)
    }
}

/// Make sure the creator can always reach the settings of what they made.
fn grant_edit_to_creator(members: &mut Vec<PermissionEntry>, creator: &UserId) {
    let principal = PrincipalRef::User(creator.clone());
    if let Some(existing) = members
        .iter_mut()
        .find(|entry| entry.principal == principal)
    {
        existing.level = PermissionLevel::Edit;
        return;
    }
    members.push(PermissionEntry::direct(
        principal,
        PermissionLevel::Edit,
        creator.clone(),
        Utc::now(),
    ));
}
