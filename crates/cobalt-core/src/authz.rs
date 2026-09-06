//! Permission resolution — the rules of `design/08_authz.md`.
//!
//! cobalt has two independent layers of authority and they must not be
//! confused (§1):
//!
//! - **管理権限** over the organizational structure — organizations,
//!   departments, users.
//! - **編集権限／参照権限** over one resource — a chat space, a storage node,
//!   a wiki page, an event, a meeting.
//!
//! Holding one says nothing about the other. The single exception is the
//! 「管理者」 organization (§2.1), whose members hold both, minus the handful of
//! things privilege never reaches: other people's messages, mail, private wiki
//! pages and private events.
//!
//! Everything here is a pure function of an [`AuthContext`] — a snapshot of one
//! user's active affiliations and resolved administrative reach — and the
//! record being judged. Nothing touches the database, so the rules can be
//! tested exhaustively and are evaluated identically wherever they are called
//! (`design/08_authz.md` §12.1 keeps recomputation per request: at 100
//! concurrent users with a shallow hierarchy that is cheap enough).

use std::collections::HashSet;

use crate::ids::{DepartmentId, OrganizationId, UserId};
use crate::models::chat::{ChatSpace, Message};
use crate::models::common::{ActorRef, PermissionEntry, PermissionLevel, PrincipalRef};
use crate::models::issue::Issue;
use crate::models::mail::MailAccount;
use crate::models::meeting::Meeting;
use crate::models::org::Department;
use crate::models::project::{Project, ProjectRole};
use crate::models::schedule::{Event, EventVisibility};
use crate::models::storage::{NodeRole, StorageNode};
use crate::models::wiki::{PublishScope, WikiPage, WikiStatus};

/// Everything about one signed-in user that a permission decision needs.
///
/// Only **active** memberships belong in here. `design/08_authz.md` §2.2 says
/// an entry pointing at a disabled organization, department or user has no
/// effect; building the snapshot from active rows alone satisfies that without
/// a lookup at decision time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthContext {
    /// The user the decision is about.
    pub user: UserId,
    /// Member of the 「管理者」 organization (§2.1).
    pub is_system_admin: bool,
    /// Organizations the user is actively affiliated with.
    pub organizations: HashSet<OrganizationId>,
    /// Departments the user is actively affiliated with — exact matches only.
    pub departments: HashSet<DepartmentId>,
    /// The above plus every ancestor of them. A rule that says "this
    /// department or anything below it" holds exactly when the named
    /// department is in this set.
    pub department_ancestors: HashSet<DepartmentId>,
    /// The user's 管理範囲, already expanded down the tree (§3.1): direct
    /// grants, grants inherited from the departments they belong to, and the
    /// descendants of both where `include_descendants` was set.
    pub admin_departments: HashSet<DepartmentId>,
    /// Organizations in which the user holds any administrative reach at all.
    /// Needed for the operations scoped to an organization rather than to one
    /// department — creating a department directly under an organization, or
    /// registering a user (§3.2).
    pub admin_organizations: HashSet<OrganizationId>,
}

impl AuthContext {
    /// A context with no authority whatsoever, to build upon.
    pub fn new(user: UserId) -> Self {
        Self {
            user,
            is_system_admin: false,
            organizations: HashSet::new(),
            departments: HashSet::new(),
            department_ancestors: HashSet::new(),
            admin_departments: HashSet::new(),
            admin_organizations: HashSet::new(),
        }
    }

    /// Whether the user belongs to `organization`.
    pub fn belongs_to_organization(&self, organization: &OrganizationId) -> bool {
        self.organizations.contains(organization)
    }

    /// Whether the user belongs to `department` itself.
    pub fn belongs_to_department(&self, department: &DepartmentId) -> bool {
        self.departments.contains(department)
    }

    /// Whether the user belongs to `department` or to anything below it.
    pub fn belongs_at_or_below(&self, department: &DepartmentId) -> bool {
        self.department_ancestors.contains(department)
    }

    /// Whether the user holds any administrative authority at all, which is
    /// what decides whether the 管理 (👥) entry is drawn
    /// (`design/screen_common.md` §1.1).
    pub fn has_admin_scope(&self) -> bool {
        self.is_system_admin || !self.admin_departments.is_empty()
    }
}

/// Whether `ctx`'s user is the principal a permission entry points at
/// (`design/08_authz.md` §2.2).
///
/// A department entry names that department alone — permission entries have no
/// notion of descendants, unlike administrative grants.
pub fn matches_principal(ctx: &AuthContext, principal: &PrincipalRef) -> bool {
    match principal {
        PrincipalRef::User(id) => *id == ctx.user,
        PrincipalRef::Department(id) => ctx.belongs_to_department(id),
        PrincipalRef::Organization(id) => ctx.belongs_to_organization(id),
    }
}

