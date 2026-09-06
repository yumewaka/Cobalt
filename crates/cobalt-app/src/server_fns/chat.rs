//! Chat（F-07, screen S-06）.
//!
//! Reading and writing the conversation. Attachments travel over plain HTTP
//! routes, and so does the live feed — see `cobalt-server`'s `chat` module.
//!
//! Message bodies are rendered here rather than in the browser, so every
//! reader gets the same sanitised HTML and no raw Markdown is ever handed to
//! `inner_html` without passing [`cobalt_core::markdown`].

use leptos::prelude::*;

use crate::server_fns::views::{
    ConversationView, MentionCandidate, MessageHit, SpaceRow, SpaceSettingsView, ThreadView,
};

/// The spaces the viewer may open, with their unread counts (C-06-01).
#[server(GetChatSpaces, "/api")]
pub async fn get_chat_spaces() -> Result<Vec<SpaceRow>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_administer_space;

    let context = require_context().await?;
    let db = &state().db;
    let spaces = db
        .visible_chat_spaces(&context)
        .await
        .map_err(to_server_error)?;

    let mut rows = Vec::new();
    for space in spaces {
        let (unread, mentions_me) = db
            .unread_of(&context, &space)
            .await
            .map_err(to_server_error)?;
        rows.push(SpaceRow {
            id: space.id.as_str().to_string(),
            name: space.name.clone(),
            unread,
            mentions_me,
            can_administer: can_administer_space(&context, &space),
        });
    }
    Ok(rows)
}

/// Create a space (E-06-01, E-06-02).
///
/// `members` arrives as `kind:id:level` items separated by commas, the same
/// wire shape the storage ACL uses.
#[server(CreateChatSpace, "/api")]
pub async fn create_chat_space(name: String, members: String) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    let context = require_context().await?;
    let app = state();
    let db = &app.db;
    let entries = parse_member_entries(&members, &session.user)?;
    let storage = app.usable_storage().await;

    let space = db
        .create_chat_space(&context, &name, entries, storage.as_ref())
        .await
        .map_err(to_server_error)?;
    Ok(space.id.as_str().to_string())
}

/// The conversation of one space (S-06-1).
///
/// `before` asks for the page that precedes a message already on screen
/// (E-06-25); an empty string means the newest page.
#[server(GetConversation, "/api")]
pub async fn get_conversation(
    space_id: String,
    before: String,
) -> Result<ConversationView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::authz::can_administer_space;
    use cobalt_core::ids::{ChatSpaceId, MessageId};
    use cobalt_core::models::common::PermissionLevel;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let space = db
        .require_visible_space(&context, &id)
        .await
        .map_err(to_server_error)?;

    let boundary = match before.trim() {
        "" => None,
        raw => Some(parse_id(raw, MessageId::parse)?),
    };
    let found = db
        .list_messages(&context, &id, boundary.as_ref())
        .await
        .map_err(to_server_error)?;
    // A full page means there is very likely an older one behind it.
    let has_more = found.len() == cobalt_db::MESSAGE_PAGE;
    let messages = render_messages(db, &context, &space, found).await?;

    let member_count = db
        .members_at_least(&space.members, PermissionLevel::View)
        .await
        .map_err(to_server_error)?
        .len();

    Ok(ConversationView {
        space_id: space.id.as_str().to_string(),
        space_name: space.name.clone(),
        member_count,
        can_administer: can_administer_space(&context, &space),
        messages,
        has_more,
    })
}

/// Post a message (E-06-07).
///
/// `attachments` names nodes already stored in the space's directory by the
/// upload route; `parent` is set when replying inside a thread (E-06-14).
#[server(PostChatMessage, "/api")]
pub async fn post_chat_message(
    space_id: String,
    body: String,
    parent_id: String,
    attachments: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{ChatSpaceId, MessageId};

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let parent = match parent_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, MessageId::parse)?),
    };
    let attachments = collect_attachments(&attachments).await?;

    let (message, mentions) = db
        .post_message(&context, &id, &body, parent.as_ref(), attachments)
        .await
        .map_err(to_server_error)?;

    announce(db, &id, &message, &mentions.recipients, parent.as_ref()).await;
    Ok(message.id.as_str().to_string())
}

