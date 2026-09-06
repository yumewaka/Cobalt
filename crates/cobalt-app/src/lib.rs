//! `cobalt-app` — the Leptos application: the shell of
//! `design/screen_common.md`, the screens, and the server-function boundary.
//!
//! It compiles twice: as the SSR library linked into `cobalt-server`, and as
//! the WASM bundle the browser hydrates with.

// The shell and the management screens nest deeply enough that resolving
// their view futures exceeds rustc's default query-depth limit (128).
#![recursion_limit = "512"]

pub mod components;
pub mod pages;
pub mod server_fns;
pub mod shell;

#[cfg(feature = "ssr")]
pub mod attendance_service;
#[cfg(feature = "ssr")]
pub mod backup_service;
#[cfg(feature = "ssr")]
pub mod mail_service;
#[cfg(feature = "ssr")]
pub mod meeting_service;
#[cfg(feature = "ssr")]
pub mod notification_service;
#[cfg(feature = "ssr")]
pub mod overtime_service;
#[cfg(feature = "ssr")]
pub mod recording_service;
#[cfg(feature = "ssr")]
pub mod request_service;
#[cfg(feature = "ssr")]
pub mod schedule_service;
#[cfg(feature = "ssr")]
pub mod settings_service;
#[cfg(feature = "ssr")]
pub mod state;
#[cfg(feature = "ssr")]
pub mod storage_service;

use leptos::prelude::*;
use leptos_meta::{provide_meta_context, HashedStylesheet, MetaTags, Title};
use leptos_router::components::{ParentRoute, Route, Router, Routes};
use leptos_router::path;
use leptos_router::SsrMode;

use crate::components::provide_toasts;
use crate::pages::admin::org::OrgAdminPage;
use crate::pages::admin::provide_expanded_nodes;
use crate::pages::admin::user::UserAdminPage;
use crate::pages::attendance::AttendanceScreen;
use crate::pages::audit::AuditPage;
use crate::pages::chat::{provide_chat_state, ChatPage};
use crate::pages::home::HomePage;
use crate::pages::issue::IssueScreen;
use crate::pages::login::LoginPage;
use crate::pages::mail::{provide_mail_state, MailAccountsPage, MailPage};
use crate::pages::meeting::MeetingScreen;
use crate::pages::notifications::{NotificationPanel, NotificationSettingsView};
use crate::pages::placeholder::NotFoundPage;
use crate::pages::project::ProjectScreen;
use crate::pages::request::RequestScreen;
use crate::pages::schedule::{provide_schedule_state, SchedulePage};
use crate::pages::settings::SettingsPage;
use crate::pages::storage::{provide_storage_state, StoragePage};
use crate::pages::wiki::{provide_wiki_state, WikiScreen};
use crate::shell::AuthenticatedShell;

/// The document the server sends and the browser hydrates.
pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="ja">
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1" />
                <AutoReload options=options.clone() />
                // 綴りの経路も名前にハッシュを含む（`Cargo.toml` の
                // `hash-files`）。決め打ちで `/pkg/cobalt.css` と書くと、
                // ハッシュを入れた瞬間に 404 になり**画面から装飾が全部落ちる**。
                // 対応表を見る側に任せる。
                <HashedStylesheet options=options.clone() id="leptos" />
                <HydrationScripts options />
                <MetaTags />
            </head>
            <body>
                <App />
            </body>
        </html>
    }
}

