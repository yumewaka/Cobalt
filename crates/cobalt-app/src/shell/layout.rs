//! The frame every signed-in screen sits in
//! (`design/screen_common.md` §1.1).

use cobalt_core::models::auth::CurrentUser;
use leptos::prelude::*;
use leptos_router::components::{Outlet, Redirect, A};
use leptos_router::hooks::use_location;

use crate::components::{
    MemberPicker, PickerScope, Selection, ToastStack, Toasts, UserProfileCard,
};
use crate::pages::notifications::{NotificationBell, NotificationPanel};
use crate::server_fns::auth::{get_current_user, Logout};
use crate::server_fns::views::PrincipalKind;
use crate::shell::nav::{FEATURES, PRIMARY_FEATURES};

/// The signed-in user, kept in context so no screen has to fetch it again.
#[derive(Clone, Copy)]
pub struct CurrentUserContext(pub Resource<Result<Option<CurrentUser>, ServerFnError>>);

/// The signed-in user, from anywhere below the shell.
pub fn use_current_user() -> Resource<Result<Option<CurrentUser>, ServerFnError>> {
    expect_context::<CurrentUserContext>().0
}

/// The shell: feature switcher, header, the screen itself, and the toasts.
///
/// It doubles as the authentication gate. An anonymous caller is sent to S-01,
/// and so is someone still holding a temporary password — until that is
/// replaced, no other screen may be reached
/// (`design/screen_login.md` E-01-14).
#[component]
pub fn AuthenticatedShell() -> impl IntoView {
    let user = Resource::new(|| (), |()| get_current_user());
    provide_context(CurrentUserContext(user));

    // 誰であるか。まだ分からない間は `None` で、枠はそのまま空で立つ。
    //
    // **`Memo` ではなく `Signal::derive`。** `Memo` は自分の中で計算するので、
    // `<Suspense>` の中から読んでも**読み取り自体は囲いの外**で起き、ブラウザは
    // 頁と一緒に届いた値を見ない。`Signal::derive` は閉包を持つだけで、読んだ
    // その場で呼ぶ（`design/HANDOFF.md` の確定事項 2026-08-29）。
    let signed_in = Signal::derive(move || user.get().and_then(|held| held.ok().flatten()));
    // 表示設定（S-13-5）を文書の根に載せる。サーバは誰か分からないまま枠を
    // 描くので、属性はブラウザ側で付く（E-13-17：再読み込みなしで切り替わる）。
    Effect::new(move |_| {
        if let Some(current) = signed_in.get() {
            crate::pages::account::display::apply_display(
                current.theme.as_key(),
                current.density.as_key(),
            );
        }
    });
    // 通せない相手か（未ログイン、あるいは仮パスワードのまま）。
    let turn_away = Signal::derive(move || match user.get() {
        Some(Ok(Some(current))) => current.must_change_password,
        Some(Ok(None)) | Some(Err(_)) => true,
        // まだ答えが来ていない間は待つ。
        None => false,
    });

    view! {
        // **囲うのは読み取りだけで、画面ではない。**
        //
        // `<Suspense>` は2つのことを同時にやる。ひとつは、ブラウザ側の
        // 読み取りに「頁と一緒に届いた値」を見せること——これが無いと資源は
        // 「まだ無い」を返し、サーバが描いた実体と食い違って、そこで水和が
        // 止まる（枠がリンクを1本も描かなかった）。もうひとつは、**内側の
        // 資源が揃うたびに中身を作り直すこと**——直下に素で置いても閉包の
        // 中である。
        //
        // 後者は避けたい。作り直された部品は資源を作り直して新しい通し番号を
        // 取り、1度しか組み立てないブラウザとずれる（実測：`<Outlet/>` ごと
        // 囲ったところ、Webストレージの資源が10回作られた）。
        //
        // よって囲いは**読み取りの周りだけ**に置き、資源を持つ部品はその外へ
        // 出す。詳細は `design/HANDOFF.md` の確定事項（2026-08-27）。
        <Suspense fallback=|| ()>
            {move || turn_away.get().then(|| view! { <GoTo path="/login" /> })}
        </Suspense>
        <ShellFrame user=signed_in />
    }
}

