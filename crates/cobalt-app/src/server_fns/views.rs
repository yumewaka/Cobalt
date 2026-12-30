//! What the management screens receive.
//!
//! These are shaped for the screen rather than for storage: names are already
//! resolved, paths already joined, and the permission questions the screen
//! would otherwise have to ask are answered as flags. That keeps the
//! entitlement decisions on the server, where `design/05_non_functional.md`
//! §6.3 requires them, and leaves the screen to draw what it is given.

use serde::{Deserialize, Serialize};

/// Whether a node of the S-03 tree is an organization or a department.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeKind {
    Organization,
    Department,
}

/// One node of the 組織→部署 tree (C-03-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    pub kind: TreeKind,
    pub id: String,
    pub name: String,
    /// Disabled records stay visible, marked 「（削除済み）」, so they can be
    /// brought back (`design/screen_org.md` §3).
    pub disabled: bool,
    pub is_system_admin_org: bool,
    pub children: Vec<TreeNode>,
}

/// What a member row refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberKind {
    Department,
    User,
}

/// One row of the メンバー list (C-03-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRow {
    pub kind: MemberKind,
    pub id: String,
    pub name: String,
    /// Title for a person, nothing for a department.
    pub note: Option<String>,
    /// Present for a person: the affiliation that puts them here, which is
    /// what removing the row withdraws.
    pub affiliation_id: Option<String>,
    pub disabled: bool,
}

/// Where an administrative grant comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrantSource {
    /// Granted to this holder directly; removable here.
    Direct,
    /// Inherited from a department the person belongs to. Shown for context
    /// and edited in S-03, not here (`design/screen_user.md` E-04-11).
    Inherited {
        department_id: String,
        department_name: String,
    },
}

/// One row of a 管理権限 list (C-03-07 / C-04-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRow {
    pub id: String,
    pub target_department_id: String,
    /// Full path, e.g. 「営業部 / 第一営業課」.
    pub target_department_path: String,
    pub include_descendants: bool,
    pub source: GrantSource,
}

/// The detail pane for an organization (S-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationDetail {
    pub id: String,
    pub name: String,
    pub mailing_list: Option<String>,
    pub is_system_admin_org: bool,
    pub disabled: bool,
    /// Name and mailing list may be changed. False for the 「管理者」
    /// organization, whose identity is fixed (`design/08_authz.md` §2.1).
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_create_department: bool,
    /// Whether membership may be changed — the one thing that stays open even
    /// on the 「管理者」 organization.
    pub can_manage_members: bool,
    pub members: Vec<MemberRow>,
}

/// The detail pane for a department (S-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentDetail {
    pub id: String,
    pub organization_id: String,
    pub organization_name: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub parent_path: Option<String>,
    pub mailing_list: Option<String>,
    pub extra_info: Option<String>,
    pub disabled: bool,
    pub can_edit: bool,
    pub members: Vec<MemberRow>,
    /// Authority this department confers on everyone inside it.
    pub grants: Vec<GrantRow>,
}

/// One row of the user list (C-04-02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRow {
    pub id: String,
    pub display_name: String,
    pub title: Option<String>,
    /// 「営業部 / 第一営業課」, or empty when directly under the organization.
    pub department_path: String,
    pub disabled: bool,
}

/// One affiliation of a user (C-04-06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffiliationRow {
    pub id: String,
    pub organization_id: String,
    pub organization_name: String,
    pub department_id: Option<String>,
    pub department_path: Option<String>,
    pub is_primary: bool,
}

/// The detail pane for a user (S-04).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDetail {
    pub id: String,
    pub family_name: String,
    pub given_name: String,
    pub title: Option<String>,
    pub email: String,
    pub extra_info: Option<String>,
    pub disabled: bool,
    /// 「ローカル / SSO 連携済み」 (C-04-10).
    pub has_local_credential: bool,
    pub sso_linked: bool,
    pub affiliations: Vec<AffiliationRow>,
    /// Granted to this person directly.
    pub grants: Vec<GrantRow>,
    /// Inherited from the departments they belong to.
    pub inherited_grants: Vec<GrantRow>,
    pub can_edit: bool,
    /// False when looking at oneself (`design/08_authz.md` §3.4).
    pub can_delete: bool,
    pub is_self: bool,
}

/// An organization offered in a picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationOption {
    pub id: String,
    pub name: String,
    pub is_system_admin_org: bool,
}

/// A department offered in a picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentOption {
    pub id: String,
    /// Full path, so two departments with the same leaf name can be told apart.
    pub path: String,
}

/// What a search hit refers to (S-05). The domain's own notion, re-exported
/// so a screen does not need to reach past this module.
pub use cobalt_core::models::common::PrincipalKind;

