//! Webストレージ（F-08, screen S-07）.
//!
//! Reading and arranging the tree. The bytes themselves travel over plain HTTP
//! routes rather than server functions — see `cobalt-server`'s `files` module,
//! since a multi-megabyte upload wants a streaming body, not an argument.

use leptos::prelude::*;

use crate::server_fns::views::{AclView, DirectoryView, StorageTreeNode, TextFileView};

/// The roots of the tree: the organizations the viewer belongs to, their
/// personal area, and anything shared with them from outside their reach
/// (`design/screen_storage.md` §7).
///
/// `all_organizations` is the 「全組織を表示」 toggle, honoured only for a
/// member of the 「管理者」 organization (C-07-13).
#[server(GetStorageRoots, "/api")]
pub async fn get_storage_roots(
    all_organizations: bool,
) -> Result<Vec<StorageTreeNode>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let db = &state().db;
    let roots = db
        .storage_roots(&context, all_organizations)
        .await
        .map_err(to_server_error)?;
    let mut nodes = Vec::new();
    for root in roots {
        nodes.push(tree_node(db, &context, &root).await?);
    }
    Ok(nodes)
}

/// The directories inside one directory, for the tree.
#[server(GetStorageBranch, "/api")]
pub async fn get_storage_branch(node_id: String) -> Result<Vec<StorageTreeNode>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::StorageNodeId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;
    let children = db
        .list_visible_children(&context, &id)
        .await
        .map_err(to_server_error)?;

    let mut nodes = Vec::new();
    for child in children.into_iter().filter(|child| child.is_directory()) {
        nodes.push(tree_node(db, &context, &child).await?);
    }
    Ok(nodes)
}

/// Turn a node into a tree entry, working out whether it has directories in it.
#[cfg(feature = "ssr")]
async fn tree_node(
    db: &cobalt_db::Db,
    context: &cobalt_core::authz::AuthContext,
    node: &cobalt_core::models::storage::StorageNode,
) -> Result<StorageTreeNode, ServerFnError> {
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_write_into_directory;

    let children = db
        .list_visible_children(context, &node.id)
        .await
        .map_err(to_server_error)?;
    Ok(StorageTreeNode {
        id: node.id.as_str().to_string(),
        name: cobalt_db::display_name(node),
        has_children: children.iter().any(|child| child.is_directory()),
        can_write: can_write_into_directory(context, node),
    })
}

/// What is inside one directory (S-07-1).
#[server(GetDirectory, "/api")]
pub async fn get_directory(
    node_id: Option<String>,
) -> Result<Option<DirectoryView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use crate::server_fns::views::{CrumbView, StorageRow};
    use cobalt_core::authz::{can_modify_storage_node, can_write_into_directory};
    use cobalt_core::ids::StorageNodeId;

    let context = require_context().await?;
    let app = state();
    let db = &app.db;

    // 指定が無ければ「この人に見える最初の場所」。どこが見えるかを知って
    // いるのはサーバなので、画面側で1つ目の根を選んで渡すのではなく、
    // ここで決める（画面側でやると、根の一覧という資源を別の資源の鍵に
    // 使うことになり、鍵は記憶されるので読み取りが `<Suspense>` の外へ
    // 逃げる——`design/HANDOFF.md` の確定事項 2026-08-29）。
    let id = match node_id {
        Some(given) => parse_id(&given, StorageNodeId::parse)?,
        None => {
            let roots = db
                .storage_roots(&context, false)
                .await
                .map_err(to_server_error)?;
            match roots.first() {
                Some(first) => first.id.clone(),
                None => return Ok(None),
            }
        }
    };

    let directory = db
        .require_visible_node(&context, &id)
        .await
        .map_err(to_server_error)?;
    let children = db
        .list_visible_children(&context, &id)
        .await
        .map_err(to_server_error)?;
    let crumbs = db
        .breadcrumb(&context, &directory)
        .await
        .map_err(to_server_error)?;
    let storage = app.usable_storage().await;

    let mut rows = Vec::new();
    for child in children {
        // A record whose bytes have gone is shown greyed rather than hidden or
        // quietly removed (`design/09_runtime_spec.md` §2.3).
        let content_missing = match (&storage, child.is_directory()) {
            (Some(root), false) => !root.exists(&child.fs_path).await.unwrap_or(false),
            _ => false,
        };
        rows.push(StorageRow {
            id: child.id.as_str().to_string(),
            name: cobalt_db::display_name(&child),
            is_directory: child.is_directory(),
            kind_label: kind_label(&child),
            size_label: size_label(child.size, child.is_directory()),
            updated_label: crate::server_fns::support::format_timestamp(child.meta.updated_at),
            can_edit: can_modify_storage_node(&context, &child),
            editable_text: child.editable_text,
            content_missing,
        });
    }

    Ok(Some(DirectoryView {
        id: directory.id.as_str().to_string(),
        name: cobalt_db::display_name(&directory),
        crumbs: crumbs
            .into_iter()
            .map(|crumb| CrumbView {
                id: crumb.id.as_str().to_string(),
                name: crumb.name,
            })
            .collect(),
        can_write: can_write_into_directory(&context, &directory),
        can_edit: can_modify_storage_node(&context, &directory),
        rows,
    }))
}