/// Send the visitor to `path`.
///
/// Server-side this must be a real 302 — a browser with no script, or one that
/// has not hydrated yet, would otherwise sit on a page it may not see. The
/// router's own redirect covers the navigation once the bundle is live.
#[component]
pub fn GoTo(#[prop(into)] path: String) -> impl IntoView {
    #[cfg(feature = "ssr")]
    leptos_axum::redirect(&path);
    view! { <Redirect path=path /> }
}

/// The frame around the session.
///
/// Built once, whether or not the session has been resolved yet — see
/// `AuthenticatedShell` for why it must not be rebuilt.
#[component]
fn ShellFrame(user: Signal<Option<CurrentUser>>) -> impl IntoView {
    let has_admin_scope = move || user.get().is_some_and(|current| current.has_admin_scope);
    let is_system_admin = move || user.get().is_some_and(|current| current.is_system_admin);

    view! {
        <div class="shell">
            <nav class="nav-bar" aria-label="機能切替">
                // 誰であるかを読むので囲う。中に資源を持つ部品は無い
                // （`NavEntry` はリンク1本）ので、作り直されても害が無い。
                <Suspense fallback=|| ()>
                    // **子はひとつ、読み取りもひとつ。** 同じ囲いの中に、
                    // 同じ資源を読む子を2つ置いていたところ、その囲いだけが
                    // 4〜5割の確率で解決しなくなり、応答が終わらなかった
                    //（実測 2026-08-29：断片5つのうちこれだけが届かない）。
                    // 返らない要求は接続を握るので、数回で画面が動かなくなる。
                    {move || {
                        let (scope, system) = (has_admin_scope(), is_system_admin());
                        let entry = |feature: &crate::shell::nav::Feature| {
                            view! { <NavEntry feature=*feature /> }
                        };
                        view! {
                            {FEATURES
                                .iter()
                                .take(7)
                                .filter(|feature| feature.is_visible_to(scope, system))
                                .map(entry)
                                .collect_view()}
                            <div class="nav-spacer"></div>
                            {FEATURES
                                .iter()
                                .skip(7)
                                .filter(|feature| feature.is_visible_to(scope, system))
                                .map(entry)
                                .collect_view()}
                        }
                    }}
                </Suspense>
            </nav>
            <div class="shell-main">
                <Header user=user />
                // The screen fills the pane area itself: some have a list in
                // pane 2 (S-03, S-04), some use the full width (S-02).
                <div class="panes">
                    <Outlet />
                </div>
            </div>
            // スマホでの機能切替。縦のアイコン列は `@media` で隠れる。
            // **`.shell` の直下に置く**——`position: fixed` で最下段に貼るので
            // 入れ子の深さは効かないが、ペインの中に入れると画面ごとに
            // 描き分ける羽目になる。
            <MobileNav />
            <ToastStack />
        </div>
    }
}
/// スマホでの機能切替（下部タブ）。
///
/// **主要4つは `Audience::Everyone` なので、誰であるかを読まずに描ける。**
/// 読むと `<Suspense>` がもう1つ要り、この枠では「同じ資源を読む囲いを
/// 増やすと解決しなくなる」ことが実測で出ている（`ShellFrame` の注記）。
/// 権限で出し入れするものは「その他」の引き出しに寄せ、そちらは開いたときだけ
/// 描くので作り直されても害が無い。
#[component]
fn MobileNav() -> impl IntoView {
    let drawer = RwSignal::new(false);
    view! {
        <nav class="mobile-nav" aria-label="機能切替">
            {PRIMARY_FEATURES
                .iter()
                .map(|feature| view! { <MobileNavEntry feature=*feature /> })
                .collect_view()}
            <button
                class="mobile-nav-item"
                aria-label="その他の機能"
                aria-expanded=move || if drawer.get() { "true" } else { "false" }
                on:click=move |_| drawer.update(|open| *open = !*open)
            >
                <span class="mobile-nav-icon" aria-hidden="true">"⋯"</span>
                <span class="mobile-nav-label">"その他"</span>
            </button>
        </nav>

        <Show when=move || drawer.get()>
            <div
                class="nav-drawer-overlay"
                role="presentation"
                on:click=move |_| drawer.set(false)
            >
                <div
                    class="nav-drawer"
                    role="dialog"
                    aria-modal="true"
                    aria-label="その他の機能"
                    on:click=|event| event.stop_propagation()
                >
                    <MobileDrawerEntries on_pick=Callback::new(move |()| drawer.set(false)) />
                </div>
            </div>
        </Show>
    }
}