/// Combine every entry that applies to the user, taking the strongest
/// (`design/08_authz.md` §2.3). There is no deny level: an absent permission is
/// expressed by granting nothing.
pub fn effective_level(ctx: &AuthContext, entries: &[PermissionEntry]) -> Option<PermissionLevel> {
    entries
        .iter()
        .filter(|entry| matches_principal(ctx, &entry.principal))
        .map(|entry| entry.level)
        .max()
}

// --- 管理権限（§3） --------------------------------------------------------

/// Whether the user may create, rename or delete organizations (§3.2).
/// Reserved to the 「管理者」 organization.
pub fn can_manage_organizations(ctx: &AuthContext) -> bool {
    ctx.is_system_admin
}

/// Whether the user may look at an organization's membership (§3.2): being
/// affiliated with it is enough, as is holding any administrative reach in it.
pub fn can_view_organization(ctx: &AuthContext, organization: &OrganizationId) -> bool {
    ctx.is_system_admin
        || ctx.belongs_to_organization(organization)
        || ctx.admin_organizations.contains(organization)
}

/// Whether the user may create a department under `parent`, or directly under
/// `organization` when `parent` is `None` (§3.2).
pub fn can_create_department(
    ctx: &AuthContext,
    organization: &OrganizationId,
    parent: Option<&DepartmentId>,
) -> bool {
    if ctx.is_system_admin {
        return true;
    }
    match parent {
        Some(parent) => ctx.admin_departments.contains(parent),
        None => ctx.admin_organizations.contains(organization),
    }
}

/// Whether the user may update or disable `department` (§3.2).
pub fn can_manage_department(ctx: &AuthContext, department: &Department) -> bool {
    ctx.is_system_admin || ctx.admin_departments.contains(&department.id)
}

/// Whether the user may register a user into `organization` (§3.2).
pub fn can_register_user(ctx: &AuthContext, organization: &OrganizationId) -> bool {
    ctx.is_system_admin || ctx.admin_organizations.contains(organization)
}

/// Whether the user may update, disable or re-issue the password of a user
/// whose affiliations are `affiliations` (§3.2).
///
/// The target is reachable when any department they belong to falls in the
/// caller's 管理範囲. A target with no department is reachable when the caller
/// holds authority anywhere in that organization.
///
/// Disabling oneself is refused separately (§3.4); this only answers the
/// question of reach.
pub fn can_manage_user<'a>(
    ctx: &AuthContext,
    affiliations: impl IntoIterator<Item = (&'a OrganizationId, Option<&'a DepartmentId>)>,
) -> bool {
    if ctx.is_system_admin {
        return true;
    }
    affiliations
        .into_iter()
        .any(|(organization, department)| match department {
            Some(department) => ctx.admin_departments.contains(department),
            None => ctx.admin_organizations.contains(organization),
        })
}

/// Whether the user may grant administrative authority over
/// `target_department` (§3.2): the department must already be within their own
/// reach.
pub fn can_grant_admin(ctx: &AuthContext, target_department: &DepartmentId) -> bool {
    ctx.is_system_admin || ctx.admin_departments.contains(target_department)
}

/// Whether the user may reach the system settings screen (S-14) and the audit
/// log (S-15) — the 「管理者」 organization only (§2.1).
pub fn can_administer_system(ctx: &AuthContext) -> bool {
    ctx.is_system_admin
}

// --- Chat（§4） ------------------------------------------------------------

/// The user's authority over a chat space (§4.1).
///
/// Note that 参照権限 still allows speaking: it withholds the space's settings,
/// not the conversation. Someone who should not speak is simply not a member.
pub fn chat_space_level(ctx: &AuthContext, space: &ChatSpace) -> Option<PermissionLevel> {
    if ctx.is_system_admin {
        return Some(PermissionLevel::Edit);
    }
    effective_level(ctx, &space.members)
}

/// Whether the user may open the space and post in it (§4.1).
pub fn can_post_in_space(ctx: &AuthContext, space: &ChatSpace) -> bool {
    chat_space_level(ctx, space).is_some()
}

/// Whether the user may rename the space or change its membership (§4.1).
pub fn can_administer_space(ctx: &AuthContext, space: &ChatSpace) -> bool {
    chat_space_level(ctx, space) == Some(PermissionLevel::Edit)
}

/// Whether the user may edit or withdraw `message` (§4.2).
///
/// Only its author ever may — neither the space's edit permission nor the
/// 「管理者」 organization's privilege reaches another person's words.
pub fn can_modify_message(ctx: &AuthContext, message: &Message) -> bool {
    message.author == ctx.user && !message.revoked
}

// --- Webストレージ（§5） ---------------------------------------------------