/// The icon a listing draws for a kind (`design/screen_search.md` §1).
///
/// A glyph rather than a set member: `design/10_standard_ui.md` §8.1 leaves
/// the icon set to be chosen, and the wireframes use these.
pub fn kind_icon(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Organization => "🏢",
        PrincipalKind::Department => "📁",
        PrincipalKind::User => "👤",
    }
}

/// One row of the search results (C-05-04).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub kind: PrincipalKind,
    pub id: String,
    pub name: String,
    /// Where it sits: 「営業部 / 第一営業課」 for a person, the parent path for
    /// a department.
    pub detail: Option<String>,
}

/// The hits found in one organization, kept apart from the others so the
/// reader can see which organization each came from
/// (`design/screen_search.md` §1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchGroup {
    pub organization_id: String,
    pub organization_name: String,
    /// Whether this is one of the searcher's own organizations. A group that
    /// is not carries only names and identifiers
    /// (`design/08_authz.md` §10).
    pub is_own: bool,
    pub hits: Vec<SearchHit>,
}

/// What one search produced.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub groups: Vec<SearchGroup>,
    /// Set when a named organization could not be reached. Says only that —
    /// never the organization's name (`design/08_authz.md` §10).
    pub cross_organization_error: Option<String>,
}

/// The profile card shown when a name is clicked
/// (`design/10_standard_ui.md` §1.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub display_name: String,
    pub title: Option<String>,
    /// One line per affiliation, 「組織 / 部署」.
    pub affiliations: Vec<String>,
    /// Only filled in for someone in a shared organization; a person reached
    /// across a tenant boundary shows name, department and identifier alone.
    pub email: Option<String>,
    pub extra_info: Option<String>,
    /// Whether to offer the link into ユーザ管理 (S-04).
    pub can_manage: bool,
}

// --- Webストレージ（S-07） ------------------------------------------------

/// One row of the file listing (C-07-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageRow {
    pub id: String,
    pub name: String,
    pub is_directory: bool,
    /// Uppercase extension, e.g. 「MD」. Empty for a directory.
    pub kind_label: String,
    /// Already phrased, e.g. 「12 KB」.
    pub size_label: String,
    /// Already phrased in the viewer's terms (`design/10_standard_ui.md` §3.4).
    pub updated_label: String,
    pub can_edit: bool,
    /// Whether the in-place editor is offered (E-07-10 / E-07-11).
    pub editable_text: bool,
    /// The record is there but the bytes are not
    /// (`design/09_runtime_spec.md` §2.3).
    pub content_missing: bool,
}

/// One step of the breadcrumb (C-07-02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrumbView {
    pub id: String,
    /// Absent when the viewer may not see this ancestor; the screen then shows
    /// 「（参照権限なし）」 and does not link it.
    pub name: Option<String>,
}

/// What the listing pane needs (S-07-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryView {
    pub id: String,
    pub name: String,
    pub crumbs: Vec<CrumbView>,
    /// Whether the viewer may create and upload here.
    pub can_write: bool,
    /// Whether the viewer may rename, delete or re-permission the directory.
    pub can_edit: bool,
    pub rows: Vec<StorageRow>,
}

/// One node of the storage tree (C-07-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageTreeNode {
    pub id: String,
    pub name: String,
    /// Whether it has directories inside it, so the screen knows to draw a
    /// disclosure control.
    pub has_children: bool,
    /// Whether it may be chosen as a destination (S-07-4).
    pub can_write: bool,
}

/// One row of the ACL editor (C-07-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclRow {
    pub kind: PrincipalKind,
    pub principal_id: String,
    /// Resolved name; 「（削除済み）」 when the target is gone.
    pub name: String,
    /// `"edit"` or `"view"`.
    pub level: String,
    /// Copied down from an ancestor by 「配下へ適用」.
    pub inherited: bool,
}

/// What the ACL editor needs (S-07-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclView {
    pub node_id: String,
    pub node_name: String,
    pub is_directory: bool,
    /// The organization whose members may be named here (§5).
    pub organization_id: Option<String>,
    pub entries: Vec<AclRow>,
}

/// What the in-place editor needs (S-07-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFileView {
    pub id: String,
    pub name: String,
    pub content: String,
    /// The fingerprint the editor was opened with, handed back on save so a
    /// concurrent change can be noticed (E-07-13).
    pub content_hash: String,
    /// Whether to offer the preview toggle.
    pub is_markdown: bool,
}

/// The outcome of registering a user or re-issuing a password.
///
/// The temporary password is shown once and never stored in the clear
/// (`design/screen_user.md` §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporaryPassword {
    pub user_id: String,
    pub display_name: String,
    pub password: String,
    /// Set when the storage area could not be prepared yet, so the screen can
    /// say so rather than imply everything is ready
    /// (`design/09_runtime_spec.md` §3.1).
    pub storage_warning: Option<String>,
}

// --- Chat（S-06） -----------------------------------------------------------

