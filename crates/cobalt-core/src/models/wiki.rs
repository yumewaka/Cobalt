//! Wiki pages (`design/07_data_model.md` §8.1).
//!
//! A page is private to its author until published, and publication never
//! reaches outside the author's own organization (`design/08_authz.md` §6).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{OrganizationId, UserId, WikiPageId};
use crate::models::common::{Meta, PermissionEntry};

/// Whether the page is visible to anyone but its author and editors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WikiStatus {
    Private,
    Published,
}

/// How far a published page reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishScope {
    /// The whole organization.
    Organization,
    /// The listed departments only.
    Departments,
}

/// A Markdown page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPage {
    pub id: WikiPageId,
    /// The author's organization, and the ceiling of the publication scope.
    pub organization: OrganizationId,
    /// Only the author may change the publication settings or delete the page.
    pub author: UserId,
    /// Duplicates are allowed; the UI merely warns.
    pub title: String,
    pub body: String,
    pub status: WikiStatus,
    /// Required once `status` is [`WikiStatus::Published`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_scope: Option<PublishScope>,
    /// Departments of the author's own organization; `level` is always `view`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publish_departments: Vec<PermissionEntry>,
    pub include_descendant_departments: bool,
    /// Users granted the right to edit the body; `level` is always `edit`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editors: Vec<PermissionEntry>,
    /// Last change to the body, used to detect a concurrent edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_updated_at: Option<DateTime<Utc>>,
    #[serde(flatten)]
    pub meta: Meta,
}