/// The user's authority over a storage node (§5.1).
///
/// Permissions never inherit down the tree: each node is judged by its own
/// ACL. "Apply to descendants" copies entries at the time it is invoked, so a
/// decision never has to walk to the root.
pub fn storage_node_level(ctx: &AuthContext, node: &StorageNode) -> Option<PermissionLevel> {
    if ctx.is_system_admin {
        return Some(PermissionLevel::Edit);
    }
    if node.node_role == NodeRole::PersonalUser {
        return match &node.owner_user {
            Some(owner) if *owner == ctx.user => Some(PermissionLevel::Edit),
            _ => None,
        };
    }
    effective_level(ctx, &node.acl)
}

/// Whether the node appears in the storage listing: its role has to be
/// listable and the user needs 参照権限 or better (§5.4).
pub fn can_list_storage_node(ctx: &AuthContext, node: &StorageNode) -> bool {
    node.node_role.is_listable() && storage_node_level(ctx, node).is_some()
}

/// Whether the user may create inside, or upload into, `parent` (§5.2).
pub fn can_write_into_directory(ctx: &AuthContext, parent: &StorageNode) -> bool {
    parent.is_directory() && storage_node_level(ctx, parent) == Some(PermissionLevel::Edit)
}

/// Whether the user may rename, delete, re-ACL or edit `node` in place (§5.2).
pub fn can_modify_storage_node(ctx: &AuthContext, node: &StorageNode) -> bool {
    storage_node_level(ctx, node) == Some(PermissionLevel::Edit)
}

// --- Wiki（§6） ------------------------------------------------------------

/// What a user may do with a wiki page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WikiAccess {
    /// Not visible at all.
    None,
    /// May read it.
    View,
    /// May read and rewrite the body.
    Edit,
}

impl WikiAccess {
    /// Whether the page can be read.
    pub fn can_view(self) -> bool {
        self != Self::None
    }

    /// Whether the body can be rewritten.
    pub fn can_edit(self) -> bool {
        self == Self::Edit
    }
}

/// What the user may do with `page` (§6).
///
/// The 「管理者」 organization's privilege deliberately does not apply: a page
/// left private is visible to its author and delegated editors only.
pub fn wiki_access(ctx: &AuthContext, page: &WikiPage) -> WikiAccess {
    if page.author == ctx.user {
        return WikiAccess::Edit;
    }
    if effective_level(ctx, &page.editors).is_some() {
        return WikiAccess::Edit;
    }
    if page.status != WikiStatus::Published {
        return WikiAccess::None;
    }
    let published_to_reader = match page.publish_scope {
        Some(PublishScope::Organization) => ctx.belongs_to_organization(&page.organization),
        Some(PublishScope::Departments) => {
            page.publish_departments
                .iter()
                .any(|entry| match &entry.principal {
                    PrincipalRef::Department(department) => {
                        if page.include_descendant_departments {
                            ctx.belongs_at_or_below(department)
                        } else {
                            ctx.belongs_to_department(department)
                        }
                    }
                    // Publication is expressed in departments only; anything
                    // else in the list carries no effect.
                    _ => false,
                })
        }
        None => false,
    };
    if published_to_reader {
        WikiAccess::View
    } else {
        WikiAccess::None
    }
}

/// Whether the user may change the publication settings or delete the page —
/// the author alone (§6).
pub fn can_administer_wiki(ctx: &AuthContext, page: &WikiPage) -> bool {
    page.author == ctx.user
}

// --- メール（§7） ----------------------------------------------------------

/// Whether the user may reach a mail account (§7). Ownership is the only path;
/// no administrative authority applies.
pub fn can_access_mail_account(ctx: &AuthContext, account: &MailAccount) -> bool {
    account.user == ctx.user
}

// --- スケジュール（§8） ----------------------------------------------------

/// How much of an event the user may see (§8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventAccess {
    /// Not visible at all — a different organization.
    None,
    /// Only that the time is taken: 「予定あり」.
    BusyOnly,
    /// Title, time and place, but neither the note nor the participants.
    TitleOnly,
    /// Everything.
    Full,
}

/// How much of `event` the user may see (§8.1).
pub fn event_access(ctx: &AuthContext, event: &Event) -> EventAccess {
    if event.organizer == ctx.user {
        return EventAccess::Full;
    }
    if event
        .participants
        .iter()
        .any(|participant| matches_principal(ctx, participant))
    {
        return EventAccess::Full;
    }
    if !ctx.belongs_to_organization(&event.organization) {
        return EventAccess::None;
    }
    match event.visibility {
        EventVisibility::Title => EventAccess::TitleOnly,
        EventVisibility::Private => EventAccess::BusyOnly,
    }
}

/// Whether the user may edit or delete `event` — the organizer alone (§8.1).
pub fn can_modify_event(ctx: &AuthContext, event: &Event) -> bool {
    event.organizer == ctx.user
}