/// One row of the space list (C-06-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRow {
    pub id: String,
    pub name: String,
    /// Messages the viewer has not read, their own excluded.
    pub unread: usize,
    /// Whether any unread one names them, which the list emphasises.
    pub mentions_me: bool,
    /// Whether the viewer may open the settings (C-06-13).
    pub can_administer: bool,
}

/// One attachment on a message (E-06-09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentView {
    pub node_id: String,
    pub name: String,
    pub size_label: String,
}

/// One emoji and who has used it (C-06-09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionView {
    pub emoji: String,
    pub count: usize,
    /// Whether the viewer is one of them, so the chip can show as pressed.
    pub mine: bool,
}

/// One message as the conversation draws it (C-06-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageView {
    pub id: String,
    /// 「山本 一郎（削除済み）」 once the sender has been disabled.
    pub author_name: String,
    pub author_id: String,
    /// Rendered from Markdown and already made safe; empty when withdrawn.
    pub body_html: String,
    /// The source, handed back when the author opens the editor.
    pub body: String,
    pub sent_label: String,
    pub edited: bool,
    pub revoked: bool,
    /// Whether the viewer wrote it, which decides the menu (E-06-13).
    pub mine: bool,
    /// Whether it names the viewer, which the conversation emphasises.
    pub mentions_me: bool,
    pub attachments: Vec<AttachmentView>,
    pub reactions: Vec<ReactionView>,
    /// Replies in its thread; zero hides the link (C-06-10).
    pub replies: usize,
    /// 「既読 m/n」 for one's own messages only (C-06-11).
    pub read_tally: Option<(usize, usize)>,
}

/// What the conversation pane needs (S-06-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationView {
    pub space_id: String,
    pub space_name: String,
    /// How many people the space covers right now, for the header.
    pub member_count: usize,
    pub can_administer: bool,
    pub messages: Vec<MessageView>,
    /// Whether an older page exists, so the screen offers to load it
    /// (E-06-25).
    pub has_more: bool,
}

/// One member row of the settings pane (S-06-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceMemberRow {
    pub kind: PrincipalKind,
    pub principal_id: String,
    pub name: String,
    /// `"edit"` or `"view"`.
    pub level: String,
    /// Whether this row is the viewer themself, which the screen marks.
    pub is_me: bool,
}

/// What the settings pane needs (S-06-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceSettingsView {
    pub space_id: String,
    pub name: String,
    /// The organization whose people the picker starts in.
    pub organization_id: String,
    pub members: Vec<SpaceMemberRow>,
}

/// A thread and the message it hangs from (S-06-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadView {
    pub space_id: String,
    pub parent: MessageView,
    pub replies: Vec<MessageView>,
}

/// One hit of the in-space search (S-06-4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageHit {
    pub id: String,
    pub author_name: String,
    pub sent_label: String,
    /// Plain text, trimmed for the list — never rendered as Markdown, so a
    /// result row cannot carry markup.
    pub excerpt: String,
}

/// One offer of the mention menu (E-06-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionCandidate {
    pub kind: PrincipalKind,
    /// What gets written into the body after the `@`.
    pub name: String,
    /// Shown beside the name so two people with one name can be told apart.
    pub principal_id: String,
}

// --- メール（S-08・S-13-3） -------------------------------------------------

/// One account in the switcher and the settings list (C-08-01, C-13-09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAccountRow {
    pub id: String,
    pub display_name: String,
    pub address: String,
    /// Unread across the account's inbox.
    pub unread: usize,
    /// The connection badge: `None` when the last sync was clean.
    pub last_error: Option<String>,
    pub last_sync_label: Option<String>,
}

/// One mailbox (C-08-02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxRow {
    pub id: String,
    /// 「受信トレイ」 and the rest for the standard roles, the server's own
    /// name otherwise.
    pub name: String,
    pub icon: String,
    pub unread: usize,
    /// `"inbox"` / `"sent"` / `"drafts"` / `"trash"` / `"other"`.
    pub role: String,
}

/// One row of the mail list (C-08-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailRow {
    pub id: String,
    /// The sender's name, falling back to the address.
    pub from_label: String,
    pub subject: String,
    pub sent_label: String,
    pub has_attachment: bool,
    pub seen: bool,
}

/// One attachment of an opened mail (C-08-06).
///
/// Identified by position rather than by an identifier of its own: the parts
/// are not stored, so the only stable handle is where it sits in the message
/// that was just fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAttachmentView {
    pub index: usize,
    pub name: String,
    pub size_label: String,
}

