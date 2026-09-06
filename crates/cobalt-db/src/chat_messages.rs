//! Messages, threads, reactions and read marks (F-07, screen S-06).
//!
//! Two rules shape everything here.
//!
//! Speaking needs only 参照権限 (`design/08_authz.md` §4.1): a member who
//! cannot touch the settings can still post, react and reply. Editing and
//! withdrawing, by contrast, are the author's alone — the space's edit
//! permission does not reach them, and neither does the 「管理者」 organization's
//! (§4.2).
//!
//! A withdrawn message is kept. `revoked` is set and the body, attachments and
//! reactions stop being shown; nothing is deleted, because the record is what
//! an audit would ask for (`design/07_data_model.md` §4.2).

use chrono::{DateTime, Utc};
use cobalt_core::authz::{can_modify_message, AuthContext};
use cobalt_core::ids::{ChatSpaceId, MessageId, ReactionId, ReadMarkId, UserId};
use cobalt_core::messages as text;
use cobalt_core::models::chat::{ChatSpace, Message, Reaction, ReadMark};
use cobalt_core::models::common::{ActorRef, AttachmentRef, Meta, PermissionLevel, PrincipalRef};
use cobalt_core::{mentions, validation};

use crate::error::{DbError, DbResult};
use crate::rows::{first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// How many messages one read of the conversation returns (C-06-03).
///
/// `design/05_non_functional.md` §2 assumes a directory of at most 1,000
/// entries and a comparable conversation; fifty fills a tall window with room
/// to scroll, and the screen asks for the next page when the reader reaches
/// the top (E-06-25).
pub const MESSAGE_PAGE: usize = 50;

/// What a mention run resolved to, or that it resolved to nothing.
///
/// The unresolved runs are carried back so the caller can leave them as plain
/// text without re-reading the body (`design/09_runtime_spec.md` §4.1).
#[derive(Debug, Clone, Default)]
pub struct ResolvedMentions {
    pub principals: Vec<PrincipalRef>,
    /// Users the principals cover, ready to notify, without the author.
    pub recipients: Vec<UserId>,
}

impl Db {
    /// One message, whatever its state.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_message(&self, id: &MessageId) -> DbResult<Option<Message>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('message', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// The newest page of a space's top-level messages, oldest first.
    ///
    /// `before` asks for the page that precedes a message already on screen,
    /// which is what the upward scroll needs (E-06-25). Thread replies are not
    /// included; they belong to [`Db::thread_of`].
    ///
    /// # Errors
    /// [`DbError::Domain`] when the viewer may not open the space.
    pub async fn list_messages(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        before: Option<&MessageId>,
    ) -> DbResult<Vec<Message>> {
        self.require_visible_space(context, space).await?;
        let boundary = match before {
            None => None,
            Some(id) => self.find_message(id).await?.map(|message| message.sent_at),
        };

        // Newest first so the limit takes the tail of the conversation, then
        // turned around for display.
        let query = match boundary {
            Some(_) => format!(
                "SELECT {SELECT_ID} FROM message \
                 WHERE space = $space AND parent = NONE AND sent_at < $before \
                 ORDER BY sent_at DESC LIMIT {MESSAGE_PAGE}"
            ),
            None => format!(
                "SELECT {SELECT_ID} FROM message \
                 WHERE space = $space AND parent = NONE \
                 ORDER BY sent_at DESC LIMIT {MESSAGE_PAGE}"
            ),
        };
        let mut request = self
            .inner
            .query(query)
            .bind(("space", space.as_str().to_string()));
        if let Some(at) = boundary {
            request = request.bind(("before", at.to_rfc3339()));
        }
        let rows: Vec<serde_json::Value> = request.await?.take(0)?;
        let mut found: Vec<Message> = rows_to_models(rows)?;
        found.reverse();
        Ok(found)
    }

    /// The replies to one message, oldest first (S-06-3).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the viewer may not open the space the parent
    /// belongs to.
    pub async fn thread_of(
        &self,
        context: &AuthContext,
        parent: &MessageId,
    ) -> DbResult<(Message, Vec<Message>)> {
        let message = self.require_readable_message(context, parent).await?;
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM message WHERE parent = $parent ORDER BY sent_at ASC"
            ))
            .bind(("parent", parent.as_str().to_string()))
            .await?
            .take(0)?;
        Ok((message, rows_to_models(rows)?))
    }

    /// How many replies each of `parents` has (C-06-10).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn reply_counts(&self, parents: &[MessageId]) -> DbResult<Vec<(MessageId, usize)>> {
        let mut counts = Vec::new();
        for parent in parents {
            let rows: Vec<serde_json::Value> = self
                .inner
                .query("SELECT count() AS total FROM message WHERE parent = $parent GROUP ALL")
                .bind(("parent", parent.as_str().to_string()))
                .await?
                .take(0)?;
            let total = rows
                .first()
                .and_then(|row| row["total"].as_u64())
                .unwrap_or(0);
            if total > 0 {
                counts.push((parent.clone(), total as usize));
            }
        }
        Ok(counts)
    }

    /// Fetch a message whose space the viewer may open.
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」.
    pub async fn require_readable_message(
        &self,
        context: &AuthContext,
        id: &MessageId,
    ) -> DbResult<Message> {
        let message = self
            .find_message(id)
            .await?
            .ok_or_else(|| DbError::conflict(text::FORBIDDEN))?;
        self.require_visible_space(context, &message.space).await?;
        Ok(message)
    }

    /// Post a message (E-06-07, `design/09_runtime_spec.md` §4.1).
    ///
    /// Attachments are expected to be stored already: the bytes go to the
    /// space's directory before the record is written, so a message never
    /// refers to a file that is not there.
    ///
    /// Returns the message together with who should hear about it, which the
    /// caller turns into notifications and live delivery.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the viewer may not post in the space, the body
    /// breaks §5, or the parent belongs to another space.
    pub async fn post_message(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        body: &str,
        parent: Option<&MessageId>,
        attachments: Vec<AttachmentRef>,
    ) -> DbResult<(Message, ResolvedMentions)> {
        let record = self.require_visible_space(context, space).await?;
        let body = validation::validate_message_body("body", body, !attachments.is_empty())?;
        let parent = self.check_thread_parent(space, parent).await?;

        let mentions = self.resolve_mentions(&record, &body, &context.user).await?;
        let now = Utc::now();
        let message = Message {
            id: MessageId::generate(),
            space: space.clone(),
            author: context.user.clone(),
            body,
            parent,
            mentions: mentions.principals.clone(),
            attachments,
            edited_at: None,
            revoked: false,
            sent_at: now,
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_message(&message).await?;
        Ok((message, mentions))
    }

    /// Check that a reply's parent exists in this space and is itself
    /// top-level: threads are one level deep, so a reply to a reply joins the
    /// same thread (`design/07_data_model.md` §4.2).
    async fn check_thread_parent(
        &self,
        space: &ChatSpaceId,
        parent: Option<&MessageId>,
    ) -> DbResult<Option<MessageId>> {
        let Some(id) = parent else { return Ok(None) };
        let record = self
            .find_message(id)
            .await?
            .filter(|message| message.space == *space)
            .ok_or_else(|| DbError::conflict(text::NOT_FOUND))?;
        // A reply to a reply belongs to the thread its parent is in.
        Ok(Some(record.parent.unwrap_or(record.id)))
    }

    /// Edit one's own message (E-06-10, E-06-11).
    ///
    /// Returns the users the edit newly reached. Targets that were already
    /// mentioned are not told again, and targets that were dropped are not
    /// told either (`design/09_runtime_spec.md` §4.2).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the author, the message was
    /// withdrawn, or the new body breaks §5.
    pub async fn edit_message(
        &self,
        context: &AuthContext,
        id: &MessageId,
        body: &str,
    ) -> DbResult<(Message, Vec<UserId>)> {
        let mut message = self.require_own_message(context, id).await?;
        let space = self.require_visible_space(context, &message.space).await?;
        let body =
            validation::validate_message_body("body", body, !message.attachments.is_empty())?;

        // Compare who the message reached, not which entries it carried:
        // adding 「@営業部」 must not tell 田中 花子 twice when they were
        // already named individually (`design/09_runtime_spec.md` §4.2).
        let reached_before = self.recipients_of(&message.mentions, &context.user).await?;
        let resolved = self.resolve_mentions(&space, &body, &context.user).await?;
        let newly_reached: Vec<UserId> = resolved
            .recipients
            .iter()
            .filter(|user| !reached_before.contains(user))
            .cloned()
            .collect();

        let now = Utc::now();
        message.body = body;
        message.mentions = resolved.principals;
        message.edited_at = Some(now);
        message
            .meta
            .touch(ActorRef::User(context.user.clone()), now);
        self.save_message(&message).await?;

        Ok((message, newly_reached))
    }

    /// Withdraw one's own message (E-06-12).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the author or it was already
    /// withdrawn.
    pub async fn revoke_message(&self, context: &AuthContext, id: &MessageId) -> DbResult<Message> {
        let mut message = self.require_own_message(context, id).await?;
        message.revoked = true;
        message
            .meta
            .touch(ActorRef::User(context.user.clone()), Utc::now());
        self.save_message(&message).await?;
        // Reactions are physically removed: nothing is shown for a withdrawn
        // message, and keeping them would only leave orphans behind.
        self.inner
            .query("DELETE reaction WHERE message = $message")
            .bind(("message", id.as_str().to_string()))
            .await?
            .check()?;
        Ok(message)
    }

    /// Fetch a message the caller may edit or withdraw (§4.2).
    async fn require_own_message(
        &self,
        context: &AuthContext,
        id: &MessageId,
    ) -> DbResult<Message> {
        let message = self.require_readable_message(context, id).await?;
        if message.revoked {
            return Err(DbError::conflict(text::MESSAGE_REVOKED));
        }
        if !can_modify_message(context, &message) {
            return Err(DbError::conflict(text::MESSAGE_NOT_YOURS));
        }
        Ok(message)
    }

    /// Turn the `@…` in a body into principals the space can reach.
    ///
    /// Only members are candidates: mentioning someone outside the space would
    /// tell them about a conversation they cannot open. A run that matches
    /// nobody stays as plain text (`design/09_runtime_spec.md` §4.1).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    async fn resolve_mentions(
        &self,
        space: &ChatSpace,
        body: &str,
        author: &UserId,
    ) -> DbResult<ResolvedMentions> {
        let runs = mentions::runs_in(body);
        if runs.is_empty() {
            return Ok(ResolvedMentions::default());
        }

        let named = self.member_names_of(space).await?;
        let known: Vec<&str> = named.iter().map(|(name, _)| name.as_str()).collect();
        let mut principals: Vec<PrincipalRef> = Vec::new();
        for run in runs {
            let Some(matched) = mentions::longest_match(&run, known.iter().copied()) else {
                continue;
            };
            let Some((_, principal)) = named.iter().find(|(name, _)| name == matched) else {
                continue;
            };
            if !principals.contains(principal) {
                principals.push(principal.clone());
            }
        }

        let recipients = self.recipients_of(&principals, author).await?;
        Ok(ResolvedMentions {
            principals,
            recipients,
        })
    }

    /// The names a mention may use, with what each stands for.
    ///
    /// A department entry also lends its members' own names, so 「@田中 花子」
    /// works when only 「営業部」 was added to the space. The mention menu
    /// (E-06-05) offers exactly this list, so what can be picked and what will
    /// resolve are the same set by construction.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn member_names_of(
        &self,
        space: &ChatSpace,
    ) -> DbResult<Vec<(String, PrincipalRef)>> {
        let mut named: Vec<(String, PrincipalRef)> = Vec::new();
        let mut push = |name: String, principal: PrincipalRef| {
            if !name.is_empty() && !named.iter().any(|(held, _)| *held == name) {
                named.push((name, principal));
            }
        };

        for entry in &space.members {
            match &entry.principal {
                PrincipalRef::Organization(id) => {
                    if let Some(record) = self.find_organization(id).await? {
                        push(record.name, entry.principal.clone());
                    }
                }
                PrincipalRef::Department(id) => {
                    if let Some(record) = self.find_department(id).await? {
                        push(record.name, entry.principal.clone());
                    }
                }
                PrincipalRef::User(id) => {
                    if let Some(record) = self.find_user(id).await? {
                        push(record.display_name(), entry.principal.clone());
                    }
                }
            }
        }

        // Everyone the space covers can be named individually.
        for user in self
            .members_at_least(&space.members, PermissionLevel::View)
            .await?
        {
            if let Some(record) = self.find_user(&user).await? {
                push(record.display_name(), PrincipalRef::User(record.id));
            }
        }
        Ok(named)
    }

    /// The active users a set of principals covers, minus the author.
    async fn recipients_of(
        &self,
        principals: &[PrincipalRef],
        author: &UserId,
    ) -> DbResult<Vec<UserId>> {
        let mut found: Vec<UserId> = Vec::new();
        for principal in principals {
            for user in self.expand_principal(principal).await? {
                if user != *author && !found.contains(&user) {
                    found.push(user);
                }
            }
        }
        Ok(found)
    }

    /// Write a message back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_message(&self, message: &Message) -> DbResult<()> {
        let content = crate::rows::content_of(message)?;
        self.inner
            .query("UPSERT type::record('message', $key) CONTENT $content")
            .bind(("key", message.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// Add or take back one emoji (E-06-15).
    ///
    /// Returns whether the reaction is now on. A withdrawn message shows
    /// nothing, so it takes none.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the viewer may not open the space.
    pub async fn toggle_reaction(
        &self,
        context: &AuthContext,
        message: &MessageId,
        emoji: &str,
    ) -> DbResult<bool> {
        let record = self.require_readable_message(context, message).await?;
        if record.revoked {
            return Err(DbError::conflict(text::MESSAGE_REVOKED));
        }
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.chars().count() > 8 {
            return Err(DbError::conflict(text::INVALID_ID));
        }

        let existing = self.find_reaction(message, &context.user, emoji).await?;
        if let Some(held) = existing {
            // Taking a reaction back removes the row outright
            // (`design/07_data_model.md` §4.3).
            self.inner
                .query("DELETE type::record('reaction', $key)")
                .bind(("key", held.id.as_str().to_string()))
                .await?
                .check()?;
            return Ok(false);
        }

        let reaction = Reaction {
            id: ReactionId::generate(),
            message: message.clone(),
            user: context.user.clone(),
            emoji: emoji.to_string(),
            reacted_at: Utc::now(),
        };
        let content = crate::rows::content_of(&reaction)?;
        self.inner
            .query("UPSERT type::record('reaction', $key) CONTENT $content")
            .bind(("key", reaction.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(true)
    }

    /// One person's reaction of one emoji to one message, if it is there.
    async fn find_reaction(
        &self,
        message: &MessageId,
        user: &UserId,
        emoji: &str,
    ) -> DbResult<Option<Reaction>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM reaction \
                 WHERE message = $message AND user = $user AND emoji = $emoji LIMIT 1"
            ))
            .bind(("message", message.as_str().to_string()))
            .bind(("user", user.as_str().to_string()))
            .bind(("emoji", emoji.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Every reaction to the given messages.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn reactions_to(&self, messages: &[MessageId]) -> DbResult<Vec<Reaction>> {
        let keys: Vec<String> = messages.iter().map(|id| id.as_str().to_string()).collect();
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM reaction WHERE message IN $messages"
            ))
            .bind(("messages", keys))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Record how far someone has read (E-06-04).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the viewer may not open the space.
    pub async fn mark_read(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        last_read: &MessageId,
    ) -> DbResult<()> {
        self.require_visible_space(context, space).await?;
        let existing = self.find_read_mark(space, &context.user).await?;
        let mark = ReadMark {
            id: existing.map_or_else(ReadMarkId::generate, |held| held.id),
            space: space.clone(),
            user: context.user.clone(),
            last_read_message: last_read.clone(),
            read_at: Utc::now(),
        };
        let content = crate::rows::content_of(&mark)?;
        self.inner
            .query("UPSERT type::record('read_mark', $key) CONTENT $content")
            .bind(("key", mark.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// One person's read mark in one space.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_read_mark(
        &self,
        space: &ChatSpaceId,
        user: &UserId,
    ) -> DbResult<Option<ReadMark>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM read_mark WHERE space = $space AND user = $user LIMIT 1"
            ))
            .bind(("space", space.as_str().to_string()))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// How many messages in `space` the viewer has not read, and whether any
    /// of them names them (C-06-01).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn unread_of(
        &self,
        context: &AuthContext,
        space: &ChatSpace,
    ) -> DbResult<(usize, bool)> {
        let since = match self.find_read_mark(&space.id, &context.user).await? {
            None => None,
            Some(mark) => self
                .find_message(&mark.last_read_message)
                .await?
                .map(|message| message.sent_at),
        };
        let unread = self.messages_after(&space.id, since).await?;

        let mentions_me = unread
            .iter()
            .filter(|message| !message.revoked && message.author != context.user)
            .any(|message| self.mentions_reach(context, &message.mentions));
        let count = unread
            .iter()
            .filter(|message| message.author != context.user)
            .count();
        Ok((count, mentions_me))
    }

    /// The messages of a space sent after `since`, or all of them.
    async fn messages_after(
        &self,
        space: &ChatSpaceId,
        since: Option<DateTime<Utc>>,
    ) -> DbResult<Vec<Message>> {
        let query = match since {
            Some(_) => format!(
                "SELECT {SELECT_ID} FROM message \
                 WHERE space = $space AND sent_at > $since ORDER BY sent_at ASC"
            ),
            None => {
                format!("SELECT {SELECT_ID} FROM message WHERE space = $space ORDER BY sent_at ASC")
            }
        };
        let mut request = self
            .inner
            .query(query)
            .bind(("space", space.as_str().to_string()));
        if let Some(at) = since {
            request = request.bind(("since", at.to_rfc3339()));
        }
        let rows: Vec<serde_json::Value> = request.await?.take(0)?;
        rows_to_models(rows)
    }

    /// Whether any of `principals` covers the viewer.
    ///
    /// Answered from the snapshot the request already holds, so no query is
    /// needed per message.
    fn mentions_reach(&self, context: &AuthContext, principals: &[PrincipalRef]) -> bool {
        principals.iter().any(|principal| match principal {
            PrincipalRef::User(id) => *id == context.user,
            PrincipalRef::Organization(id) => context.organizations.contains(id),
            PrincipalRef::Department(id) => {
                context.departments.contains(id) || context.department_ancestors.contains(id)
            }
        })
    }

    /// 「既読 m/n」 for one message: how many of the space's other members have
    /// read at least this far, out of how many there are
    /// (`design/08_authz.md` §4.4).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn read_tally(
        &self,
        space: &ChatSpace,
        message: &Message,
    ) -> DbResult<(usize, usize)> {
        let audience: Vec<UserId> = self
            .members_at_least(&space.members, PermissionLevel::View)
            .await?
            .into_iter()
            .filter(|user| *user != message.author)
            .collect();

        let mut read = 0;
        for user in &audience {
            let Some(mark) = self.find_read_mark(&space.id, user).await? else {
                continue;
            };
            let reached = self
                .find_message(&mark.last_read_message)
                .await?
                .is_some_and(|at| at.sent_at >= message.sent_at);
            if reached {
                read += 1;
            }
        }
        Ok((read, audience.len()))
    }

    /// Search one space (E-06-17).
    ///
    /// Body, author name and attachment name, as `design/screen_chat.md` §7
    /// requires. Withdrawn messages are left out: their body is not shown, so
    /// finding them by it would leak what was taken back.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the viewer may not open the space.
    pub async fn search_in_space(
        &self,
        context: &AuthContext,
        space: &ChatSpaceId,
        query: &str,
    ) -> DbResult<Vec<Message>> {
        self.require_visible_space(context, space).await?;
        let Some(needle) = cobalt_core::search::normalize_query(query)? else {
            return Ok(Vec::new());
        };

        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM message \
                 WHERE space = $space AND revoked = false ORDER BY sent_at DESC"
            ))
            .bind(("space", space.as_str().to_string()))
            .await?
            .take(0)?;
        let candidates: Vec<Message> = rows_to_models(rows)?;

        let mut found = Vec::new();
        for message in candidates {
            let author = self
                .find_user(&message.author)
                .await?
                .map(|record| record.display_name())
                .unwrap_or_default();
            let mut fields: Vec<&str> = vec![&message.body, &author];
            for attachment in &message.attachments {
                fields.push(&attachment.display_name);
            }
            if cobalt_core::search::matches(&fields, &needle) {
                found.push(message);
            }
        }
        Ok(found)
    }
}