// --- Web会議（§9） ---------------------------------------------------------

/// On what footing the user reaches a meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingAccess {
    /// The host.
    Host,
    /// Invited directly, or through a department or organization. Invitations
    /// may cross organizations.
    Invited,
    /// Knows the URL but was not invited: waits for the host to admit them.
    Guest,
}

/// On what footing the user reaches `meeting` (§9).
pub fn meeting_access(ctx: &AuthContext, meeting: &Meeting) -> MeetingAccess {
    if meeting.host == ctx.user {
        return MeetingAccess::Host;
    }
    if meeting
        .invited
        .iter()
        .any(|invitee| matches_principal(ctx, invitee))
    {
        return MeetingAccess::Invited;
    }
    MeetingAccess::Guest
}

/// Whether the user may admit guests, remove participants or end the meeting —
/// the host alone (§9).
pub fn can_administer_meeting(ctx: &AuthContext, meeting: &Meeting) -> bool {
    meeting.host == ctx.user
}

// --- 課題（design/08_authz.md §13） ---------------------------------------

/// Whether this person may see and change the issue.
///
/// **Issuing and editing are not divided by role** (`design/08_authz.md` §13).
/// Tickets are passed between the people doing the work, and a state where
/// nothing can be corrected without the manager gets in the way of that.
#[must_use]
pub fn can_work_on_issue(ctx: &AuthContext, project: &Project) -> bool {
    can_view_project(ctx, project)
}

/// Whether this person may remove the issue.
///
/// Deletion *is* divided: **the one who wrote it, or the one who holds the
/// project**. Deciding that something should disappear is a different act from
/// correcting it.
#[must_use]
pub fn can_delete_issue(ctx: &AuthContext, project: &Project, issue: &Issue) -> bool {
    if !can_view_project(ctx, project) {
        return false;
    }
    let is_author = matches!(&issue.meta.created_by, ActorRef::User(author) if author == &ctx.user);
    is_author || can_manage_project(ctx, project)
}

// --- プロジェクト（design/08_authz.md §12） -------------------------------

/// Whether this person takes part in the project at all.
#[must_use]
pub fn can_view_project(ctx: &AuthContext, project: &Project) -> bool {
    project.role_of(&ctx.user).is_some()
}

/// Whether this person may change the project.
#[must_use]
pub fn can_manage_project(ctx: &AuthContext, project: &Project) -> bool {
    project.role_of(&ctx.user) == Some(ProjectRole::Manager)
}

/// Whether this person may see the monthly rate.
///
/// **Neither an administrative grant nor the 「管理者」 organization reaches
/// money** (`design/08_authz.md` §12). A disclosure switch that privileged
/// accounts could step around would not be a setting at all — the same
/// reasoning that keeps the privilege out of private wiki pages (§6).
///
/// Note what is *not* consulted here: `ctx.is_system_admin`, and any admin
/// grant. That omission is the rule.
#[must_use]
pub fn can_see_project_rate(ctx: &AuthContext, project: &Project) -> bool {
    match project.role_of(&ctx.user) {
        Some(ProjectRole::Manager) => true,
        Some(ProjectRole::Member) => project.disclose_rate,
        None => false,
    }
}

/// Whether this person may see the period. Same shape as the rate.
#[must_use]
pub fn can_see_project_period(ctx: &AuthContext, project: &Project) -> bool {
    match project.role_of(&ctx.user) {
        Some(ProjectRole::Manager) => true,
        Some(ProjectRole::Member) => project.disclose_period,
        None => false,
    }
}

// --- ワークフロー（§15） ---------------------------------------------------

/// Whether the user may define, edit or retire the request forms of an
/// organization (`design/08_authz.md` §15.2).
///
/// Unlike a request's *contents* — which the 「管理者」 organization is
/// deliberately kept out of, because a request carries leave reasons and
/// amounts that running the system does not require — a form carries no
/// personal matter at all. §15.2 places it with the other administrative
/// settings, so `is_system_admin` counts here.
#[must_use]
pub fn can_manage_request_forms(ctx: &AuthContext, organization: &OrganizationId) -> bool {
    ctx.is_system_admin || ctx.admin_organizations.contains(organization)
}

/// Whether the user may see the forms of an organization in order to apply
/// (§15.2): belonging to it is the whole requirement.
#[must_use]
pub fn can_use_request_forms(ctx: &AuthContext, organization: &OrganizationId) -> bool {
    ctx.belongs_to_organization(organization)
}