/// One opened mail (C-08-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailBodyView {
    pub id: String,
    pub subject: String,
    pub from_label: String,
    pub from_address: String,
    pub to_addresses: Vec<String>,
    pub cc_addresses: Vec<String>,
    pub sent_label: String,
    /// The body as safe HTML. A plain-text mail is escaped and its line breaks
    /// kept; an HTML mail is sanitised and its external images withheld.
    pub body_html: String,
    /// The plain text, used to build the quotation of a reply.
    pub body_text: String,
    /// Whether the original carried remote images that were held back
    /// (E-08-17).
    pub has_remote_images: bool,
    pub attachments: Vec<MailAttachmentView>,
}

/// The initial values of the compose form (S-08-2).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ComposeDraft {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// Set when replying, so the thread can be followed by the recipient.
    pub in_reply_to: String,
    /// Already staged in the outbox — a forward brings the original's along
    /// (E-08-10).
    #[serde(default)]
    pub attachments: Vec<ComposeAttachment>,
}

/// What the compose form sends: a mail to go out, or to keep as a draft
/// (S-08-2). One value rather than eight arguments.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OutgoingMail {
    pub account_id: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// Set when replying, so the thread can be followed by the recipient.
    pub in_reply_to: String,
    /// Comma-separated outbox ids of the attachments (C-08-10).
    pub attachment_ids: String,
}

/// One attachment waiting in the outbox, as the compose form lists it
/// (C-08-10). The bytes stay on the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeAttachment {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// The stored settings of one account (S-13-3).
///
/// The password is never carried back — 「伏字のまま、再入力でのみ更新する」
/// (`design/05_non_functional.md` §6.1). `has_password` says whether one is on
/// record, so the form can show that without revealing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAccountForm {
    pub id: String,
    pub display_name: String,
    pub address: String,
    pub incoming_protocol: String,
    pub incoming_host: String,
    pub incoming_port: u16,
    pub incoming_encryption: String,
    pub incoming_username: String,
    pub has_incoming_password: bool,
    pub outgoing_host: String,
    pub outgoing_port: u16,
    pub outgoing_encryption: String,
    pub outgoing_username: String,
    pub has_outgoing_password: bool,
    pub use_incoming_auth_for_smtp: bool,
    pub sync_interval_minutes: u32,
}

// --- スケジュール（S-09） ---------------------------------------------------

/// One block on the calendar (C-09-03).
///
/// The shape follows the viewer's access rather than the stored record: a
/// 「予定あり」 block has no title field to leak, because the server never put
/// one in (`design/08_authz.md` §8.1). Hiding a value in the UI would leave it
/// in the response for anyone who looked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarBlock {
    pub event_id: String,
    /// Which occurrence, for a repeating event. Empty for a one-off.
    pub occurrence_start: String,
    pub start_at: String,
    pub end_at: String,
    pub all_day: bool,
    /// Absent when the viewer may see only that the time is taken.
    pub title: Option<String>,
    pub location: Option<String>,
    /// Whose calendar this belongs to, for the colour.
    pub owner_id: String,
    pub owner_name: String,
    /// Whether the viewer may open the details at all (E-09-03).
    pub openable: bool,
    /// Whether the viewer may edit it — the organizer alone.
    pub editable: bool,
    /// Whether a web meeting is attached, which the block marks with 🎥.
    pub has_meeting: bool,
    /// Whether this occurrence was changed away from its rule.
    pub modified: bool,
    /// Whether the event repeats, which decides if the scope question is asked.
    pub repeating: bool,
}

/// The full detail of one event (S-09-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDetail {
    pub event_id: String,
    pub occurrence_start: String,
    pub title: String,
    pub start_at: String,
    pub end_at: String,
    pub all_day: bool,
    pub location: String,
    pub note: String,
    /// `"title"` or `"private"`.
    pub visibility: String,
    pub organizer_name: String,
    /// True when the viewer is the organizer; a participant may look but not
    /// change (E-09-18).
    pub editable: bool,
    pub repeating: bool,
    pub recurrence: Option<RecurrenceForm>,
    pub participants: Vec<ParticipantRow>,
    pub notify_by_mail: bool,
    pub meeting_id: Option<String>,
}

/// The recurrence as the form shows it (C-09-09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecurrenceForm {
    /// `"daily"` / `"weekly"` / `"monthly"` / `"yearly"`.
    pub frequency: String,
    pub interval: u32,
    /// `"never"` / `"count"` / `"until"`.
    pub end_kind: String,
    pub count: Option<u32>,
    /// `YYYY-MM-DD`, when the end is a date.
    pub until: Option<String>,
}

/// One invited principal (C-09-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantRow {
    pub kind: PrincipalKind,
    pub principal_id: String,
    pub name: String,
}

/// One person's row in the availability comparison (S-09-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailabilityRow {
    pub user_id: String,
    pub name: String,
    /// The spans already taken, whatever the viewer may see of them. Only the
    /// times travel — comparing availability never needs the titles.
    pub busy: Vec<BusySpan>,
}

/// One taken span in the comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusySpan {
    pub start_at: String,
    pub end_at: String,
}

