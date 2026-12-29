//! The web storage tree (`design/07_data_model.md` §5.1).
//!
//! Directories and files are one record type separated by [`NodeKind`]. The
//! bytes live on the server's file system; this record is the metadata that
//! decides naming, reachability and permissions
//! (`design/09_runtime_spec.md` §2.1).

use serde::{Deserialize, Serialize};

use crate::ids::{OrganizationId, StorageNodeId, UserId};
use crate::models::common::{Meta, PermissionEntry};

/// Whether the node is a directory or a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Directory,
    File,
}

/// What the node is for, which decides whether it is listed and whether the
/// storage screen may reach it (`design/08_authz.md` §5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRole {
    /// An ordinary directory or file created by a user.
    Normal,
    /// The storage root. Never listed, never reachable.
    Root,
    /// `<organization name>/` — the top of one organization's area.
    OrgRoot,
    /// `<organization name>/<space id>/` — chat attachments. Not listed; only
    /// reachable through the chat screen (`design/08_authz.md` §4.3).
    ChatAttachment,
    /// `<organization name>/<meeting id>/` — meeting recordings.
    MeetingRecording,
    /// `<organization name>/<issue id>/` — a ticket's attachments. Not
    /// listed; reached through the ticket (`screen_issue.md` E-17-05).
    IssueAttachment,
    /// `<organization name>/<form id>/` — files for `attachment` fields of
    /// requests made from that form. Not listed; reached through the request.
    RequestAttachment,
    /// `<organization name>/個人用/` — the container of personal areas. Not
    /// listed.
    PersonalRoot,
    /// `<organization name>/個人用/<user id>/` — one person's own area.
    PersonalUser,
}

impl NodeRole {
    /// Whether a node of this role may appear in the storage listing at all.
    /// Permission is evaluated separately (`design/08_authz.md` §5.4).
    pub fn is_listable(self) -> bool {
        !matches!(
            self,
            Self::Root
                | Self::ChatAttachment
                | Self::IssueAttachment
                | Self::RequestAttachment
                | Self::PersonalRoot
        )
    }
}

/// A directory or a file in the web storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageNode {
    pub id: StorageNodeId,
    pub kind: NodeKind,
    /// 1–255 characters, unique among the children of `parent`, and free of
    /// characters the file system rejects.
    pub name: String,
    /// Empty only for the single root node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<StorageNodeId>,
    /// Required below an organization directory; empty at the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<OrganizationId>,
    pub node_role: NodeRole,
    /// Required when `node_role` is [`NodeRole::PersonalUser`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_user: Option<UserId>,
    /// Entries are evaluated on their own — a node never inherits from its
    /// parent at decision time (`design/08_authz.md` §5.1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acl: Vec<PermissionEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Whether the file may be edited in place (text formats only, confirmed
    /// 2026-08-08).
    pub editable_text: bool,
    /// Position of the bytes, relative to the storage root.
    pub fs_path: String,
    /// Detects a concurrent change during in-place editing
    /// (`design/09_runtime_spec.md` §2.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl StorageNode {
    /// Whether this node is a directory.
    pub fn is_directory(&self) -> bool {
        self.kind == NodeKind::Directory
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_roles_are_never_listable() {
        assert!(!NodeRole::Root.is_listable());
        assert!(!NodeRole::ChatAttachment.is_listable());
        assert!(!NodeRole::IssueAttachment.is_listable());
        assert!(!NodeRole::RequestAttachment.is_listable());
        assert!(!NodeRole::PersonalRoot.is_listable());
        assert!(NodeRole::Normal.is_listable());
        assert!(NodeRole::OrgRoot.is_listable());
        assert!(NodeRole::MeetingRecording.is_listable());
        assert!(NodeRole::PersonalUser.is_listable());
    }
}