/// Edit one's own message (E-06-10, E-06-11).
#[server(EditChatMessage, "/api")]
pub async fn edit_chat_message(message_id: String, body: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MessageId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&message_id, MessageId::parse)?;
    let (message, newly_reached) = db
        .edit_message(&context, &id, &body)
        .await
        .map_err(to_server_error)?;

    announce(db, &message.space.clone(), &message, &newly_reached, None).await;
    Ok(())
}

/// Withdraw one's own message (E-06-12).
#[server(RevokeChatMessage, "/api")]
pub async fn revoke_chat_message(message_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MessageId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&message_id, MessageId::parse)?;
    let message = db
        .revoke_message(&context, &id)
        .await
        .map_err(to_server_error)?;
    crate::state::current().chat_feed.publish(&message.space);
    Ok(())
}

/// Add or take back a reaction (E-06-15).
#[server(ToggleChatReaction, "/api")]
pub async fn toggle_chat_reaction(
    message_id: String,
    emoji: String,
) -> Result<bool, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MessageId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&message_id, MessageId::parse)?;
    let on = db
        .toggle_reaction(&context, &id, &emoji)
        .await
        .map_err(to_server_error)?;
    if let Ok(message) = db.require_readable_message(&context, &id).await {
        crate::state::current().chat_feed.publish(&message.space);
    }
    Ok(on)
}

/// Note how far the viewer has read (E-06-04).
#[server(MarkSpaceRead, "/api")]
pub async fn mark_space_read(
    space_id: String,
    last_message_id: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{ChatSpaceId, MessageId};

    let context = require_context().await?;
    let db = &state().db;
    let space = parse_id(&space_id, ChatSpaceId::parse)?;
    let last = parse_id(&last_message_id, MessageId::parse)?;
    db.mark_read(&context, &space, &last)
        .await
        .map_err(to_server_error)?;
    crate::state::current().chat_feed.publish(&space);
    Ok(())
}

/// A thread (S-06-3).
#[server(GetThread, "/api")]
pub async fn get_thread(message_id: String) -> Result<ThreadView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MessageId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&message_id, MessageId::parse)?;
    let (parent, replies) = db.thread_of(&context, &id).await.map_err(to_server_error)?;
    let space = db
        .require_visible_space(&context, &parent.space)
        .await
        .map_err(to_server_error)?;

    let space_id = parent.space.as_str().to_string();
    let mut rendered = render_messages(db, &context, &space, vec![parent]).await?;
    let parent = rendered
        .pop()
        .ok_or_else(|| ServerFnError::new(cobalt_core::messages::LOAD_FAILED))?;
    Ok(ThreadView {
        space_id,
        parent,
        replies: render_messages(db, &context, &space, replies).await?,
    })
}

/// Search inside one space (E-06-17).
#[server(SearchInSpace, "/api")]
pub async fn search_in_space(
    space_id: String,
    query: String,
) -> Result<Vec<MessageHit>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{format_timestamp, parse_id, to_server_error};
    use cobalt_core::ids::ChatSpaceId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let found = db
        .search_in_space(&context, &id, &query)
        .await
        .map_err(to_server_error)?;

    let mut hits = Vec::new();
    for message in found {
        hits.push(MessageHit {
            id: message.id.as_str().to_string(),
            author_name: display_name_of(db, &message.author).await,
            sent_label: format_timestamp(message.sent_at),
            excerpt: excerpt_of(&message.body, &message.attachments),
        });
    }
    Ok(hits)
}

/// What the `@` menu may offer (E-06-05).
///
/// Only names the space can actually reach: offering someone outside it would
/// let a writer address a person who will never see the message. `query`
/// filters by name and by identifier, as §4 asks.
#[server(GetMentionCandidates, "/api")]
pub async fn get_mention_candidates(
    space_id: String,
    query: String,
) -> Result<Vec<MentionCandidate>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use crate::server_fns::views::PrincipalKind;
    use cobalt_core::ids::ChatSpaceId;
    use cobalt_core::models::common::PrincipalRef;

    /// Most offers to show at once, so the menu stays a menu.
    const MENU_MAX: usize = 12;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let space = db
        .require_visible_space(&context, &id)
        .await
        .map_err(to_server_error)?;

    let needle = query.trim().to_lowercase();
    let named = db.member_names_of(&space).await.map_err(to_server_error)?;
    Ok(named
        .into_iter()
        .map(|(name, principal)| {
            let (kind, principal_id) = match &principal {
                PrincipalRef::Organization(id) => {
                    (PrincipalKind::Organization, id.as_str().to_string())
                }
                PrincipalRef::Department(id) => {
                    (PrincipalKind::Department, id.as_str().to_string())
                }
                PrincipalRef::User(id) => (PrincipalKind::User, id.as_str().to_string()),
            };
            MentionCandidate {
                kind,
                name,
                principal_id,
            }
        })
        .filter(|candidate| {
            needle.is_empty()
                || candidate.name.to_lowercase().contains(&needle)
                || candidate.principal_id.to_lowercase().contains(&needle)
        })
        .take(MENU_MAX)
        .collect())
}