/// The system settings as S-14 shows them.
///
/// The three secrets are never in here. What travels is only whether each one
/// has been stored, which is what the screen needs to draw 「保存済み」 and to
/// know that an empty box means 「変えない」（`design/screen_settings.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsView {
    // S-14-1 ストレージ
    pub storage_root_path: String,
    pub storage_state: StorageState,
    pub max_file_size_gb: u32,
    pub default_org_quota_gb: u32,

    // S-14-2 認証・SSO
    pub sso_enabled: bool,
    pub sso_issuer_url: String,
    pub sso_client_id: String,
    pub sso_client_secret_stored: bool,
    /// `email` / `user_id` / `external_id`, empty when unchosen.
    pub sso_match_key: String,
    /// What the SSO provider must be told to call back
    /// (C-14-07). Read-only.
    pub redirect_uri: String,
    pub password_min_length: u32,
    pub password_require_upper: bool,
    pub password_require_lower: bool,
    pub password_require_digit: bool,
    pub password_require_symbol: bool,
    pub session_hours: u32,
    pub session_persistent_days: u32,
    pub login_attempt_limit: u32,
    pub login_lock_minutes: u32,

    // S-14-3 通知・メール送信
    pub smtp_enabled: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    /// `none` / `ssl_tls` / `starttls`.
    pub smtp_encryption: String,
    pub smtp_username: String,
    pub smtp_password_stored: bool,
    pub smtp_from_address: String,
    pub push_keys_stored: bool,
    /// The public half, for the administrator to see which key is live.
    pub push_public_key: String,

    // S-14-4 Web会議
    pub media_server_url: String,
    /// どの鍵で署名したかを示す識別子。秘密ではないので画面に戻してよい。
    pub media_server_api_key: String,
    pub media_server_secret_stored: bool,
    /// 中継サーバの接続先（C-14-20）。1台でも UDP／TCP／TLS で複数になる。
    pub turn_endpoints: Vec<String>,
    pub turn_secret_stored: bool,
    pub credential_ttl_hours: u32,
    pub recording_enabled: bool,
    pub recording_retention_days: u32,
    /// 録画の受け渡し先。メディアサーバから見たパスと、cobalt から見たパス。
    pub recording_egress_path: String,
    pub recording_exchange_path: String,

    // S-14-6 バックアップ（一覧の●の判定にだけ使う。中身は
    // `BackupSettingsView` が運ぶ）
    pub backup_path: String,

    // S-14-5 初期セットアップ・共通
    pub setup_completed: bool,
    /// 最終更新者と更新日時（C-14-15）。
    pub updated_by: String,
    pub updated_at: String,
}

/// What the storage state line says (C-14-03, §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageState {
    /// `not_configured` / `ready` / `unavailable`.
    pub status: String,
    /// Why it is unusable, when it is. Empty otherwise.
    pub reason: String,
    /// Absent when no volume could be matched.
    pub available_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// True once the volume passes the warning threshold (§3 容量逼迫).
    pub running_low: bool,
}

/// The outcome of a connection test (C-14-08, §3).
///
/// The reason is separated from the plain failure because §3 asks for
/// 到達不可・認証失敗・証明書エラー to be told apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub ok: bool,
    /// 「接続に成功しました」 or what went wrong.
    pub detail: String,
}

/// One line of the notification centre (C-12-02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRow {
    pub notification_id: String,
    /// The wire word of the category, e.g. `mention`.
    pub category: String,
    /// Which filter tab it belongs under (`screen_notification.md` C-12-01).
    pub filter: String,
    /// The icon the list shows, chosen by category.
    pub icon: String,
    pub summary: String,
    /// Where clicking goes. Empty when the source no longer exists, which the
    /// screen turns into 「参照先が見つかりません」 (§4 発生元が消えた).
    pub link: String,
    pub read: bool,
    pub occurred_at: String,
}

/// What the bell and the panel need in one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationFeed {
    pub rows: Vec<NotificationRow>,
    pub unread: usize,
    /// Set when older notifications remain, so 「すべて見る」 can page (E-12-10).
    pub has_more: bool,
}

/// The notification settings table (S-13-4, C-13-12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationSettingsView {
    pub rows: Vec<NotificationRuleRow>,
    pub quiet_hours_enabled: bool,
    /// `HH:MM`, empty when unset.
    pub quiet_from: String,
    pub quiet_to: String,
    /// Whether mail can go out at all — S-14-3 may have nothing configured,
    /// and §7 asks that the warning appear here too.
    pub smtp_configured: bool,
    /// How many browsers are registered for push (§4.3).
    pub push_subscriptions: usize,
    /// The key this browser subscribes with; empty until the instance has one.
    pub push_public_key: String,
}

/// One row of that table. In-app is not offered: it cannot be switched off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRuleRow {
    /// Comma-separated wire words. One row may cover two categories —
    /// 「予定の招待・変更」 is `event_invite,event_change`.
    pub categories: String,
    pub label: String,
    pub mail: bool,
    pub push: bool,
}