/// 引き出しの中身。**権限で出し入れするので、ここだけが誰であるかを読む。**
#[component]
fn MobileDrawerEntries(on_pick: Callback<()>) -> impl IntoView {
    let user = expect_context::<CurrentUserContext>().0;
    view! {
        <Suspense fallback=|| view! { <p class="muted">"読み込み中"</p> }>
            {move || {
                let current = user.get().and_then(|held| held.ok().flatten());
                let scope = current.as_ref().is_some_and(|c| c.has_admin_scope);
                let system = current.as_ref().is_some_and(|c| c.is_system_admin);
                FEATURES
                    .iter()
                    .filter(|feature| feature.is_visible_to(scope, system))
                    .map(|feature| {
                        view! {
                            <MobileDrawerEntry feature=*feature on_pick=on_pick />
                        }
                    })
                    .collect_view()
            }}
        </Suspense>
    }
}

/// 下部タブの1つ。**アイコンだけでなく文字も出す**——親指で選ぶので、
/// 絵柄だけでは取り違える。
#[component]
fn MobileNavEntry(feature: crate::shell::nav::Feature) -> impl IntoView {
    let location = use_location();
    let is_current = move || feature.is_current(&location.pathname.get());
    view! {
        <A
            href=feature.path
            attr:class=move || {
                if is_current() { "mobile-nav-item mobile-nav-item-active" } else { "mobile-nav-item" }
            }
            attr:aria-label=feature.label
            attr:aria-current=move || if is_current() { "page" } else { "false" }
        >
            <span class="mobile-nav-icon" aria-hidden="true">{feature.icon}</span>
            <span class="mobile-nav-label">{feature.label}</span>
        </A>
    }
}

/// 引き出しの1行。
#[component]
fn MobileDrawerEntry(feature: crate::shell::nav::Feature, on_pick: Callback<()>) -> impl IntoView {
    let location = use_location();
    let is_current = move || feature.is_current(&location.pathname.get());
    view! {
        <A
            href=feature.path
            attr:class=move || {
                if is_current() { "nav-drawer-item nav-drawer-item-active" } else { "nav-drawer-item" }
            }
            attr:aria-current=move || if is_current() { "page" } else { "false" }
            on:click=move |_| on_pick.run(())
        >
            <span aria-hidden="true">{feature.icon}</span>
            <span>{feature.label}</span>
        </A>
    }
}

/// One icon in the feature switcher.
#[component]
fn NavEntry(feature: crate::shell::nav::Feature) -> impl IntoView {
    let location = use_location();
    let is_current = move || feature.is_current(&location.pathname.get());
    view! {
        <A
            href=feature.path
            attr:class=move || {
                if is_current() { "nav-item nav-item-active" } else { "nav-item" }
            }
            attr:title=feature.label
            attr:aria-label=feature.label
            attr:aria-current=move || if is_current() { "page" } else { "false" }
        >
            <span aria-hidden="true">{feature.icon}</span>
        </A>
    }
}