/// Whether the user may set up who stands in for `owner` while they are away
/// (§15.2).
///
/// **本人のみ.** No administrator, and not the 「管理者」 organization either:
/// handing your approval authority to somebody else is a decision only you can
/// make. An administrator who could arrange it could quietly route your
/// approvals to a person of their choosing.
#[must_use]
pub fn can_manage_delegation(ctx: &AuthContext, owner: &UserId) -> bool {
    ctx.user == *owner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ChatSpaceId, MessageId, StorageNodeId, WikiPageId};
    use crate::models::common::{ActorRef, Meta};
    use crate::models::project::ProjectMember;
    use crate::models::storage::NodeKind;
    use chrono::{DateTime, Utc};

    fn now() -> DateTime<Utc> {
        Utc::now()
    }

    fn meta() -> Meta {
        Meta::created(ActorRef::System, now())
    }

    fn entry(principal: PrincipalRef, level: PermissionLevel) -> PermissionEntry {
        PermissionEntry::direct(principal, level, UserId::generate(), now())
    }

    fn context() -> AuthContext {
        AuthContext::new(UserId::generate())
    }

    fn space(members: Vec<PermissionEntry>) -> ChatSpace {
        ChatSpace {
            id: ChatSpaceId::generate(),
            name: "営業連絡".into(),
            owner_organization: OrganizationId::generate(),
            members,
            attachment_dir: StorageNodeId::generate(),
            meta: meta(),
        }
    }

    fn node(role: NodeRole, acl: Vec<PermissionEntry>) -> StorageNode {
        StorageNode {
            id: StorageNodeId::generate(),
            kind: NodeKind::Directory,
            name: "資料".into(),
            parent: None,
            organization: None,
            node_role: role,
            owner_user: None,
            acl,
            size: None,
            content_type: None,
            editable_text: false,
            fs_path: "組織/資料".into(),
            content_hash: None,
            meta: meta(),
        }
    }

    fn wiki(author: UserId, status: WikiStatus) -> WikiPage {
        WikiPage {
            id: WikiPageId::generate(),
            organization: OrganizationId::generate(),
            author,
            title: "運用手順".into(),
            body: String::new(),
            status,
            publish_scope: None,
            publish_departments: Vec::new(),
            include_descendant_departments: true,
            editors: Vec::new(),
            body_updated_at: None,
            meta: meta(),
        }
    }

    #[test]
    fn the_strongest_matching_entry_wins() {
        let mut ctx = context();
        let department = DepartmentId::generate();
        ctx.departments.insert(department.clone());
        ctx.department_ancestors.insert(department.clone());

        let entries = vec![
            entry(PrincipalRef::User(ctx.user.clone()), PermissionLevel::View),
            entry(PrincipalRef::Department(department), PermissionLevel::Edit),
        ];
        assert_eq!(
            effective_level(&ctx, &entries),
            Some(PermissionLevel::Edit),
            "a weaker individual entry must not override a stronger department entry"
        );
    }

    #[test]
    fn an_entry_for_someone_else_grants_nothing() {
        let ctx = context();
        let entries = vec![entry(
            PrincipalRef::User(UserId::generate()),
            PermissionLevel::Edit,
        )];
        assert_eq!(effective_level(&ctx, &entries), None);
    }

    #[test]
    fn a_department_entry_does_not_reach_descendants() {
        let mut ctx = context();
        let parent = DepartmentId::generate();
        // The user sits below `parent`, not in it.
        ctx.department_ancestors.insert(parent.clone());

        let entries = vec![entry(
            PrincipalRef::Department(parent),
            PermissionLevel::Edit,
        )];
        assert_eq!(effective_level(&ctx, &entries), None);
    }

    #[test]
    fn the_system_admin_organization_edits_every_space_and_node() {
        let mut ctx = context();
        ctx.is_system_admin = true;

        assert_eq!(
            chat_space_level(&ctx, &space(Vec::new())),
            Some(PermissionLevel::Edit)
        );
        assert_eq!(
            storage_node_level(&ctx, &node(NodeRole::Normal, Vec::new())),
            Some(PermissionLevel::Edit)
        );
    }

    #[test]
    fn privilege_stops_at_other_peoples_messages() {
        let mut ctx = context();
        ctx.is_system_admin = true;

        let message = Message {
            id: MessageId::generate(),
            space: ChatSpaceId::generate(),
            author: UserId::generate(),
            body: "こんにちは".into(),
            parent: None,
            mentions: Vec::new(),
            attachments: Vec::new(),
            edited_at: None,
            revoked: false,
            sent_at: now(),
            meta: meta(),
        };
        assert!(!can_modify_message(&ctx, &message));
    }

    #[test]
    fn privilege_stops_at_a_private_wiki_page() {
        let mut ctx = context();
        ctx.is_system_admin = true;
        let page = wiki(UserId::generate(), WikiStatus::Private);
        assert_eq!(wiki_access(&ctx, &page), WikiAccess::None);
    }

    #[test]
    fn a_withdrawn_message_can_no_longer_be_edited_by_its_author() {
        let ctx = context();
        let message = Message {
            id: MessageId::generate(),
            space: ChatSpaceId::generate(),
            author: ctx.user.clone(),
            body: String::new(),
            parent: None,
            mentions: Vec::new(),
            attachments: Vec::new(),
            edited_at: None,
            revoked: true,
            sent_at: now(),
            meta: meta(),
        };
        assert!(!can_modify_message(&ctx, &message));
    }

    #[test]
    fn a_personal_area_is_reachable_only_by_its_owner() {
        let ctx = context();
        let mut own = node(NodeRole::PersonalUser, Vec::new());
        own.owner_user = Some(ctx.user.clone());
        assert_eq!(storage_node_level(&ctx, &own), Some(PermissionLevel::Edit));

        let mut other = node(NodeRole::PersonalUser, Vec::new());
        other.owner_user = Some(UserId::generate());
        // Even an ACL entry cannot open someone else's personal area.
        other.acl = vec![entry(
            PrincipalRef::User(ctx.user.clone()),
            PermissionLevel::Edit,
        )];
        assert_eq!(storage_node_level(&ctx, &other), None);
    }

    #[test]
    fn hidden_roles_stay_out_of_the_listing_even_with_permission() {
        let mut ctx = context();
        ctx.is_system_admin = true;
        assert!(!can_list_storage_node(
            &ctx,
            &node(NodeRole::ChatAttachment, Vec::new())
        ));
        assert!(!can_list_storage_node(
            &ctx,
            &node(NodeRole::PersonalRoot, Vec::new())
        ));
        assert!(can_list_storage_node(
            &ctx,
            &node(NodeRole::Normal, Vec::new())
        ));
    }

    #[test]
    fn publishing_to_a_department_reaches_below_it_only_when_asked() {
        let mut ctx = context();
        let parent = DepartmentId::generate();
        ctx.department_ancestors.insert(parent.clone());

        let mut page = wiki(UserId::generate(), WikiStatus::Published);
        page.publish_scope = Some(PublishScope::Departments);
        page.publish_departments = vec![entry(
            PrincipalRef::Department(parent),
            PermissionLevel::View,
        )];

        page.include_descendant_departments = true;
        assert_eq!(wiki_access(&ctx, &page), WikiAccess::View);

        page.include_descendant_departments = false;
        assert_eq!(wiki_access(&ctx, &page), WikiAccess::None);
    }

    #[test]
    fn an_organization_wide_page_stops_at_the_tenant_boundary() {
        let mut ctx = context();
        let mut page = wiki(UserId::generate(), WikiStatus::Published);
        page.publish_scope = Some(PublishScope::Organization);

        assert_eq!(wiki_access(&ctx, &page), WikiAccess::None);
        ctx.organizations.insert(page.organization.clone());
        assert_eq!(wiki_access(&ctx, &page), WikiAccess::View);
    }

    #[test]
    fn a_private_event_shows_only_the_busy_slot_to_colleagues() {
        let mut ctx = context();
        let organization = OrganizationId::generate();
        ctx.organizations.insert(organization.clone());

        let event = Event {
            id: crate::ids::EventId::generate(),
            organizer: UserId::generate(),
            organization,
            title: "面談".into(),
            period: crate::models::common::TimeRange {
                start_at: now(),
                end_at: now(),
                all_day: false,
            },
            location: None,
            note: None,
            visibility: EventVisibility::Private,
            recurrence: None,
            participants: Vec::new(),
            notify_by_mail: false,
            meeting: None,
            meta: meta(),
        };
        assert_eq!(event_access(&ctx, &event), EventAccess::BusyOnly);

        let mut public = event.clone();
        public.visibility = EventVisibility::Title;
        assert_eq!(event_access(&ctx, &public), EventAccess::TitleOnly);

        let mut invited = event;
        invited.participants = vec![PrincipalRef::User(ctx.user.clone())];
        assert_eq!(event_access(&ctx, &invited), EventAccess::Full);
    }

    #[test]
    fn the_organizer_always_sees_the_whole_event() {
        let mut ctx = context();
        let organization = OrganizationId::generate();
        ctx.organizations.insert(organization.clone());

        let mut event = sample_event(organization);
        event.organizer = ctx.user.clone();
        event.visibility = EventVisibility::Private;
        // 自分の予定は、非公開に設定していても自分には全部見える（07 §7.1）。
        assert_eq!(event_access(&ctx, &event), EventAccess::Full);
        assert!(can_modify_event(&ctx, &event));
    }

    #[test]
    fn another_organizations_event_is_out_of_reach() {
        // 予定はテナント境界を越えない（§8.1 の「それ以外」）。
        let ctx = context();
        let elsewhere = sample_event(OrganizationId::generate());
        assert_eq!(event_access(&ctx, &elsewhere), EventAccess::None);
    }

    #[test]
    fn the_administrator_organization_has_no_privilege_over_events() {
        // ストレージや Chat と違い、§8.1 に「管理者」組織の条項は無い。
        // 予定は個人の予定であって、管理の対象ではない。
        let mut ctx = context();
        ctx.is_system_admin = true;
        let elsewhere = sample_event(OrganizationId::generate());
        assert_eq!(event_access(&ctx, &elsewhere), EventAccess::None);

        let mut colleague = sample_event(OrganizationId::generate());
        colleague.visibility = EventVisibility::Private;
        ctx.organizations.insert(colleague.organization.clone());
        assert_eq!(event_access(&ctx, &colleague), EventAccess::BusyOnly);
        assert!(!can_modify_event(&ctx, &colleague));
    }

    /// An ordinary event of `organization`, held by somebody else.
    fn sample_event(organization: OrganizationId) -> Event {
        Event {
            id: crate::ids::EventId::generate(),
            organizer: UserId::generate(),
            organization,
            title: "定例会議".into(),
            period: crate::models::common::TimeRange {
                start_at: now(),
                end_at: now(),
                all_day: false,
            },
            location: None,
            note: None,
            visibility: EventVisibility::Title,
            recurrence: None,
            participants: Vec::new(),
            notify_by_mail: false,
            meeting: None,
            meta: meta(),
        }
    }

    #[test]
    fn administrative_reach_covers_a_user_without_a_department_via_the_organization() {
        let mut ctx = context();
        let organization = OrganizationId::generate();
        ctx.admin_organizations.insert(organization.clone());

        assert!(can_manage_user(&ctx, [(&organization, None)]));

        let other = OrganizationId::generate();
        assert!(!can_manage_user(&ctx, [(&other, None)]));
    }

    #[test]
    fn creating_a_department_under_a_parent_needs_reach_over_that_parent() {
        let mut ctx = context();
        let organization = OrganizationId::generate();
        let parent = DepartmentId::generate();
        ctx.admin_organizations.insert(organization.clone());

        assert!(
            can_create_department(&ctx, &organization, None),
            "reach anywhere in the organization allows creating at its top level"
        );
        assert!(!can_create_department(&ctx, &organization, Some(&parent)));

        ctx.admin_departments.insert(parent.clone());
        assert!(can_create_department(&ctx, &organization, Some(&parent)));
    }

    fn project(rate_open: bool, members: Vec<ProjectMember>) -> Project {
        Project {
            id: crate::ids::ProjectId::generate(),
            organization: OrganizationId::generate(),
            department: None,
            name: "基幹システム刷新".into(),
            monthly_rate: Some(1_200_000),
            starts_on: None,
            ends_on: None,
            disclose_rate: rate_open,
            disclose_period: false,
            members,
            meta: meta(),
        }
    }

    #[test]
    fn a_manager_sees_the_rate_whatever_the_switch_says() {
        let ctx = context();
        let held = project(
            false,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Manager,
            }],
        );
        assert!(can_see_project_rate(&ctx, &held));
        assert!(can_manage_project(&ctx, &held));
    }

    #[test]
    fn a_member_sees_the_rate_only_when_it_is_disclosed() {
        let ctx = context();
        let member = ProjectMember {
            user: ctx.user.clone(),
            role: ProjectRole::Member,
        };
        assert!(!can_see_project_rate(
            &ctx,
            &project(false, vec![member.clone()])
        ));
        assert!(can_see_project_rate(&ctx, &project(true, vec![member])));
    }

    #[test]
    fn a_member_cannot_manage_the_project() {
        let ctx = context();
        let joined = project(
            true,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Member,
            }],
        );
        assert!(can_view_project(&ctx, &joined));
        assert!(!can_manage_project(&ctx, &joined));
    }

    #[test]
    fn the_system_administrator_privilege_does_not_reach_money() {
        // ここが §12 の要。特権は金額に及ばない。
        let mut ctx = context();
        ctx.is_system_admin = true;
        let elsewhere = project(
            false,
            vec![ProjectMember {
                user: UserId::generate(),
                role: ProjectRole::Manager,
            }],
        );
        assert!(!can_see_project_rate(&ctx, &elsewhere));
        assert!(!can_see_project_period(&ctx, &elsewhere));
        assert!(!can_view_project(&ctx, &elsewhere));
        assert!(!can_manage_project(&ctx, &elsewhere));
    }

    #[test]
    fn an_administrative_grant_does_not_reach_money_either() {
        let mut ctx = context();
        // 部署への管理権限をいくら持っていても、参加していなければ見えない。
        ctx.admin_departments.insert(DepartmentId::generate());
        ctx.admin_organizations.insert(OrganizationId::generate());
        let elsewhere = project(
            true,
            vec![ProjectMember {
                user: UserId::generate(),
                role: ProjectRole::Manager,
            }],
        );
        assert!(!can_see_project_rate(&ctx, &elsewhere));
    }

    #[test]
    fn the_period_follows_its_own_switch() {
        let ctx = context();
        let mut held = project(
            true,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Member,
            }],
        );
        // 単価は公開、期間は非公開。別々に効く。
        assert!(can_see_project_rate(&ctx, &held));
        assert!(!can_see_project_period(&ctx, &held));
        held.disclose_period = true;
        assert!(can_see_project_period(&ctx, &held));
    }

    fn issue_by(author: &UserId) -> Issue {
        Issue {
            id: crate::ids::IssueId::generate(),
            project: crate::ids::ProjectId::generate(),
            title: "認証まわりの設計見直し".into(),
            body: String::new(),
            starts_on: None,
            due_on: None,
            finished_on: None,
            primary_assignee: author.clone(),
            assignees: Vec::new(),
            progress: 0,
            status: crate::models::issue::IssueStatus::Open,
            attachments: Vec::new(),
            meta: Meta::created(ActorRef::User(author.clone()), now()),
        }
    }

    #[test]
    fn a_plain_member_may_issue_and_edit() {
        let ctx = context();
        let joined = project(
            false,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Member,
            }],
        );
        // 発行と編集に役割の区別は無い（§13）。
        assert!(can_work_on_issue(&ctx, &joined));
    }

    #[test]
    fn someone_outside_the_project_may_do_nothing_with_its_issues() {
        let ctx = context();
        let elsewhere = project(
            true,
            vec![ProjectMember {
                user: UserId::generate(),
                role: ProjectRole::Manager,
            }],
        );
        assert!(!can_work_on_issue(&ctx, &elsewhere));
        assert!(!can_delete_issue(&ctx, &elsewhere, &issue_by(&ctx.user)));
    }

    #[test]
    fn the_author_may_delete_their_own_issue() {
        let ctx = context();
        let joined = project(
            false,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Member,
            }],
        );
        assert!(can_delete_issue(&ctx, &joined, &issue_by(&ctx.user)));
    }

    #[test]
    fn a_member_may_not_delete_somebody_elses_issue() {
        let ctx = context();
        let joined = project(
            false,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Member,
            }],
        );
        // 直すのは誰でもよいが、消すのは別の判断。
        let written_by_another = issue_by(&UserId::generate());
        assert!(can_work_on_issue(&ctx, &joined));
        assert!(!can_delete_issue(&ctx, &joined, &written_by_another));
    }

    #[test]
    fn the_manager_may_delete_anybodys_issue() {
        let ctx = context();
        let held = project(
            false,
            vec![ProjectMember {
                user: ctx.user.clone(),
                role: ProjectRole::Manager,
            }],
        );
        let written_by_another = issue_by(&UserId::generate());
        assert!(can_delete_issue(&ctx, &held, &written_by_another));
    }

    // --- ワークフロー（§15） -----------------------------------------

    #[test]
    fn a_form_is_managed_by_whoever_administers_the_organization() {
        let org = OrganizationId::generate();
        let mut ctx = context();
        assert!(!can_manage_request_forms(&ctx, &org));
        ctx.admin_organizations.insert(org.clone());
        assert!(can_manage_request_forms(&ctx, &org));
    }

    #[test]
    fn a_form_carries_no_personal_matter_so_the_admin_organization_reaches_it() {
        // 申請の内容には及ばないが、様式は §15.2 で別扱い。
        let mut ctx = context();
        ctx.is_system_admin = true;
        assert!(can_manage_request_forms(&ctx, &OrganizationId::generate()));
    }

    #[test]
    fn belonging_is_the_whole_requirement_for_seeing_the_forms() {
        let org = OrganizationId::generate();
        let mut ctx = context();
        assert!(!can_use_request_forms(&ctx, &org));
        ctx.organizations.insert(org.clone());
        assert!(can_use_request_forms(&ctx, &org));
    }

    #[test]
    fn nobody_but_the_person_themselves_arranges_their_delegation() {
        let owner = UserId::generate();
        let mut ctx = context();
        // 管理権限も「管理者」組織も及ばない。承認の権限を他人に渡す判断は
        // 本人のものであり、管理者が黙って自分の望む相手へ回せてはならない。
        ctx.is_system_admin = true;
        ctx.admin_organizations.insert(OrganizationId::generate());
        assert!(!can_manage_delegation(&ctx, &owner));

        let mine = AuthContext::new(owner.clone());
        assert!(can_manage_delegation(&mine, &owner));
    }
}