/// The routes of `design/screen_common.md` §6.
#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    provide_toasts();
    // Held at the root so the tree keeps its shape across screen changes
    // (`design/screen_org.md` E-03-02).
    provide_expanded_nodes();
    provide_storage_state();
    provide_chat_state();
    provide_mail_state();
    provide_schedule_state();
    provide_wiki_state();

    view! {
        <Title text="cobalt" />

        <Router>
            <Routes fallback=NotFoundPage>
                // S-01 sits outside the shell: no switcher, no header.
                <Route path=path!("/login") view=LoginPage ssr=SsrMode::Async />

                // 画面ごとに**揃えてから一度に**描く。既定の「先に骨組みを
                // 送り、後から script で埋める」方式は、`<Suspense>` が入れ子に
                // なっている画面（Chat・Webストレージ）で、埋まる前の骨組みに
                // 対してブラウザが組み立てを始めてしまい、画面ごと動かなく
                // なる。詳細は `design/HANDOFF.md` の確定事項（2026-08-27）。
                <ParentRoute path=path!("") view=AuthenticatedShell ssr=SsrMode::Async>
                    // The index carries the slash: with an empty segment the
                    // generated route list has no entry for `/`, and the
                    // request falls through to the static-file fallback.
                    <Route path=path!("/") view=HomePage />
                    <Route path=path!("/chat") view=ChatPage />
                    <Route path=path!("/storage") view=StoragePage />
                    <Route path=path!("/mail") view=MailPage />
                    <Route path=path!("/schedule") view=SchedulePage />
                    <Route path=path!("/meeting") view=MeetingScreen />
                    <Route path=path!("/wiki") view=WikiScreen />
                    <Route path=path!("/projects") view=ProjectScreen />
                    <Route path=path!("/issues") view=IssueScreen />
                    <Route path=path!("/attendance") view=AttendanceScreen />
                    <Route path=path!("/requests") view=RequestScreen />
                    <Route path=path!("/admin") view=OrgAdminPage />
                    <Route path=path!("/admin/users") view=UserAdminPage />
                    // S-15。管理アイコン配下に置く（`screen_audit.md` 冒頭）。
                    <Route path=path!("/admin/audit") view=AuditPage />
                    <Route
                        path=path!("/account")
                        view=|| {
                            view! {
                                // S-13 のうち、S-13-4（F-13）と S-13-3（F-09）が
                                // 入っている。S-13-1・S-13-2・S-13-5 は各機能が足す。
                                <main class="pane-main">
                                    <h1 class="pane-title">"個人設定"</h1>
                                    <NotificationSettingsView />
                                    <MailAccountsPage />
                                </main>
                            }
                        }
                    />
                    <Route path=path!("/settings") view=SettingsPage />
                    // S-12 の全画面表示（C-12-06）。パネルと同じ部品を使う。
                    <Route
                        path=path!("/notifications")
                        view=|| {
                            let revision = RwSignal::new(0_u32);
                            view! {
                                <main class="pane-main">
                                    <NotificationPanel full=true revision=revision />
                                </main>
                            }
                        }
                    />
                </ParentRoute>
            </Routes>
        </Router>
    }
}

/// Entry point of the WASM bundle, called by the generated hydration script.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook();
    leptos::mount::hydrate_body(App);
}

/// Route a panic in the browser to the console instead of losing it silently.
#[cfg(feature = "hydrate")]
fn console_error_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("{info}").into());
    }));
}