/// Breadcrumb,全体検索, 通知ベル and the account menu
/// (`design/screen_common.md` C-00-02 … C-00-05).
#[component]
fn Header(user: Signal<Option<CurrentUser>>) -> impl IntoView {
    let location = use_location();
    let menu_open = RwSignal::new(false);
    let logout = ServerAction::<Logout>::new();
    let toasts = expect_context::<Toasts>();
    let search_open = RwSignal::new(false);
    let profile_of = RwSignal::new(Option::<String>::None);
    let bell_open = RwSignal::new(false);
    // 既読やクリックのたびに増やして、バッジと一覧を引き直させる。
    let bell_revision = RwSignal::new(0_u32);

    // `Ctrl` + `K` opens the search from anywhere (`design/10_standard_ui.md`
    // §4). The listener sits on the document so no screen has to forward it.
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::JsCast;
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |event: web_sys::KeyboardEvent| {
                if event.ctrl_key() && crate::components::key_of(&event).eq_ignore_ascii_case("k") {
                    event.prevent_default();
                    search_open.set(true);
                }
            },
        );
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            let _ = document
                .add_event_listener_with_callback("keydown", handler.as_ref().unchecked_ref());
        }
        // The listener lives as long as the page does.
        handler.forget();
    }

    // After signing out the shell must not linger: reload so the gate above
    // re-runs and lands on S-01.
    Effect::new(move |_| {
        if logout.value().get().is_some() {
            #[cfg(feature = "hydrate")]
            if let Some(window) = web_sys::window() {
                let _ = window.location().set_href("/login");
            }
        }
    });

    let breadcrumb = move || {
        let path = location.pathname.get();
        FEATURES
            .iter()
            .find(|feature| feature.is_current(&path))
            .map(|feature| feature.label.to_string())
            .unwrap_or_default()
    };

    let display_name = move || {
        user.get()
            .map(|current| current.display_name.clone())
            .unwrap_or_default()
    };
    let has_admin_scope = move || user.get().is_some_and(|current| current.has_admin_scope);
    let affiliation = move || {
        user.get()
            .and_then(|current| current.organizations.first().map(|held| held.name.clone()))
            .unwrap_or_default()
    };

    view! {
        <header class="header">
            <div class="breadcrumb">{breadcrumb}</div>
            <div class="header-actions">
                <button
                    class="btn btn-icon"
                    title="全体検索 (Ctrl+K)"
                    aria-label="全体検索"
                    on:click=move |_| search_open.set(true)
                >
                    <span aria-hidden="true">"🔍"</span>
                </button>
                <div class="bell-wrap">
                    <NotificationBell open=bell_open revision=bell_revision />
                    // パネルは重ねて出す。開いている間だけ描く（E-12-01）。
                    <Show when=move || bell_open.get()>
                        <div class="bell-panel">
                            <NotificationPanel
                                revision=bell_revision
                                on_open=Callback::new(move |()| bell_open.set(false))
                            />
                        </div>
                    </Show>
                </div>
                <div class="account-menu">
                    <button
                        class="account-button"
                        aria-haspopup="menu"
                        aria-expanded=move || menu_open.get().to_string()
                        on:click=move |_| menu_open.update(|open| *open = !*open)
                    >
                        <Suspense fallback=|| ()>
                            <span>{display_name}</span>
                        </Suspense>
                        <span aria-hidden="true">"▾"</span>
                    </button>
                    <Show when=move || menu_open.get()>
                        <div class="dropdown" role="menu">
                            <div class="dropdown-item" role="presentation">
                                // 同上——子はひとつ、読み取りもひとつ。
                                <Suspense fallback=|| ()>
                                    {move || {
                                        let (name, org) = (display_name(), affiliation());
                                        view! {
                                            <div>{name}</div>
                                            <div class="caption">{org}</div>
                                        }
                                    }}
                                </Suspense>
                            </div>
                            <div class="dropdown-divider"></div>
                            <a class="dropdown-item" role="menuitem" href="/account">
                                "個人設定"
                            </a>
                            <ActionForm action=logout>
                                <button class="dropdown-item" role="menuitem" type="submit">
                                    "ログアウト"
                                </button>
                            </ActionForm>
                        </div>
                    </Show>
                </div>
            </div>
        </header>

        // 全体検索（S-05）。単一選択で、選んだ相手に応じて行き先が変わる
        // （E-05-13）。
        <Show when=move || search_open.get()>
            <MemberPicker
                title="全体検索"
                kinds=vec![
                    PrincipalKind::User,
                    PrincipalKind::Department,
                    PrincipalKind::Organization,
                ]
                multiple=false
                scope=PickerScope::Own { allow_cross: false }
                on_cancel=Callback::new(move |()| search_open.set(false))
                on_confirm=Callback::new(move |picked: Vec<Selection>| {
                    search_open.set(false);
                    let Some(selection) = picked.into_iter().next() else {
                        return;
                    };
                    match selection.kind {
                        PrincipalKind::User => profile_of.set(Some(selection.id)),
                        // 部署・組織は、管理権限があれば S-03 の該当ノードへ。
                        // 権限が無ければ管理の導線自体が無いので、そのことを伝える。
                        _ if has_admin_scope() => navigate_to("/admin"),
                        _ => toasts.push(
                            crate::components::ToastKind::Info,
                            cobalt_core::messages::OPERATION_FORBIDDEN,
                        ),
                    }
                })
            />
        </Show>

        <UserProfileCard user_id=profile_of />
    }
}

/// Move the browser to `path`.
fn navigate_to(path: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = path;
}