/// One line of the wiki list (C-11-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiRow {
    pub page_id: String,
    pub title: String,
    /// `private` or `published`, which decides the 🔒 / 📄 icon.
    pub status: String,
    pub author_name: String,
    pub updated_at: String,
    /// Whether this viewer may rewrite it, for the 「自分が編集できる」 filter.
    pub editable: bool,
}

/// One page as S-11-2 shows it.
///
/// The body travels as Markdown, not as rendered HTML: the renderer that drops
/// raw HTML lives in `cobalt-core::markdown`, and sending HTML from here would
/// put the safety decision on the wire where it could be bypassed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiDetail {
    pub page_id: String,
    pub title: String,
    pub body: String,
    pub status: String,
    /// 「公開（営業部・開発部）」 as the badge shows it (C-11-05).
    pub scope_label: String,
    pub author_name: String,
    pub updated_by: String,
    pub updated_at: String,
    /// The stamp the editor must send back so a clash can be noticed
    /// (E-11-07). Empty when the page has never been written to.
    pub body_updated_at: String,
    /// Whether the 編集 button is drawn (C-11-06).
    pub editable: bool,
    /// Whether the ⚙ button is drawn — the author alone (C-11-07).
    pub administrable: bool,
}

/// What S-11-4 edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPublication {
    pub page_id: String,
    pub title: String,
    /// `private` or `published`.
    pub status: String,
    /// `organization` or `departments`, empty while private.
    pub scope: String,
    pub departments: Vec<PrincipalSummary>,
    pub include_descendants: bool,
    pub editors: Vec<PrincipalSummary>,
}

/// A department or user named in the publication settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalSummary {
    pub id: String,
    pub name: String,
}

/// One row of the audit log (C-15-06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRow {
    pub entry_id: String,
    pub occurred_at: String,
    pub actor_label: String,
    /// Empty for an act with no identifiable actor, such as a failed login.
    pub actor_id: String,
    /// The Japanese name of the category, as the table shows it.
    pub category: String,
    /// The wire word, for the filter.
    pub category_word: String,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    pub target_label: String,
    /// 「成功」 or 「失敗」.
    pub result: String,
    pub remote_addr: String,
    pub detail: String,
}

/// One page of the audit log, with the total the filter matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFeed {
    pub rows: Vec<AuditRow>,
    /// How many the filter matches in all, for 「1〜50件 / 1,284件」.
    pub total: usize,
    /// True once the total passes the export limit (E-15-05).
    pub too_many_to_export: bool,
}

/// What S-14-6 shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSettingsView {
    pub path: String,
    pub include_database: bool,
    pub include_storage: bool,
    pub schedule_enabled: bool,
    /// `HH:MM`.
    pub schedule_time: String,
    pub keep_generations: u32,
    pub rows: Vec<BackupGenerationRow>,
    /// True while a restore is running, which disables everything (§8.2).
    pub under_maintenance: bool,
}

/// One row of the generation table (C-14-18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupGenerationRow {
    pub generation_id: String,
    pub label: String,
    pub size_bytes: u64,
    pub started_at: String,
    /// `running` / `succeeded` / `failed`.
    pub status: String,
    /// 「手動」 or 「定期」.
    pub trigger: String,
    /// 「データベース・ストレージ」.
    pub targets: String,
    pub error_message: String,
    /// Whether this generation can be restored from — a failed run cannot.
    pub restorable: bool,
}

/// One relay the client should try, with credentials that expire
/// (`design/09_runtime_spec.md` §6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IceServerView {
    /// Every address of the same relay: UDP, TCP and TLS are separate URLs.
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

/// Everything one participant needs to reach the media server
/// (`design/09_runtime_spec.md` §6.3).
///
/// Fetched afresh on each join rather than rendered into the page: the client
/// holds no configuration of its own, so where meetings happen can change
/// without shipping a new bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinGrantView {
    pub media_server_url: String,
    pub room: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ice_servers: Vec<IceServerView>,
}

/// What the lobby (S-10-2) shows before anyone enters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingLobbyView {
    pub meeting_id: String,
    pub title: String,
    pub host_name: String,
    /// `host` / `invited` / `guest`.
    pub standing: String,
    /// `admitted` / `waiting` / `rejected` / `left`.
    pub state: String,
    /// `scheduled` / `active` / `ended`.
    pub status: String,
    /// False when S-14-4 was never filled in; the screen then says so rather
    /// than offering a button that cannot work (§6.6).
    pub media_configured: bool,
    /// A relay is optional. False only weakens restrictive networks.
    pub relay_configured: bool,
}

/// One waiting guest, for the host's panel (C-10-15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestRequestView {
    pub user_id: String,
    pub name: String,
}

