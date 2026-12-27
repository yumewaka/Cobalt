//! プロフィール（S-13-1）.
//!
//! Mostly a reading: who the system thinks one is, with the identifiers other
//! people need (US-11) a click away. Only the particulars the person owns —
//! name, title, mail address, 付加情報 — can be edited here. Affiliations and
//! grants are shown with a note that someone with authority changes them.

use leptos::prelude::*;

use crate::components::{copy_to_clipboard, ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::account::{get_own_profile, update_own_profile};
use crate::server_fns::views::{GrantRow, UserDetail};
use crate::shell::use_current_user;

/// S-13-1.
#[component]
pub fn ProfileView() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let editing = RwSignal::new(false);
    let profile = Resource::new(
        move || revision.get(),
        |_| async move { get_own_profile().await },
    );

    view! {
        <section class="settings-section">
            <header class="main-header">
                <h2>"プロフィール"</h2>
                <Show when=move || !editing.get()>
                    <button
                        class="btn btn-secondary"
                        style="margin-left: auto"
                        on:click=move |_| editing.set(true)
                    >
                        "編集"
                    </button>
                </Show>
            </header>
            <Suspense fallback=|| view! { <ListSkeleton rows=8 /> }>
                {move || profile.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => {
                            if editing.get() {
                                view! {
                                    <ProfileForm
                                        detail=loaded
                                        revision=revision
                                        editing=editing
                                    />
                                }
                                    .into_any()
                            } else {
                                view! { <ProfileReading detail=loaded /> }.into_any()
                            }
                        }
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// The read-only layout of §1 (C-13-02〜C-13-05).
#[component]
fn ProfileReading(detail: UserDetail) -> impl IntoView {
    let no_grants = detail.grants.is_empty() && detail.inherited_grants.is_empty();
    // 行の閉包が値を持ち越すので、借りずに渡す。
    let affiliations = detail.affiliations.clone();

    view! {
        <dl class="profile-facts">
            <dt>"ユーザID"</dt>
            <dd>
                <span class="mono">{detail.id.clone()}</span>
                <CopyButton value=detail.id.clone() what="ユーザID" />
            </dd>
            <dt>"姓 / 名"</dt>
            <dd>{detail.family_name.clone()} " / " {detail.given_name.clone()}</dd>
            <dt>"肩書"</dt>
            <dd>{detail.title.clone().unwrap_or_else(|| "-".to_string())}</dd>
            <dt>"メール"</dt>
            <dd>{detail.email.clone()}</dd>
            <dt>"付加情報"</dt>
            <dd>{detail.extra_info.clone().unwrap_or_else(|| "-".to_string())}</dd>
        </dl>

        <h3 class="section-heading">"所属"</h3>
        <ul class="plain-list">
            {affiliations
                .into_iter()
                .map(|affiliation| {
                    let department = affiliation
                        .department_id
                        .clone()
                        .zip(affiliation.department_path.clone());
                    let is_primary = affiliation.is_primary;
                    view! {
                        <li class="list-row">
                            <span aria-hidden="true">"🏢"</span>
                            <span style="flex: 1">
                                {affiliation.organization_name.clone()}
                                <Show when=move || is_primary>
                                    <span class="caption">" （主たる所属）"</span>
                                </Show>
                            </span>
                            <span class="caption mono">{affiliation.organization_id.clone()}</span>
                            <CopyButton value=affiliation.organization_id.clone() what="組織ID" />
                        </li>
                        {department
                            .map(|(id, path)| {
                                view! {
                                    <li class="list-row" style="padding-left: var(--space-xl)">
                                        <span aria-hidden="true">"📁"</span>
                                        <span style="flex: 1">{path}</span>
                                        <span class="caption mono">{id.clone()}</span>
                                        <CopyButton value=id what="部署ID" />
                                    </li>
                                }
                            })}
                    }
                })
                .collect_view()}
        </ul>

        <h3 class="section-heading">"自分が持つ管理権限"</h3>
        {if no_grants {
            // E-13-16。
            view! { <p class="muted">"管理権限はありません"</p> }.into_any()
        } else {
            view! {
                <ul class="plain-list">
                    {detail.grants.iter().map(|grant| grant_line(grant, None)).collect_view()}
                    {detail
                        .inherited_grants
                        .iter()
                        .map(|grant| grant_line(grant, Some("所属部署から継承")))
                        .collect_view()}
                </ul>
            }
                .into_any()
        }}
        <p class="caption muted">
            "所属と管理権限は本人では変更できません。変更は管理者に依頼してください。"
        </p>
    }
}

/// One grant, as S-04 draws it (C-13-05).
fn grant_line(grant: &GrantRow, note: Option<&'static str>) -> impl IntoView {
    let scope = if grant.include_descendants {
        "（配下含む）"
    } else {
        ""
    };
    view! {
        <li class="list-row">
            <span aria-hidden="true">"📁"</span>
            <span style="flex: 1">{format!("{}{scope}", grant.target_department_path)}</span>
            {note.map(|note| view! { <span class="caption">{note}</span> })}
        </li>
    }
}

/// E-13-03: put an identifier on the clipboard and say so.
#[component]
fn CopyButton(value: String, what: &'static str) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    view! {
        <button
            class="btn btn-text"
            title=format!("{what}をコピー")
            on:click=move |_| {
                copy_to_clipboard(&value);
                toasts.success("IDをコピーしました");
            }
        >
            "コピー"
        </button>
    }
}

/// E-13-01 / E-13-02: the editable particulars.
#[component]
fn ProfileForm(
    detail: UserDetail,
    revision: RwSignal<u32>,
    editing: RwSignal<bool>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let current_user = use_current_user();
    let family_name = RwSignal::new(detail.family_name.clone());
    let given_name = RwSignal::new(detail.given_name.clone());
    let title = RwSignal::new(detail.title.clone().unwrap_or_default());
    let email = RwSignal::new(detail.email.clone());
    let extra_info = RwSignal::new(detail.extra_info.clone().unwrap_or_default());
    let error = RwSignal::new(Option::<String>::None);
    let saving = RwSignal::new(false);

    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // 空の姓名は送らずに止める（§5）。長さと形式はサーバが見る。
        if family_name.get_untracked().trim().is_empty() {
            error.set(Some("姓は1〜50文字で入力してください".to_string()));
            return;
        }
        if given_name.get_untracked().trim().is_empty() {
            error.set(Some("名は1〜50文字で入力してください".to_string()));
            return;
        }
        error.set(None);
        saving.set(true);
        leptos::task::spawn_local(async move {
            let result = update_own_profile(
                family_name.get_untracked(),
                given_name.get_untracked(),
                title.get_untracked(),
                email.get_untracked(),
                extra_info.get_untracked(),
            )
            .await;
            saving.set(false);
            match result {
                Ok(()) => {
                    toasts.success("プロフィールを更新しました");
                    editing.set(false);
                    revision.update(|value| *value += 1);
                    // ヘッダーの表示名も変わる。
                    current_user.refetch();
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    view! {
        <form on:submit=save>
            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>
            <div class="field">
                <label class="field-label field-required" for="profile-family-name">"姓"</label>
                <input
                    id="profile-family-name"
                    class="input"
                    prop:value=move || family_name.get()
                    disabled=move || saving.get()
                    on:input=move |event| family_name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label field-required" for="profile-given-name">"名"</label>
                <input
                    id="profile-given-name"
                    class="input"
                    prop:value=move || given_name.get()
                    disabled=move || saving.get()
                    on:input=move |event| given_name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="profile-title">"肩書"</label>
                <input
                    id="profile-title"
                    class="input"
                    prop:value=move || title.get()
                    disabled=move || saving.get()
                    on:input=move |event| title.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label field-required" for="profile-email">"メールアドレス"</label>
                <input
                    id="profile-email"
                    class="input"
                    type="email"
                    autocomplete="off"
                    prop:value=move || email.get()
                    disabled=move || saving.get()
                    on:input=move |event| email.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="profile-extra">"付加情報"</label>
                <input
                    id="profile-extra"
                    class="input"
                    prop:value=move || extra_info.get()
                    disabled=move || saving.get()
                    on:input=move |event| extra_info.set(event_target_value(&event))
                />
            </div>
            <div class="modal-actions">
                <button
                    class="btn btn-secondary"
                    type="button"
                    disabled=move || saving.get()
                    on:click=move |_| editing.set(false)
                >
                    "キャンセル"
                </button>
                <button class="btn btn-primary" type="submit" disabled=move || saving.get()>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </div>
        </form>
    }
}