/// The 種別 column: the extension in capitals, nothing for a directory.
#[cfg(feature = "ssr")]
fn kind_label(node: &cobalt_core::models::storage::StorageNode) -> String {
    if node.is_directory() {
        return String::new();
    }
    cobalt_core::files::extension_of(&node.name)
        .map(|extension| extension.to_uppercase())
        .unwrap_or_default()
}

/// The サイズ column, in the largest unit that keeps the number small.
///
/// Shared with the chat attachments (S-06), which show the same wording.
#[cfg(feature = "ssr")]
pub fn size_label(size: Option<u64>, is_directory: bool) -> String {
    if is_directory {
        return "-".to_string();
    }
    let Some(size) = size else {
        return "-".to_string();
    };
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    match size {
        bytes if bytes >= GB => format!("{:.1} GB", bytes as f64 / GB as f64),
        bytes if bytes >= MB => format!("{:.1} MB", bytes as f64 / MB as f64),
        bytes if bytes >= KB => format!("{} KB", bytes / KB),
        bytes => format!("{bytes} B"),
    }
}

/// Create a directory in `parent` (E-07-03).
#[server(CreateStorageDirectory, "/api")]
pub async fn create_storage_directory(
    parent_id: String,
    name: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::StorageNodeId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let app = state();
    let db = &app.db;
    let parent = parse_id(&parent_id, StorageNodeId::parse)?;
    let storage = require_storage(app).await?;

    let node = db
        .create_directory(&context, &parent, &name, &storage)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::File,
            "create_directory",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("storage_node", node.id.as_str(), &node.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(node.id.as_str().to_string())
}

/// Rename a node (E-07-08).
#[server(RenameStorageNode, "/api")]
pub async fn rename_storage_node(node_id: String, name: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::StorageNodeId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let app = state();
    let db = &app.db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;
    let storage = require_storage(app).await?;

    let node = db
        .rename_storage_node(&context, &id, &name, &storage)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::File,
            "rename",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("storage_node", node.id.as_str(), &node.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Disable nodes, and everything under any directory among them (E-07-09,
/// E-07-22).
#[server(DeleteStorageNodes, "/api")]
pub async fn delete_storage_nodes(node_ids: String) -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, split_list, to_server_error};
    use cobalt_core::ids::StorageNodeId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let label = actor_label(db, &session.user).await?;

    let mut removed = 0;
    for raw in split_list(&node_ids) {
        let id = parse_id(&raw, StorageNodeId::parse)?;
        let node = db
            .require_visible_node(&context, &id)
            .await
            .map_err(to_server_error)?;
        db.disable_storage_node(&context, &id)
            .await
            .map_err(to_server_error)?;
        db.append_audit(
            NewAuditEntry::success(AuditCategory::File, "delete", label.clone())
                .by(session.user.clone())
                .on("storage_node", node.id.as_str(), &node.name),
        )
        .await
        .map_err(to_server_error)?;
        removed += 1;
    }
    Ok(removed)
}

/// The ACL of one node (S-07-2).
#[server(GetStorageAcl, "/api")]
pub async fn get_storage_acl(node_id: String) -> Result<AclView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use crate::server_fns::views::AclRow;
    use cobalt_core::ids::StorageNodeId;
    use cobalt_core::messages;
    use cobalt_core::models::common::{PermissionLevel, PrincipalRef};

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;
    let node = db
        .require_editable_node(&context, &id)
        .await
        .map_err(to_server_error)?;

    let mut entries = Vec::new();
    for entry in &node.acl {
        let (name, disabled) = match &entry.principal {
            PrincipalRef::Organization(target) => db
                .find_organization(target)
                .await
                .map_err(to_server_error)?
                .map(|record| (record.name, record.meta.disabled))
                .unwrap_or_else(|| (target.to_string(), true)),
            PrincipalRef::Department(target) => db
                .find_department(target)
                .await
                .map_err(to_server_error)?
                .map(|record| (record.name, record.meta.disabled))
                .unwrap_or_else(|| (target.to_string(), true)),
            PrincipalRef::User(target) => db
                .find_user(target)
                .await
                .map_err(to_server_error)?
                .map(|record| (record.display_name(), record.meta.disabled))
                .unwrap_or_else(|| (target.to_string(), true)),
        };
        entries.push(AclRow {
            kind: entry.principal.kind(),
            principal_id: entry.principal.id_str().to_string(),
            // An entry whose target is gone stays on the list, marked, because
            // it is still stored even though it no longer has any effect
            // (`design/08_authz.md` §2.2).
            name: if disabled {
                format!("{name}{}", messages::DELETED_SUFFIX)
            } else {
                name
            },
            level: match entry.level {
                PermissionLevel::Edit => "edit".to_string(),
                PermissionLevel::View => "view".to_string(),
            },
            inherited: entry.inherited_from.is_some(),
        });
    }

    Ok(AclView {
        node_id: node.id.as_str().to_string(),
        node_name: cobalt_db::display_name(&node),
        is_directory: node.is_directory(),
        organization_id: node
            .organization
            .as_ref()
            .map(|organization| organization.as_str().to_string()),
        entries,
    })
}

/// Replace a node's ACL (E-07-16, E-07-17).
///
/// `entries` is `kind:id:level` per item, comma separated — the same reason
/// the search takes its lists as text: a form-encoded argument cannot spell an
/// empty sequence, and an ACL may legitimately be emptied.
///
/// Returns how many nodes were written, so the screen can say what happened.
#[server(SetStorageAcl, "/api")]
pub async fn set_storage_acl(
    node_id: String,
    entries: String,
    apply_to_descendants: bool,
) -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, split_list, to_server_error};
    use chrono::Utc;
    use cobalt_core::ids::{DepartmentId, OrganizationId, StorageNodeId, UserId};
    use cobalt_core::models::common::{PermissionEntry, PermissionLevel, PrincipalRef};
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;

    let now = Utc::now();
    let mut parsed = Vec::new();
    for item in split_list(&entries) {
        let mut parts = item.splitn(3, ':');
        let (Some(kind), Some(target), Some(level)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID));
        };
        let principal = match kind {
            "organization" => PrincipalRef::Organization(parse_id(target, OrganizationId::parse)?),
            "department" => PrincipalRef::Department(parse_id(target, DepartmentId::parse)?),
            "user" => PrincipalRef::User(parse_id(target, UserId::parse)?),
            _ => return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
        };
        let level = match level {
            "edit" => PermissionLevel::Edit,
            "view" => PermissionLevel::View,
            _ => return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
        };
        parsed.push(PermissionEntry::direct(
            principal,
            level,
            session.user.clone(),
            now,
        ));
    }

    let node = db
        .require_editable_node(&context, &id)
        .await
        .map_err(to_server_error)?;
    let written = db
        .set_storage_acl(&context, &id, parsed, apply_to_descendants)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Permission,
            "set_acl",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("storage_node", node.id.as_str(), &node.name)
        .detail(format!("適用件数: {written}")),
    )
    .await
    .map_err(to_server_error)?;
    Ok(written)
}