/// A meeting in the listing (S-10-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingRowView {
    pub meeting_id: String,
    pub title: String,
    pub status: String,
    pub join_url_token: String,
    pub is_host: bool,
}

/// One project in the listing (C-16-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRowView {
    pub project_id: String,
    pub name: String,
    pub member_count: usize,
    pub is_manager: bool,
    /// Whether the period has passed. False for anyone who may not see the
    /// period at all — otherwise the flag would leak it.
    pub ended: bool,
}

/// One person taking part (C-16-09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMemberView {
    pub user_id: String,
    pub name: String,
    pub is_manager: bool,
}

/// A project as one caller may see it (S-16-2).
///
/// **The rate and the period are absent, not hidden**, for someone who may not
/// see them (`design/08_authz.md` §12). A value that reaches the browser has
/// been disclosed, whatever the screen does with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDetailView {
    pub project_id: String,
    pub name: String,
    pub department: String,
    pub is_manager: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_rate: Option<u64>,
    /// Whether the rate field should be drawn at all.
    pub can_see_rate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<String>,
    pub can_see_period: bool,
    /// The switches themselves. Only a manager is shown these.
    pub disclose_rate: bool,
    pub disclose_period: bool,
    pub members: Vec<ProjectMemberView>,
}

/// What the edit form submits (E-16-02, E-16-08).
///
/// One value rather than eight arguments. The fields belong together — they
/// are the project as the manager just described it — and a long argument list
/// invites callers to pass them in the wrong order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEdit {
    pub project_id: String,
    pub name: String,
    /// Blank when the project hangs off the organization itself.
    pub department_id: String,
    /// Blank when there is no figure. Text so that an empty box is not a zero.
    pub monthly_rate: String,
    pub starts_on: String,
    pub ends_on: String,
    pub disclose_rate: bool,
    pub disclose_period: bool,
}

/// One issue in the listing (S-17-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRowView {
    pub issue_id: String,
    pub title: String,
    pub status: String,
    pub progress: u8,
    pub due_on: String,
    pub primary_assignee: String,
    /// Past its date and not finished. Worked out server-side so every screen
    /// agrees on what 「遅れ」 means.
    pub overdue: bool,
    /// Whether the caller holds it.
    pub mine: bool,
}

/// One issue in full (S-17-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueDetailView {
    pub issue_id: String,
    pub project_id: String,
    pub project_name: String,
    pub title: String,
    pub body: String,
    /// Rendered on the server. Scripts never survive the trip
    /// (`design/05_non_functional.md` §6.4).
    pub body_html: String,
    pub starts_on: String,
    pub due_on: String,
    pub finished_on: String,
    pub primary_assignee_id: String,
    pub primary_assignee: String,
    /// Identifier and display name, in that order.
    pub assignees: Vec<(String, String)>,
    pub progress: u8,
    pub status: String,
    pub overdue: bool,
    /// The server's answer, not the screen's guess (`08_authz.md` §13).
    pub can_delete: bool,
    /// Identifier and name of each live attachment (E-17-05).
    pub attachments: Vec<(String, String)>,
}

/// What the issue form submits (E-17-01, E-17-02).
///
/// A blank `issue_id` means a new ticket. One shape for both saves the screen
/// from keeping two nearly identical forms in step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueEdit {
    pub issue_id: String,
    pub project_id: String,
    pub title: String,
    pub body: String,
    pub starts_on: String,
    pub due_on: String,
    pub finished_on: String,
    pub primary_assignee: String,
    /// Comma-separated. Form encoding has no empty-list form.
    pub assignees: String,
    pub progress: String,
    pub status: String,
}

/// One line of the day's account, as the screen holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkDetailInput {
    /// A project identifier, or the word `break`.
    pub target: String,
    /// Minutes, as text — an empty box is not a zero.
    pub minutes: String,
    pub note: String,
}

/// One day (S-18-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttendanceDayView {
    pub work_date: String,
    pub started_at: String,
    pub ended_at: String,
    pub details: Vec<WorkDetailInput>,
    pub worked_minutes: u32,
    pub accounted_minutes: u32,
    /// **The difference, named.** Empty when the two agree
    /// (`design/09_runtime_spec.md` §12.2).
    pub balance_message: String,
    pub can_settle: bool,
    pub fixed: bool,
    pub on_leave: bool,
    pub overtime_minutes: u32,
}

/// One threshold and whether it has been passed (C-18-04).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThresholdView {
    pub hours: u32,
    pub passed: bool,
}

/// One month (S-18-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttendanceMonthView {
    pub year: i32,
    pub month: u32,
    /// Whose 36協定 is being applied. Shown so the figures can be explained.
    pub organization: String,
    /// Non-empty when the principal affiliation is still undecided; the screen
    /// asks before anything may be entered (`09_runtime_spec.md` §12.1).
    pub needs_choice: Vec<(String, String)>,
    pub days: Vec<AttendanceDayView>,
    pub worked_minutes: u32,
    pub overtime_minutes: u32,
    pub thresholds: Vec<ThresholdView>,
    /// False when looking at somebody else's month; the screen then offers no
    /// way to write.
    pub is_self: bool,
}

