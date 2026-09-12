//! The management screens: 組織・部署管理 (S-03) and ユーザ管理 (S-04).
//!
//! Both are reached from the 管理 (👥) entry, which only appears for someone
//! who holds administrative authority somewhere
//! (`design/screen_common.md` §1.1).

pub mod org;
pub mod user;

use leptos::prelude::*;

use crate::server_fns::auth::get_current_user;

/// 選択画面（S-05）を**画面の一番外側で1つだけ**描くための置き場所。
///
/// **`<Suspense>` の内側に選択画面を置いてはいけない。** 選択画面は自分で
/// 検索の資源を持つので、打鍵のたびに囲いが「まだ揃っていない」に戻り、
/// **囲いの中身がまるごと作り直される**。モーダルごと DOM から外れるため
/// 入力の焦点が `body` に落ち、そこで Backspace を押すとブラウザの「戻る」
/// が働いて別の画面へ飛ぶ——実機でそうなった（不具合報告 2026-09-12。
/// 同じ型の話が `design/HANDOFF.md` の確定事項 2026-08-27 にもある）。
///
/// 呼ぶ側は [`PickerSlot::ask`] で頼み、描くのはページの根に任せる。
#[derive(Clone, Copy)]
pub struct PickerSlot(pub RwSignal<Option<PickerAsk>>);

/// 誰を選ばせたいか。
#[derive(Clone)]
pub struct PickerAsk {
    pub title: String,
    pub kinds: Vec<crate::server_fns::views::PrincipalKind>,
    pub scope: crate::components::PickerScope,
    pub on_confirm: Callback<Vec<crate::components::Selection>>,
}

impl PickerSlot {
    /// 選択画面を開く。
    pub fn ask(self, ask: PickerAsk) {
        self.0.set(Some(ask));
    }

    /// 閉じる。
    pub fn close(self) {
        self.0.set(None);
    }
}

/// ページの根に置く選択画面。**`<Suspense>` の外**で呼ぶこと。
#[component]
pub fn PickerOutlet(picker: PickerSlot) -> impl IntoView {
    view! {
        {move || {
            picker
                .0
                .get()
                .map(|ask| {
                    view! {
                        <crate::components::MemberPicker
                            title=ask.title
                            kinds=ask.kinds
                            scope=ask.scope
                            on_cancel=Callback::new(move |()| picker.close())
                            on_confirm=Callback::new(move |picked| {
                                picker.close();
                                ask.on_confirm.run(picked);
                            })
                        />
                    }
                })
        }}
    }
}

/// Which branches of the S-03 tree are open.
///
/// Provided at the application root rather than by the screen, so the shape a
/// person left the tree in is still there when they come back
/// (`design/screen_org.md` E-03-02).
#[derive(Clone, Copy)]
pub struct ExpandedNodes(pub RwSignal<Vec<String>>);

impl ExpandedNodes {
    /// Whether a node is open. Nodes start open: at ten organizations the
    /// whole tree is comfortably readable (`design/05_non_functional.md` §1).
    pub fn is_open(self, id: &str) -> bool {
        !self.0.with(|closed| closed.iter().any(|held| held == id))
    }

    /// Open a closed node, or close an open one.
    pub fn toggle(self, id: &str) {
        self.0.update(|closed| {
            if let Some(at) = closed.iter().position(|held| held == id) {
                closed.remove(at);
            } else {
                closed.push(id.to_string());
            }
        });
    }
}

/// Make the tree's open/closed state available to the screens.
pub fn provide_expanded_nodes() {
    provide_context(ExpandedNodes(RwSignal::new(Vec::new())));
}

/// The tree state, from either management screen.
pub fn use_expanded_nodes() -> ExpandedNodes {
    expect_context::<ExpandedNodes>()
}

/// The links under the 管理 (👥) entry (`design/screen_common.md` §1.1).
///
/// The audit log is only offered to the 「管理者」 organization
/// (`design/screen_audit.md` §7). Hiding it is a courtesy — the screen and the
/// export route both refuse on their own — but an entry that always leads to a
/// refusal is worse than no entry.
#[component]
pub fn AdminTabs(
    /// Which screen is showing: `"org"`, `"users"` or `"audit"`.
    #[prop(into)]
    current: String,
) -> impl IntoView {
    let current = StoredValue::new(current);
    let is = move |name: &str| current.get_value() == name;
    let viewer = Resource::new(|| (), |()| async move { get_current_user().await });
    view! {
        <nav
            class="list-filter"
            style="display: flex; gap: var(--space-xs)"
            aria-label="管理メニュー"
        >
            <a
                class="btn btn-text"
                class:btn-secondary=move || is("org")
                href="/admin"
                aria-current=move || if is("org") { "page" } else { "false" }
            >
                "組織・部署"
            </a>
            <a
                class="btn btn-text"
                class:btn-secondary=move || is("users")
                href="/admin/users"
                aria-current=move || if is("users") { "page" } else { "false" }
            >
                "ユーザ"
            </a>
            <Transition fallback=|| ()>
                {move || viewer.get().map(|__loaded| {
                    let allowed = matches!(__loaded, Ok(Some(user)) if user.is_system_admin);
                    allowed
                        .then(|| {
                            view! {
                                <a
                                    class="btn btn-text"
                                    class:btn-secondary=move || is("audit")
                                    href="/admin/audit"
                                    aria-current=move || {
                                        if is("audit") { "page" } else { "false" }
                                    }
                                >
                                    "監査ログ"
                                </a>
                            }
                        })
                })}
            </Transition>
        </nav>
    }
}

/// The message a server function carried, without the transport wrapping.
pub fn readable(error: &ServerFnError) -> String {
    match error {
        ServerFnError::ServerError(message) => message.clone(),
        other => other.to_string(),
    }
}
