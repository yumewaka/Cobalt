//! The metadata half of the web storage (`design/07_data_model.md` §5.1).
//!
//! The bytes are [`cobalt_storage`]'s business; this module owns the records
//! that give them a name, a place in the tree and an ACL. The two are kept in
//! step by [`crate::provisioning`], which is the only place that writes both.

use chrono::Utc;
use cobalt_core::ids::{OrganizationId, StorageNodeId, UserId};
use cobalt_core::models::common::{ActorRef, Meta, PermissionEntry, PermissionLevel, PrincipalRef};
use cobalt_core::models::storage::{NodeKind, NodeRole, StorageNode};

use crate::error::DbResult;
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// Where a directory belongs and what it is for.
///
/// Gathered into one value because the parts only make sense together: the
/// path, the role and the owner have to agree.
#[derive(Debug, Clone, Copy)]
pub struct DirectorySpec<'a> {
    /// Position relative to the storage root.
    pub fs_path: &'a str,
    pub name: &'a str,
    pub parent: Option<&'a StorageNodeId>,
    pub organization: Option<&'a OrganizationId>,
    pub node_role: NodeRole,
    /// Required when `node_role` is [`NodeRole::PersonalUser`].
    pub owner_user: Option<&'a UserId>,
}

impl Db {
    /// Fetch one node by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_storage_node(&self, id: &StorageNodeId) -> DbResult<Option<StorageNode>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('storage_node', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Fetch one node by its position under the storage root.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_storage_node_by_path(&self, fs_path: &str) -> DbResult<Option<StorageNode>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM storage_node WHERE fs_path = $path LIMIT 1"
            ))
            .bind(("path", fs_path.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// The children of a directory.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_storage_children(
        &self,
        parent: &StorageNodeId,
    ) -> DbResult<Vec<StorageNode>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM storage_node \
                 WHERE parent = $parent AND disabled = false ORDER BY name ASC"
            ))
            .bind(("parent", parent.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Write a node, creating or replacing it.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_storage_node(&self, node: &StorageNode) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('storage_node', $key) CONTENT $body")
            .bind(("key", node.id.as_str().to_string()))
            .bind(("body", content_of(node)?))
            .await?
            .check()?;
        Ok(())
    }

    /// The single root node, created on first use.
    ///
    /// It is never listed and never reachable; it exists so every other node
    /// has a parent (`design/08_authz.md` §5.4).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn storage_root_node(&self) -> DbResult<StorageNode> {
        if let Some(existing) = self.find_storage_node_by_path("").await? {
            return Ok(existing);
        }
        let node = StorageNode {
            id: StorageNodeId::generate(),
            kind: NodeKind::Directory,
            name: "root".to_string(),
            parent: None,
            organization: None,
            node_role: NodeRole::Root,
            owner_user: None,
            acl: Vec::new(),
            size: None,
            content_type: None,
            editable_text: false,
            fs_path: String::new(),
            content_hash: None,
            meta: Meta::created(ActorRef::System, Utc::now()),
        };
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// Fetch the node at `fs_path`, creating a directory there when it is
    /// missing.
    ///
    /// Idempotent, which is what lets the startup reconciliation and the
    /// per-operation provisioning share one path
    /// (`design/09_runtime_spec.md` §2.3).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn ensure_directory_node(
        &self,
        spec: DirectorySpec<'_>,
        actor: ActorRef,
    ) -> DbResult<StorageNode> {
        if let Some(existing) = self.find_storage_node_by_path(spec.fs_path).await? {
            return Ok(existing);
        }
        let node = StorageNode {
            id: StorageNodeId::generate(),
            kind: NodeKind::Directory,
            name: spec.name.to_string(),
            parent: spec.parent.cloned(),
            organization: spec.organization.cloned(),
            node_role: spec.node_role,
            owner_user: spec.owner_user.cloned(),
            acl: Vec::new(),
            size: None,
            content_type: None,
            editable_text: false,
            fs_path: spec.fs_path.to_string(),
            content_hash: None,
            meta: Meta::created(actor, Utc::now()),
        };
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// Give `principal` at least `level` on `node`, if it does not have it.
    ///
    /// Automatic grants only ever add: an entry that is already as strong is
    /// left alone, and nothing is ever weakened or taken away
    /// (`design/08_authz.md` §5.3).
    ///
    /// Returns whether anything changed.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn grant_on_node_if_absent(
        &self,
        node: &mut StorageNode,
        principal: PrincipalRef,
        level: PermissionLevel,
        granted_by: &UserId,
    ) -> DbResult<bool> {
        let already_covered = node
            .acl
            .iter()
            .any(|entry| entry.principal == principal && entry.level.satisfies(level));
        if already_covered {
            return Ok(false);
        }
        node.acl.push(PermissionEntry::direct(
            principal,
            level,
            granted_by.clone(),
            Utc::now(),
        ));
        self.save_storage_node(node).await?;
        Ok(true)
    }
}