/// One input of a form (C-19-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormFieldView {
    pub key: String,
    pub label: String,
    /// One of the six shapes (`design/07_data_model.md` §13.2).
    pub field_type: String,
    pub required: bool,
    pub choices: Vec<String>,
}

/// One form as the management screen lists it (S-19-4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestFormView {
    pub form_id: String,
    pub name: String,
    /// `leave` / `expense` / `general`.
    pub kind: String,
    pub steps: u8,
    /// Blank when nothing is chased.
    pub remind_after_days: String,
    pub description: String,
    pub fields: Vec<FormFieldView>,
    /// Which organization it belongs to, so an editor of several can tell
    /// them apart.
    pub organization: String,
}

/// What the form editor submits (C-19-10, C-19-11).
///
/// One value rather than a long argument list, for the same reason as
/// [`ProjectEdit`]: these are the form as the administrator just described it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormEdit {
    /// Blank to create.
    pub form_id: String,
    /// Which organization it belongs to. Ignored when editing.
    pub organization_id: String,
    pub name: String,
    pub kind: String,
    pub steps: u8,
    /// Blank for no reminder. Text so an empty box is not a zero.
    pub remind_after_days: String,
    pub description: String,
    pub fields: Vec<FormFieldEdit>,
}

/// One input being defined (C-19-11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormFieldEdit {
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub required: bool,
    /// Only meaningful for `choice`; carried as one line separated by 「、」
    /// because a form encoding has no representation for an empty list.
    pub choices: String,
}

/// One delegation as S-19-5 lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationView {
    pub delegation_id: String,
    pub delegate: String,
    pub delegate_id: String,
    pub valid_from: String,
    pub valid_to: String,
    /// Whether it is in force today. Worked out server-side so the screen does
    /// not have to agree with the server about what 「今日」 means.
    pub in_force: bool,
}

/// One step of a route, as the screen shows it (C-19-04).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepView {
    pub order: u8,
    pub candidates: Vec<String>,
    pub decision: String,
    pub decided_by: String,
    /// Whose turn it was, when a delegate decided. Both are shown so that
    /// 「誰の権限で誰が決めたか」 stays readable.
    pub on_behalf_of: String,
    pub decided_at: String,
    pub comment: String,
    pub skipped_reason: String,
    /// Whether this is the step now waiting.
    pub current: bool,
}

/// One request in a listing (S-19-1, S-19-2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestRowView {
    pub request_id: String,
    pub form_name: String,
    pub applicant: String,
    /// Includes `returned`, which is not a stored state but is worth showing
    /// apart in a list (`design/09_runtime_spec.md` §13.2).
    pub status: String,
    pub current_step: u8,
    pub total_steps: u8,
    pub waiting_on: String,
    pub submitted_at: String,
    pub stalled_days: i64,
}

/// One request in full (S-19-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestDetailView {
    pub request_id: String,
    /// The form it was made from, so it can be copied into a new one (E-19-09).
    pub form_id: String,
    pub form_name: String,
    pub applicant: String,
    pub status: String,
    /// The **frozen** definition, so the screen renders what was submitted
    /// against rather than what the form says today.
    pub fields: Vec<FormFieldView>,
    pub values: Vec<(String, String)>,
    pub steps: Vec<StepView>,
    pub submitted_at: String,
    pub can_decide: bool,
    pub can_withdraw: bool,
    /// The applicant may correct and resubmit it (E-19-07): a draft, or one
    /// just sent back.
    pub can_edit: bool,
    pub is_mine: bool,
}

/// S-13-2 in one read (C-13-06〜C-13-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityInfoView {
    pub password_min_length: usize,
    pub password_requirements: String,
    /// SSO is configured at all; without it the 連携 line is not drawn (§3).
    pub sso_enabled: bool,
    /// This session came through SSO.
    pub signed_in_with_sso: bool,
    /// A local password exists to change.
    pub has_local_credential: bool,
    pub sessions: Vec<SessionRow>,
}

/// One signed-in device (C-13-08), newest activity first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRow {
    pub id: String,
    pub label: String,
    pub remote_addr: String,
    pub issued_label: String,
    pub last_seen_label: String,
    pub persistent: bool,
    /// The session carrying this very request; it cannot be revoked here.
    pub is_current: bool,
}

/// S-13-5, as the keys the enums serialise to (`system` / `light` / `dark`,
/// `normal` / `compact`, `sunday` / `monday`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySettingsView {
    pub theme: String,
    pub density: String,
    pub week_start: String,
}
