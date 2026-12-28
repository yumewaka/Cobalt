//! Working the storage tree (F-08, screen S-07).
//!
//! Two things distinguish this from ordinary CRUD.
//!
//! First, permission never inherits down the tree
//! (`design/08_authz.md` §5.1): each node is judged by its own ACL, and
//! 「配下へ適用」 is a *copy* made when it is invoked, not a rule consulted
//! later. That keeps a listing from having to walk to the root.
//!
//! Second, the bytes and the record must not drift
//! (`design/09_runtime_spec.md` §2.2): content is written first and the record
//! second, and the caller undoes the file-system step if the record cannot be
//! written. A record whose bytes have gone missing is shown as such and never
//! deleted on the system's own initiative (§2.3).

use chrono::Utc;
use cobalt_core::authz::{
    can_list_storage_node, can_modify_storage_node, can_write_into_directory, storage_node_level,
    AuthContext,
};
use cobalt_core::ids::{OrganizationId, StorageNodeId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta, PermissionEntry, PermissionLevel, PrincipalRef};
use cobalt_core::models::storage::{NodeKind, NodeRole, StorageNode};
use cobalt_storage::{join_relative, Staged, StorageRoot, PERSONAL_ROOT_NAME};

use crate::error::{DbError, DbResult};
use crate::rows::{rows_to_models, SELECT_ID};
use crate::store::Db;

/// Most nodes one 「配下へ適用」 will touch in a single operation.
///
/// `design/08_authz.md` §12.2 left the bound to the build phase. At the
/// assumed scale — a directory of at most 1,000 entries
/// (`design/05_non_functional.md` §2) — a few thousand covers a deep subtree,
/// and stopping there keeps one careless click from rewriting the whole
/// organization.
pub const APPLY_TO_DESCENDANTS_LIMIT: usize = 5_000;

/// Where a node sits, for the breadcrumb (C-07-02).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub id: StorageNodeId,
    /// The name, or `None` when the viewer may not see this ancestor — the
    /// path is still shown, with the step marked (`design/08_authz.md` §5.1).
    pub name: Option<String>,
}