/// The settings of one space (S-06-2).
#[server(GetSpaceSettings, "/api")]
pub async fn get_space_settings(space_id: String) -> Result<SpaceSettingsView, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use crate::server_fns::views::{PrincipalKind, SpaceMemberRow};
    use cobalt_core::ids::ChatSpaceId;
    use cobalt_core::models::common::{PermissionLevel, PrincipalRef};

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let space = db
        .require_administrable_space(&context, &id)
        .await
        .map_err(to_server_error)?;

    let mut members = Vec::new();
    for entry in &space.members {
        let (kind, principal_id, name) = match &entry.principal {
            PrincipalRef::Organization(id) => (
                PrincipalKind::Organization,
                id.as_str().to_string(),
                db.find_organization(id)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(deleted_label, |record| record.name),
            ),
            PrincipalRef::Department(id) => (
                PrincipalKind::Department,
                id.as_str().to_string(),
                db.find_department(id)
                    .await
                    .ok()
                    .flatten()
                    .map_or_else(deleted_label, |record| record.name),
            ),
            PrincipalRef::User(id) => (
                PrincipalKind::User,
                id.as_str().to_string(),
                display_name_of(db, id).await,
            ),
        };
        members.push(SpaceMemberRow {
            is_me: entry.principal == PrincipalRef::User(session.user.clone()),
            kind,
            principal_id,
            name,
            level: if entry.level == PermissionLevel::Edit {
                "edit".to_string()
            } else {
                "view".to_string()
            },
        });
    }

    Ok(SpaceSettingsView {
        space_id: space.id.as_str().to_string(),
        name: space.name.clone(),
        organization_id: space.owner_organization.as_str().to_string(),
        members,
    })
}

/// Save the settings of one space (E-06-19 to E-06-22).
#[server(SaveSpaceSettings, "/api")]
pub async fn save_space_settings(
    space_id: String,
    name: String,
    members: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::ChatSpaceId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let entries = parse_member_entries(&members, &session.user)?;
    // Both halves of the save are checked before either is written. Renaming
    // after the membership had already changed would leave the caller told
    // 「名称は…」 while the membership had silently moved underneath them.
    cobalt_core::validation::validate_name("name", &name)
        .map_err(crate::server_fns::support::to_domain_error)?;

    db.set_chat_space_members(&context, &id, entries)
        .await
        .map_err(to_server_error)?;
    let space = db
        .rename_chat_space(&context, &id, &name)
        .await
        .map_err(to_server_error)?;

    // Who may read a conversation is a permission change, which the audit log
    // covers (`design/05_non_functional.md` §8). Only the space is named — the
    // entry never carries the membership itself, let alone any message.
    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Permission,
            "update_space_members",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("chat_space", space.id.as_str(), &space.name),
    )
    .await
    .map_err(to_server_error)?;
    crate::state::current().chat_feed.publish(&id);
    Ok(())
}

/// Disable a space (E-06-23).
#[server(DeleteChatSpace, "/api")]
pub async fn delete_chat_space(space_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::ChatSpaceId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&space_id, ChatSpaceId::parse)?;
    let space = db
        .require_administrable_space(&context, &id)
        .await
        .map_err(to_server_error)?;
    db.disable_chat_space(&context, &id)
        .await
        .map_err(to_server_error)?;

    // Deleting takes the conversation away from everyone who could read it, so
    // it is recorded for the same reason a permission change is.
    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Permission,
            "disable_space",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("chat_space", space.id.as_str(), &space.name),
    )
    .await
    .map_err(to_server_error)?;
    crate::state::current().chat_feed.publish(&id);
    Ok(())
}