/// How many nodes 「配下へ適用」 would touch, so the screen can say so before
/// doing it (E-07-17).
#[server(CountStorageDescendants, "/api")]
pub async fn count_storage_descendants(node_id: String) -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::StorageNodeId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;
    db.require_visible_node(&context, &id)
        .await
        .map_err(to_server_error)?;
    Ok(db.descendants_of(&id).await.map_err(to_server_error)?.len())
}

/// Open a text file in the editor (S-07-3).
#[server(ReadTextFile, "/api")]
pub async fn read_text_file(node_id: String) -> Result<TextFileView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::StorageNodeId;

    let context = require_context().await?;
    let app = state();
    let db = &app.db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;
    let node = db
        .require_visible_node(&context, &id)
        .await
        .map_err(to_server_error)?;
    if !node.editable_text {
        return Err(ServerFnError::new("このファイルは直接編集できません"));
    }
    let storage = require_storage(app).await?;
    let bytes = storage
        .read_file(&node.fs_path)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;
    let content = String::from_utf8(bytes)
        .map_err(|_| ServerFnError::new("このファイルはテキストとして読めません"))?;

    Ok(TextFileView {
        id: node.id.as_str().to_string(),
        name: node.name.clone(),
        content_hash: node.content_hash.clone().unwrap_or_default(),
        is_markdown: cobalt_core::files::is_markdown(&node.name),
        content,
    })
}

/// Save an in-place edit (E-07-12, E-07-13).
///
/// `expected_hash` empty means "save regardless", which is what 「上書き保存」
/// does once the conflict has been shown.
#[server(SaveTextFile, "/api")]
pub async fn save_text_file(
    node_id: String,
    content: String,
    expected_hash: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::StorageNodeId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let app = state();
    let db = &app.db;
    let id = parse_id(&node_id, StorageNodeId::parse)?;
    let storage = require_storage(app).await?;

    let expected = (!expected_hash.trim().is_empty()).then_some(expected_hash.trim());
    let node = db
        .save_text_file(&context, &id, &content, expected, &storage)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::File,
            "edit",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("storage_node", node.id.as_str(), &node.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(node.content_hash.unwrap_or_default())
}

/// The storage root, or the wording for a system that cannot serve files yet.
///
/// # Errors
/// [`ServerFnError`] when the root is unset or unusable
/// (`design/09_runtime_spec.md` §11).
#[cfg(feature = "ssr")]
async fn require_storage(
    state: &crate::state::AppState,
) -> Result<cobalt_storage::StorageRoot, ServerFnError> {
    state.usable_storage().await.ok_or_else(|| {
        ServerFnError::new(
            "Webストレージを利用できません。システム設定でストレージrootを確認してください",
        )
    })
}