impl Db {
    /// The nodes the storage screen starts from (`design/screen_storage.md`
    /// §7): the organization directories the viewer belongs to, their own
    /// personal area, and anything shared with them whose parent they cannot
    /// see.
    ///
    /// `all_organizations` is the 「全組織を表示」 toggle, which only a member
    /// of the 「管理者」 organization may turn on (C-07-13).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn storage_roots(
        &self,
        context: &AuthContext,
        all_organizations: bool,
    ) -> DbResult<Vec<StorageNode>> {
        let mut roots: Vec<StorageNode> = Vec::new();

        let organizations: Vec<OrganizationId> = if all_organizations && context.is_system_admin {
            self.list_organizations(false)
                .await?
                .into_iter()
                .map(|organization| organization.id)
                .collect()
        } else {
            context.organizations.iter().cloned().collect()
        };
        for organization in organizations {
            let Some(record) = self.find_organization(&organization).await? else {
                continue;
            };
            if let Some(node) = self.find_storage_node_by_path(&record.name).await? {
                if node.meta.is_active() && can_list_storage_node(context, &node) {
                    roots.push(node);
                }
            }
        }

        // The personal area appears as one node called 個人用; its container is
        // never listed (`design/08_authz.md` §5.4).
        for node in self.personal_areas_of(&context.user).await? {
            roots.push(node);
        }

        // Something shared directly, sitting under a directory the viewer
        // cannot see, would otherwise be unreachable (§5.1).
        for node in self.nodes_granted_to(context).await? {
            if roots.iter().any(|held| held.id == node.id) {
                continue;
            }
            let parent_visible = match &node.parent {
                None => false,
                Some(parent) => self
                    .find_storage_node(parent)
                    .await?
                    .is_some_and(|parent| can_list_storage_node(context, &parent)),
            };
            if !parent_visible && can_list_storage_node(context, &node) {
                roots.push(node);
            }
        }

        roots.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(roots)
    }

    /// The personal areas belonging to `user`.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn personal_areas_of(&self, user: &UserId) -> DbResult<Vec<StorageNode>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM storage_node \
                 WHERE owner_user = $user AND node_role = 'personal_user' AND disabled = false"
            ))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Nodes whose ACL names the viewer or one of their departments.
    async fn nodes_granted_to(&self, context: &AuthContext) -> DbResult<Vec<StorageNode>> {
        let mut principals: Vec<String> = vec![context.user.as_str().to_string()];
        principals.extend(
            context
                .departments
                .iter()
                .map(|department| department.as_str().to_string()),
        );
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM storage_node \
                 WHERE disabled = false AND acl[WHERE principal.ref IN $principals]"
            ))
            .bind(("principals", principals))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// What the viewer may see inside `parent`.
    ///
    /// # Errors
    /// [`DbError::Domain`] with 「この情報を参照する権限がありません」 when the
    /// directory itself is out of reach.
    pub async fn list_visible_children(
        &self,
        context: &AuthContext,
        parent: &StorageNodeId,
    ) -> DbResult<Vec<StorageNode>> {
        let directory = self.require_visible_node(context, parent).await?;
        if !directory.is_directory() {
            return Err(DbError::conflict("ディレクトリではありません"));
        }
        let mut children = self.list_storage_children(parent).await?;
        children.retain(|child| can_list_storage_node(context, child));
        children.sort_by(|left, right| {
            // Directories first, then by name — the order the wireframe shows.
            right
                .is_directory()
                .cmp(&left.is_directory())
                .then_with(|| left.name.cmp(&right.name))
        });
        Ok(children)
    }

    /// Fetch a node the viewer may at least see, refusing without revealing
    /// whether it exists (`design/08_authz.md` §11).
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」.
    pub async fn require_visible_node(
        &self,
        context: &AuthContext,
        id: &StorageNodeId,
    ) -> DbResult<StorageNode> {
        let node = self
            .find_storage_node(id)
            .await?
            .filter(|node| node.meta.is_active())
            .filter(|node| storage_node_level(context, node).is_some())
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))?;
        Ok(node)
    }

    /// Fetch a node the viewer may change.
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」.
    pub async fn require_editable_node(
        &self,
        context: &AuthContext,
        id: &StorageNodeId,
    ) -> DbResult<StorageNode> {
        let node = self.require_visible_node(context, id).await?;
        if !can_modify_storage_node(context, &node) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        Ok(node)
    }

    /// The path from a root down to `node`, oldest first.
    ///
    /// An ancestor the viewer cannot see is included without its name, so the
    /// shape of the path is honest without disclosing what is in it.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn breadcrumb(
        &self,
        context: &AuthContext,
        node: &StorageNode,
    ) -> DbResult<Vec<Crumb>> {
        let mut crumbs = Vec::new();
        let mut current = node.parent.clone();
        // Bounded: the tree cannot be deeper than the number of nodes, and a
        // corrupted parent link must not spin here.
        for _ in 0..64 {
            let Some(at) = current else { break };
            let Some(record) = self.find_storage_node(&at).await? else {
                break;
            };
            if record.node_role == NodeRole::Root {
                break;
            }
            // Structural containers are not places a person can be: the trail
            // steps over 「個人用」 and the chat-attachment directory rather
            // than showing an empty rung (`design/screen_storage.md` §7,
            // 一覧に出さないもの).
            if !record.node_role.is_listable() {
                current = record.parent.clone();
                continue;
            }
            let name = can_list_storage_node(context, &record).then(|| display_name(&record));
            crumbs.push(Crumb {
                id: record.id.clone(),
                name,
            });
            current = record.parent.clone();
        }
        crumbs.reverse();
        Ok(crumbs)
    }

    /// Create a directory inside `parent`.
    ///
    /// The bytes come first: a record is only written once the directory
    /// exists (§2.2). The creator gets edit rights automatically
    /// (`design/08_authz.md` §5.3).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the name is taken, the caller may not write
    /// here, or the directory cannot be created on disk.
    pub async fn create_directory(
        &self,
        context: &AuthContext,
        parent: &StorageNodeId,
        name: &str,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let parent_node = self.require_visible_node(context, parent).await?;
        if !can_write_into_directory(context, &parent_node) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        let name = cobalt_core::files::validate_file_name(name)?;
        if self.find_child_by_name(parent, &name).await?.is_some() {
            return Err(DbError::conflict(messages::NAME_DUPLICATE));
        }

        let fs_path = join_relative(&parent_node.fs_path, &name)
            .map_err(|error| DbError::conflict(error.to_string()))?;
        storage
            .create_directory(&fs_path)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;

        let now = Utc::now();
        let actor = ActorRef::User(context.user.clone());
        let node = StorageNode {
            id: StorageNodeId::generate(),
            kind: NodeKind::Directory,
            name,
            parent: Some(parent_node.id.clone()),
            organization: parent_node.organization.clone(),
            node_role: NodeRole::Normal,
            owner_user: None,
            acl: vec![PermissionEntry::direct(
                PrincipalRef::User(context.user.clone()),
                PermissionLevel::Edit,
                context.user.clone(),
                now,
            )],
            size: None,
            content_type: None,
            editable_text: false,
            fs_path: fs_path.clone(),
            content_hash: None,
            meta: Meta::created(actor, now),
        };
        if let Err(error) = self.save_storage_node(&node).await {
            // Undo the directory so nothing is left claiming to be managed.
            let _ = storage.remove_directory(&fs_path).await;
            return Err(error);
        }
        Ok(node)
    }

    /// Put an uploaded file in a directory (E-07-04), from bytes in hand.
    ///
    /// For callers that already hold the whole file (a mail attachment being
    /// kept, a test). A file arriving over the wire goes through
    /// [`Self::store_staged_file`] so it is never held in memory.
    ///
    /// # Errors
    /// As [`Self::store_staged_file`].
    pub async fn store_file(
        &self,
        context: &AuthContext,
        parent: &StorageNodeId,
        name: &str,
        content: &[u8],
        overwrite: bool,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let staged = storage
            .stage_bytes(content)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;
        self.store_staged_file(context, parent, name, staged, overwrite, storage)
            .await
    }

    /// Put a file that has arrived into the incoming area in its place
    /// (E-07-04).
    ///
    /// The staged bytes are removed whether or not this succeeds: a refused
    /// upload must not leave its contents on the disk.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller may not write here, the name is
    /// unusable, the size passes the configured limit, or a file of that name
    /// exists and `overwrite` is false.
    pub async fn store_staged_file(
        &self,
        context: &AuthContext,
        parent: &StorageNodeId,
        name: &str,
        staged: Staged,
        overwrite: bool,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let outcome = self
            .place_file(context, parent, name, &staged, overwrite, storage)
            .await;
        if outcome.is_err() {
            storage.discard_staged(&staged).await;
        }
        outcome
    }

    async fn place_file(
        &self,
        context: &AuthContext,
        parent: &StorageNodeId,
        name: &str,
        staged: &Staged,
        overwrite: bool,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let parent_node = self.require_visible_node(context, parent).await?;
        if !can_write_into_directory(context, &parent_node) {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        let name = cobalt_core::files::validate_file_name(name)?;

        let limit = self.system_setting().await?.max_file_size_gb;
        if cobalt_core::files::exceeds_size_limit(staged.size, limit) {
            return Err(DbError::conflict("ファイルサイズが上限を超えています"));
        }

        let existing = self.find_child_by_name(parent, &name).await?;
        if let Some(existing) = &existing {
            if !overwrite {
                return Err(DbError::conflict("同名のファイルが既に存在します"));
            }
            if existing.is_directory() {
                return Err(DbError::conflict(messages::NAME_DUPLICATE));
            }
            if !can_modify_storage_node(context, existing) {
                return Err(DbError::conflict(messages::FORBIDDEN));
            }
        }

        let fs_path = join_relative(&parent_node.fs_path, &name)
            .map_err(|error| DbError::conflict(error.to_string()))?;
        storage
            .place_staged(staged, &fs_path)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;

        let now = Utc::now();
        let actor = ActorRef::User(context.user.clone());
        let node = match existing {
            Some(mut existing) => {
                existing.size = Some(staged.size);
                existing.content_hash = Some(staged.hash.clone());
                existing.meta.touch(actor, now);
                existing
            }
            None => StorageNode {
                id: StorageNodeId::generate(),
                kind: NodeKind::File,
                name: name.clone(),
                parent: Some(parent_node.id.clone()),
                organization: parent_node.organization.clone(),
                node_role: NodeRole::Normal,
                owner_user: None,
                acl: vec![PermissionEntry::direct(
                    PrincipalRef::User(context.user.clone()),
                    PermissionLevel::Edit,
                    context.user.clone(),
                    now,
                )],
                size: Some(staged.size),
                content_type: Some(cobalt_storage::content_type_for(&name)),
                editable_text: cobalt_core::files::is_editable_text(&name),
                fs_path: fs_path.clone(),
                content_hash: Some(staged.hash.clone()),
                meta: Meta::created(actor, now),
            },
        };
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// Save an in-place edit, refusing when the file changed underneath
    /// (`design/screen_storage.md` E-07-13).
    ///
    /// `expected_hash` is what the editor was opened with; passing `None`
    /// overwrites regardless, which is what 「上書き保存」 does after the
    /// conflict has been shown.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the conflict wording when the fingerprint no
    /// longer matches.
    pub async fn save_text_file(
        &self,
        context: &AuthContext,
        id: &StorageNodeId,
        content: &str,
        expected_hash: Option<&str>,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let mut node = self.require_editable_node(context, id).await?;
        if !node.editable_text {
            return Err(DbError::conflict("このファイルは直接編集できません"));
        }
        if let Some(expected) = expected_hash {
            if node.content_hash.as_deref() != Some(expected) {
                return Err(DbError::conflict(
                    "このファイルは他のユーザーによって更新されました。上書きすると相手の変更が失われます",
                ));
            }
        }
        let bytes = content.as_bytes();
        storage
            .write_file(&node.fs_path, bytes)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;
        node.size = Some(bytes.len() as u64);
        node.content_hash = Some(cobalt_storage::hash_of(bytes));
        node.meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// Rename a node, moving the bytes with it (§2.2, §2.4).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the name is taken, the caller may not change
    /// the node, or the rename fails on disk.
    pub async fn rename_storage_node(
        &self,
        context: &AuthContext,
        id: &StorageNodeId,
        name: &str,
        storage: &StorageRoot,
    ) -> DbResult<StorageNode> {
        let mut node = self.require_editable_node(context, id).await?;
        let name = cobalt_core::files::validate_file_name(name)?;
        if name == node.name {
            return Ok(node);
        }
        let Some(parent) = node.parent.clone() else {
            return Err(DbError::conflict(messages::FORBIDDEN));
        };
        if self.find_child_by_name(&parent, &name).await?.is_some() {
            return Err(DbError::conflict(messages::NAME_DUPLICATE));
        }

        let parent_node = self
            .find_storage_node(&parent)
            .await?
            .ok_or(DbError::NotFound)?;
        let new_path = join_relative(&parent_node.fs_path, &name)
            .map_err(|error| DbError::conflict(error.to_string()))?;
        storage
            .rename(&node.fs_path, &new_path)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;

        let old_path = node.fs_path.clone();
        node.name = name.clone();
        node.fs_path = new_path.clone();
        if node.kind == NodeKind::File {
            node.content_type = Some(cobalt_storage::content_type_for(&name));
            node.editable_text = cobalt_core::files::is_editable_text(&name);
        }
        node.meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        if let Err(error) = self.save_storage_node(&node).await {
            let _ = storage.rename(&new_path, &old_path).await;
            return Err(error);
        }

        // Everything below moved with it, so their recorded positions must
        // follow (§2.4).
        if node.is_directory() {
            for mut descendant in self.descendants_of(id).await? {
                if let Some(tail) = descendant.fs_path.strip_prefix(&format!("{old_path}/")) {
                    descendant.fs_path = format!("{new_path}/{tail}");
                    self.save_storage_node(&descendant).await?;
                }
            }
        }
        Ok(node)
    }

    /// Disable a node, and everything under it when it is a directory.
    ///
    /// The bytes stay where they are: deletion in cobalt is logical, and the
    /// file system is left for the operator to tidy (§2.5).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller may not change the node.
    pub async fn disable_storage_node(
        &self,
        context: &AuthContext,
        id: &StorageNodeId,
    ) -> DbResult<()> {
        let mut node = self.require_editable_node(context, id).await?;
        let now = Utc::now();
        let actor = ActorRef::User(context.user.clone());

        if node.is_directory() {
            for mut descendant in self.descendants_of(id).await? {
                descendant.meta.disable(actor.clone(), now);
                self.save_storage_node(&descendant).await?;
            }
        }
        node.meta.disable(actor, now);
        self.save_storage_node(&node).await?;
        Ok(())
    }

    /// Replace a node's ACL (S-07-2).
    ///
    /// With `apply_to_descendants`, the same entries are copied onto
    /// everything below, each marked with where it came from. That is a copy
    /// made now, not a rule followed later (`design/08_authz.md` §5.1).
    ///
    /// Returns how many nodes were written.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller may not change the node, an entry
    /// names someone outside the node's organization, or the subtree exceeds
    /// [`APPLY_TO_DESCENDANTS_LIMIT`].
    pub async fn set_storage_acl(
        &self,
        context: &AuthContext,
        id: &StorageNodeId,
        entries: Vec<PermissionEntry>,
        apply_to_descendants: bool,
    ) -> DbResult<usize> {
        let mut node = self.require_editable_node(context, id).await?;
        self.check_acl_targets(&node, &entries).await?;

        // Count first. Refusing after the top node had already been written
        // would leave the caller with a change they were told did not happen.
        let descendants = if apply_to_descendants && node.is_directory() {
            let found = self.descendants_of(id).await?;
            if found.len() > APPLY_TO_DESCENDANTS_LIMIT {
                return Err(DbError::conflict(format!(
                    "配下の件数が上限（{APPLY_TO_DESCENDANTS_LIMIT}件）を超えるため適用できません"
                )));
            }
            found
        } else {
            Vec::new()
        };

        let now = Utc::now();
        let actor = ActorRef::User(context.user.clone());
        node.acl = entries.clone();
        node.meta.touch(actor.clone(), now);
        self.save_storage_node(&node).await?;
        let mut written = 1;

        for mut descendant in descendants {
            descendant.acl = entries
                .iter()
                .cloned()
                .map(|mut entry| {
                    entry.inherited_from = Some(node.id.clone());
                    entry
                })
                .collect();
            descendant.meta.touch(actor.clone(), now);
            self.save_storage_node(&descendant).await?;
            written += 1;
        }
        Ok(written)
    }

    /// Refuse an ACL entry naming someone outside the node's organization
    /// (`design/screen_storage.md` §5, `design/08_authz.md` §10).
    async fn check_acl_targets(
        &self,
        node: &StorageNode,
        entries: &[PermissionEntry],
    ) -> DbResult<()> {
        let Some(organization) = &node.organization else {
            return Ok(());
        };
        for entry in entries {
            let belongs = match &entry.principal {
                PrincipalRef::Organization(id) => id == organization,
                PrincipalRef::Department(id) => self
                    .find_department(id)
                    .await?
                    .is_some_and(|department| department.organization == *organization),
                PrincipalRef::User(id) => self
                    .list_affiliations_of_user(id)
                    .await?
                    .iter()
                    .any(|affiliation| affiliation.organization == *organization),
            };
            if !belongs {
                return Err(DbError::conflict(
                    "他組織のユーザ・部署には権限を付与できません",
                ));
            }
        }
        Ok(())
    }

    /// A child of `parent` with this name, disabled ones excluded.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_child_by_name(
        &self,
        parent: &StorageNodeId,
        name: &str,
    ) -> DbResult<Option<StorageNode>> {
        Ok(self
            .list_storage_children(parent)
            .await?
            .into_iter()
            .find(|child| child.name == name))
    }

    /// Everything below `root`, in no particular order.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn descendants_of(&self, root: &StorageNodeId) -> DbResult<Vec<StorageNode>> {
        let mut collected = Vec::new();
        let mut frontier = vec![root.clone()];
        // Bounded so a corrupted parent link cannot loop.
        while let Some(current) = frontier.pop() {
            if collected.len() > APPLY_TO_DESCENDANTS_LIMIT * 2 {
                break;
            }
            for child in self.list_storage_children(&current).await? {
                frontier.push(child.id.clone());
                collected.push(child);
            }
        }
        Ok(collected)
    }

    /// The files under `root` the viewer may take, for a zip download
    /// (`design/screen_storage.md` E-07-07).
    ///
    /// Each entry is the path to use inside the archive and the node itself.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn collect_downloadable(
        &self,
        context: &AuthContext,
        root: &StorageNode,
    ) -> DbResult<Vec<(String, StorageNode)>> {
        if !root.is_directory() {
            return Ok(vec![(display_name(root), root.clone())]);
        }
        let mut collected = Vec::new();
        let mut frontier = vec![(display_name(root), root.clone())];
        while let Some((prefix, current)) = frontier.pop() {
            for child in self.list_storage_children(&current.id).await? {
                // Only what the viewer may see goes into the archive.
                if !can_list_storage_node(context, &child) {
                    continue;
                }
                let path = format!("{prefix}/{}", child.name);
                if child.is_directory() {
                    frontier.push((path, child));
                } else {
                    collected.push((path, child));
                }
            }
        }
        collected.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(collected)
    }
}

/// What the screen calls a node.
///
/// A personal area is shown as 「個人用」 rather than as the user identifier it
/// is named after (`design/screen_storage.md` §7).
pub fn display_name(node: &StorageNode) -> String {
    if node.node_role == NodeRole::PersonalUser {
        PERSONAL_ROOT_NAME.to_string()
    } else {
        node.name.clone()
    }
}