// --- server-side helpers ----------------------------------------------------

/// Read `kind:id:level` items into entries, always leaving the caller able to
/// administer what they are about to save.
#[cfg(feature = "ssr")]
fn parse_member_entries(
    raw: &str,
    actor: &cobalt_core::ids::UserId,
) -> Result<Vec<cobalt_core::models::common::PermissionEntry>, ServerFnError> {
    use crate::server_fns::support::{parse_id, split_list};
    use cobalt_core::ids::{DepartmentId, OrganizationId, UserId};
    use cobalt_core::models::common::{PermissionEntry, PermissionLevel, PrincipalRef};

    let now = chrono::Utc::now();
    let mut entries = Vec::new();
    for item in split_list(raw) {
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
        entries.push(PermissionEntry::direct(
            principal,
            level,
            actor.clone(),
            now,
        ));
    }
    Ok(entries)
}

/// Turn the node identifiers an upload returned into attachment references.
///
/// The permission check happened when the bytes were stored; here the sizes
/// and names are simply read back so the message carries what the reader sees.
#[cfg(feature = "ssr")]
async fn collect_attachments(
    raw: &str,
) -> Result<Vec<cobalt_core::models::common::AttachmentRef>, ServerFnError> {
    use crate::server_fns::guard::state;
    use crate::server_fns::support::{parse_id, split_list};
    use cobalt_core::ids::StorageNodeId;
    use cobalt_core::models::common::AttachmentRef;

    let db = &state().db;
    let mut found = Vec::new();
    for item in split_list(raw) {
        let id = parse_id(&item, StorageNodeId::parse)?;
        let Some(node) = db.find_storage_node(&id).await.ok().flatten() else {
            return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
        };
        found.push(AttachmentRef {
            node: node.id,
            display_name: node.name,
            size: node.size.unwrap_or(0),
        });
    }
    Ok(found)
}

/// Draw a run of messages, resolving everything the view needs.
#[cfg(feature = "ssr")]
async fn render_messages(
    db: &cobalt_db::Db,
    context: &cobalt_core::authz::AuthContext,
    space: &cobalt_core::models::chat::ChatSpace,
    messages: Vec<cobalt_core::models::chat::Message>,
) -> Result<Vec<crate::server_fns::views::MessageView>, ServerFnError> {
    use crate::server_fns::support::{format_timestamp, to_server_error};
    use crate::server_fns::views::{AttachmentView, MessageView};
    use cobalt_core::models::common::PrincipalRef;

    let ids: Vec<_> = messages.iter().map(|message| message.id.clone()).collect();
    let reactions = db.reactions_to(&ids).await.map_err(to_server_error)?;
    let replies = db.reply_counts(&ids).await.map_err(to_server_error)?;

    let mut views = Vec::new();
    for message in messages {
        let mine = message.author == context.user;
        let mentions_me = message.mentions.iter().any(|principal| match principal {
            PrincipalRef::User(id) => *id == context.user,
            PrincipalRef::Organization(id) => context.organizations.contains(id),
            PrincipalRef::Department(id) => {
                context.departments.contains(id) || context.department_ancestors.contains(id)
            }
        });

        // A withdrawn message shows none of what it carried (§3, 取り消し済み).
        let (body_html, body, attachments, chips) = if message.revoked {
            (String::new(), String::new(), Vec::new(), Vec::new())
        } else {
            let attachments = message
                .attachments
                .iter()
                .map(|attachment| AttachmentView {
                    node_id: attachment.node.as_str().to_string(),
                    name: attachment.display_name.clone(),
                    size_label: crate::server_fns::storage::size_label(
                        Some(attachment.size),
                        false,
                    ),
                })
                .collect();
            let chips = summarise_reactions(&reactions, &message.id, &context.user);
            (
                cobalt_core::markdown::to_safe_html(&message.body),
                message.body.clone(),
                attachments,
                chips,
            )
        };

        let read_tally = if mine && !message.revoked {
            Some(
                db.read_tally(space, &message)
                    .await
                    .map_err(to_server_error)?,
            )
        } else {
            None
        };

        views.push(MessageView {
            id: message.id.as_str().to_string(),
            author_name: display_name_of(db, &message.author).await,
            author_id: message.author.as_str().to_string(),
            body_html,
            body,
            sent_label: format_timestamp(message.sent_at),
            edited: message.edited_at.is_some(),
            revoked: message.revoked,
            mine,
            mentions_me,
            attachments,
            reactions: chips,
            replies: replies
                .iter()
                .find(|(id, _)| *id == message.id)
                .map_or(0, |(_, count)| *count),
            read_tally,
        });
    }
    Ok(views)
}

