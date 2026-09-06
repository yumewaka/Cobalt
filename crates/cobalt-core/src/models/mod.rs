//! The 27 record types of `design/07_data_model.md`, grouped by the feature
//! they belong to.
//!
//! These are the shapes the database stores and the UI renders; how they are
//! interpreted lives in [`crate::authz`] and in the runtime rules of
//! `design/09_runtime_spec.md`.

pub mod attendance;
pub mod auth;
pub mod chat;
pub mod common;
pub mod issue;
pub mod mail;
pub mod meeting;
pub mod notification;
pub mod org;
pub mod project;
pub mod request;
pub mod schedule;
pub mod storage;
pub mod system;
pub mod wiki;

pub use attendance::{Attendance, AttendanceStatus, Balance, WorkDetail, WorkKind};
pub use auth::{AuthMethod, CurrentUser, LocalCredential, OrganizationSummary, Session, SsoLink};
pub use chat::{ChatSpace, Message, Reaction, ReadMark};
pub use common::{
    ActorRef, AttachmentRef, ClockTime, EncryptedSecret, MailEncryption, MailProtocol,
    MailServerConfig, Meta, PermissionEntry, PermissionLevel, PrincipalKind, PrincipalRef,
    RecurrenceEnd, RecurrenceFrequency, RecurrenceRule, TimeRange, Weekday,
};
pub use issue::{Issue, IssueStatus};
pub use mail::{MailAccount, MailFolder, MailFolderRole, MailHeader};
pub use meeting::{
    Meeting, MeetingParticipation, MeetingStatus, ParticipantRole, ParticipantState,
};
pub use notification::{
    DeliveryChannel, Density, Notification, NotificationCategory, NotificationPreference,
    NotificationRule, NotificationSource, PushSubscription, Theme, WeekStart,
};
pub use org::{AdminGrant, Affiliation, Department, Organization, User, WorkingHours};
pub use project::{Project, ProjectMember, ProjectRole};
pub use request::{
    ApprovalStep, FieldType, FormField, FormKind, Request, RequestForm, RequestStatus, StepDecision,
};
pub use schedule::{Event, EventException, EventOverride, EventVisibility, ExceptionKind};
pub use storage::{NodeKind, NodeRole, StorageNode};
pub use system::{
    AuditCategory, AuditLog, AuditResult, AuditRetentionDays, BackupGeneration, BackupStatus,
    BackupTarget, BackupTrigger, PasswordRequirements, SsoMatchKey, SystemSetting, TurnEndpoint,
};
pub use wiki::{PublishScope, WikiPage, WikiStatus};