/// Register the server functions explicitly.
///
/// On Windows MSVC the `inventory`-based automatic registration does not run,
/// so every callable is listed here. A function missing from this list answers
/// 404 at runtime rather than failing the build.
#[cfg(feature = "ssr")]
pub fn register_server_functions() {
    use server_fns::{auth, home};

    server_fn::axum::register_explicit::<auth::GetCurrentUser>();
    server_fn::axum::register_explicit::<auth::GetLoginScreenInfo>();
    server_fn::axum::register_explicit::<auth::LocalLogin>();
    server_fn::axum::register_explicit::<auth::ChangeOwnPassword>();
    server_fn::axum::register_explicit::<auth::Logout>();

    server_fn::axum::register_explicit::<home::GetHomeGreeting>();
    server_fn::axum::register_explicit::<home::GetTodaySchedule>();
    server_fn::axum::register_explicit::<home::GetUnreadSummary>();
    server_fn::axum::register_explicit::<home::GetRecentNotifications>();

    use server_fns::{org, users};

    server_fn::axum::register_explicit::<org::GetOrgTree>();
    server_fn::axum::register_explicit::<org::GetOrganizationDetail>();
    server_fn::axum::register_explicit::<org::GetDepartmentDetail>();
    server_fn::axum::register_explicit::<org::ListManagedOrganizations>();
    server_fn::axum::register_explicit::<org::ListDepartmentOptions>();
    server_fn::axum::register_explicit::<org::CreateOrganization>();
    server_fn::axum::register_explicit::<org::UpdateOrganization>();
    server_fn::axum::register_explicit::<org::SetOrganizationDisabled>();
    server_fn::axum::register_explicit::<org::CreateDepartment>();
    server_fn::axum::register_explicit::<org::UpdateDepartment>();
    server_fn::axum::register_explicit::<org::SetDepartmentDisabled>();
    server_fn::axum::register_explicit::<org::AddDepartmentGrant>();
    server_fn::axum::register_explicit::<org::RemoveGrant>();

    server_fn::axum::register_explicit::<users::ListUsers>();
    server_fn::axum::register_explicit::<users::GetUserDetail>();
    server_fn::axum::register_explicit::<users::RegisterUser>();
    server_fn::axum::register_explicit::<users::UpdateUser>();
    server_fn::axum::register_explicit::<users::SetUserDisabled>();
    server_fn::axum::register_explicit::<users::ReissuePassword>();
    server_fn::axum::register_explicit::<users::AddAffiliation>();
    server_fn::axum::register_explicit::<users::RemoveAffiliation>();
    server_fn::axum::register_explicit::<users::AddUserGrant>();
    server_fn::axum::register_explicit::<org::AttachDepartment>();

    use server_fns::search;

    server_fn::axum::register_explicit::<search::SearchMembers>();
    server_fn::axum::register_explicit::<search::GetUserProfile>();

    use server_fns::storage;

    server_fn::axum::register_explicit::<storage::GetStorageRoots>();
    server_fn::axum::register_explicit::<storage::GetStorageBranch>();
    server_fn::axum::register_explicit::<storage::GetDirectory>();
    server_fn::axum::register_explicit::<storage::CreateStorageDirectory>();
    server_fn::axum::register_explicit::<storage::RenameStorageNode>();
    server_fn::axum::register_explicit::<storage::DeleteStorageNodes>();
    server_fn::axum::register_explicit::<storage::GetStorageAcl>();
    server_fn::axum::register_explicit::<storage::SetStorageAcl>();
    server_fn::axum::register_explicit::<storage::CountStorageDescendants>();
    server_fn::axum::register_explicit::<storage::ReadTextFile>();
    server_fn::axum::register_explicit::<storage::SaveTextFile>();

    use server_fns::chat;

    server_fn::axum::register_explicit::<chat::GetChatSpaces>();
    server_fn::axum::register_explicit::<chat::CreateChatSpace>();
    server_fn::axum::register_explicit::<chat::GetConversation>();
    server_fn::axum::register_explicit::<chat::PostChatMessage>();
    server_fn::axum::register_explicit::<chat::EditChatMessage>();
    server_fn::axum::register_explicit::<chat::RevokeChatMessage>();
    server_fn::axum::register_explicit::<chat::ToggleChatReaction>();
    server_fn::axum::register_explicit::<chat::MarkSpaceRead>();
    server_fn::axum::register_explicit::<chat::GetThread>();
    server_fn::axum::register_explicit::<chat::SearchInSpace>();
    server_fn::axum::register_explicit::<chat::GetSpaceSettings>();
    server_fn::axum::register_explicit::<chat::SaveSpaceSettings>();
    server_fn::axum::register_explicit::<chat::DeleteChatSpace>();
    server_fn::axum::register_explicit::<chat::GetMentionCandidates>();

    use server_fns::mail;

    server_fn::axum::register_explicit::<mail::GetMailAccounts>();
    server_fn::axum::register_explicit::<mail::GetMailboxes>();
    server_fn::axum::register_explicit::<mail::GetMailList>();
    server_fn::axum::register_explicit::<mail::ReadMail>();
    server_fn::axum::register_explicit::<mail::SyncMailAccount>();
    server_fn::axum::register_explicit::<mail::BuildReply>();
    server_fn::axum::register_explicit::<mail::SendMail>();
    server_fn::axum::register_explicit::<mail::SaveMailDraft>();
    server_fn::axum::register_explicit::<mail::DeleteMail>();
    server_fn::axum::register_explicit::<mail::GetMailAccountForm>();
    server_fn::axum::register_explicit::<mail::SaveMailAccount>();
    server_fn::axum::register_explicit::<mail::DeleteMailAccount>();
    server_fn::axum::register_explicit::<mail::TestMailConnection>();
    server_fn::axum::register_explicit::<mail::SuggestRecipients>();

    use server_fns::schedule;

    server_fn::axum::register_explicit::<schedule::GetCalendar>();
    server_fn::axum::register_explicit::<schedule::GetEventDetail>();
    server_fn::axum::register_explicit::<schedule::CreateEvent>();
    server_fn::axum::register_explicit::<schedule::UpdateEvent>();
    server_fn::axum::register_explicit::<schedule::DeleteEvent>();
    server_fn::axum::register_explicit::<schedule::MoveEvent>();
    server_fn::axum::register_explicit::<schedule::CompareAvailability>();

    use server_fns::notifications;

    server_fn::axum::register_explicit::<notifications::GetNotifications>();
    server_fn::axum::register_explicit::<notifications::GetUnreadCount>();
    server_fn::axum::register_explicit::<notifications::MarkNotificationRead>();
    server_fn::axum::register_explicit::<notifications::MarkAllNotificationsRead>();
    server_fn::axum::register_explicit::<notifications::GetNotificationSettings>();
    server_fn::axum::register_explicit::<notifications::SaveNotificationSettings>();

    use server_fns::backup;

    server_fn::axum::register_explicit::<backup::GetBackupSettings>();
    server_fn::axum::register_explicit::<backup::SaveBackupSettings>();
    server_fn::axum::register_explicit::<backup::RunBackupNow>();
    server_fn::axum::register_explicit::<backup::DeleteBackupGeneration>();
    server_fn::axum::register_explicit::<backup::RestoreBackup>();

    use server_fns::audit;

    server_fn::axum::register_explicit::<audit::SearchAuditLogs>();

    use server_fns::wiki;

    server_fn::axum::register_explicit::<wiki::GetWikiPages>();
    server_fn::axum::register_explicit::<wiki::GetWikiPage>();
    server_fn::axum::register_explicit::<wiki::CreateWikiPage>();
    server_fn::axum::register_explicit::<wiki::SaveWikiBody>();
    server_fn::axum::register_explicit::<wiki::GetWikiPublication>();
    server_fn::axum::register_explicit::<wiki::SaveWikiPublication>();
    server_fn::axum::register_explicit::<wiki::DeleteWikiPage>();

    use server_fns::settings;

    server_fn::axum::register_explicit::<settings::GetSettings>();
    server_fn::axum::register_explicit::<settings::SaveStorageSettings>();
    server_fn::axum::register_explicit::<settings::SaveAuthSettings>();
    server_fn::axum::register_explicit::<settings::SaveDeliverySettings>();
    server_fn::axum::register_explicit::<settings::SaveMeetingSettings>();
    server_fn::axum::register_explicit::<settings::TestSmtpSettings>();
    server_fn::axum::register_explicit::<settings::TestSsoSettings>();
    server_fn::axum::register_explicit::<settings::TestMediaServer>();
}