/// Group one message's reactions into chips.
#[cfg(feature = "ssr")]
fn summarise_reactions(
    all: &[cobalt_core::models::chat::Reaction],
    message: &cobalt_core::ids::MessageId,
    viewer: &cobalt_core::ids::UserId,
) -> Vec<crate::server_fns::views::ReactionView> {
    use crate::server_fns::views::ReactionView;

    let mut chips: Vec<ReactionView> = Vec::new();
    for reaction in all.iter().filter(|held| held.message == *message) {
        match chips.iter_mut().find(|chip| chip.emoji == reaction.emoji) {
            Some(chip) => {
                chip.count += 1;
                chip.mine |= reaction.user == *viewer;
            }
            None => chips.push(ReactionView {
                emoji: reaction.emoji.clone(),
                count: 1,
                mine: reaction.user == *viewer,
            }),
        }
    }
    chips
}

/// The sender's name, with 「（削除済み）」 once they are disabled (§3).
#[cfg(feature = "ssr")]
async fn display_name_of(db: &cobalt_db::Db, user: &cobalt_core::ids::UserId) -> String {
    db.find_user(user)
        .await
        .ok()
        .flatten()
        .map_or_else(deleted_label, |record| record.display_name_with_state())
}

/// What to show where a record used to be.
#[cfg(feature = "ssr")]
fn deleted_label() -> String {
    cobalt_core::messages::DELETED_SUFFIX.to_string()
}

/// A one-line summary of a message for the search list.
///
/// Plain text only: the row is not rendered as Markdown, so the excerpt must
/// not depend on markup to read correctly.
#[cfg(feature = "ssr")]
fn excerpt_of(body: &str, attachments: &[cobalt_core::models::common::AttachmentRef]) -> String {
    const EXCERPT_MAX: usize = 120;

    let single_line: String = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let text = if single_line.is_empty() {
        attachments
            .iter()
            .map(|attachment| attachment.display_name.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    } else {
        single_line
    };
    if text.chars().count() <= EXCERPT_MAX {
        return text;
    }
    text.chars().take(EXCERPT_MAX).collect::<String>() + "…"
}

/// Tell the space's live listeners, and raise the notifications §1 asks for.
#[cfg(feature = "ssr")]
async fn announce(
    db: &cobalt_db::Db,
    space: &cobalt_core::ids::ChatSpaceId,
    message: &cobalt_core::models::chat::Message,
    mentioned: &[cobalt_core::ids::UserId],
    parent: Option<&cobalt_core::ids::MessageId>,
) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    crate::state::current().chat_feed.publish(space);

    let author = display_name_of(db, &message.author).await;
    let source = message.id.as_str().to_string();
    if !mentioned.is_empty() {
        // The summary names the space and the sender but never the body: a
        // notification travels further than the message does.
        let summary = format!("{author} さんがあなたにメンションしました");
        let _ = db
            .notify(
                mentioned,
                &NewNotification {
                    category: NotificationCategory::Mention,
                    source_kind: NotificationSource::Message,
                    source: &source,
                    actor: Some(&message.author),
                    summary: &summary,
                },
            )
            .await;
    }

    // 自分のメッセージへのスレッド返信（§1 の3）。
    let Some(parent) = parent else { return };
    let Ok(Some(root)) = db.find_message(parent).await else {
        return;
    };
    if root.author == message.author {
        return;
    }
    let summary = format!("{author} さんがあなたのメッセージに返信しました");
    let _ = db
        .notify(
            std::slice::from_ref(&root.author),
            &NewNotification {
                category: NotificationCategory::ThreadReply,
                source_kind: NotificationSource::Message,
                source: &source,
                actor: Some(&message.author),
                summary: &summary,
            },
        )
        .await;
}
