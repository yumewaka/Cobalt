//! 委任の設定（S-19-5）.
//!
//! **本人のみ** (`design/08_authz.md` §15.2). None of the server functions this
//! screen calls takes a 「誰の」 argument — the caller's own identity is the
//! only one they will act on. Handing your approval authority to somebody else
//! is a decision an administrator must not be able to make for you.
//!
//! A delegate is added to who *may* decide; the turn is still the owner's, and
//! a decision the delegate makes is recorded as 「B が A に代わって」.

use leptos::prelude::*;

use crate::components::{MemberPicker, PickerScope, Selection, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::requests::{delete_delegation, my_delegations, save_delegation};

/// S-19-5.
#[component]
pub fn Delegations() -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let revision = RwSignal::new(0_u32);
    let editing = RwSignal::new(None::<String>);
    let delegate_id = RwSignal::new(String::new());
    let delegate_name = RwSignal::new(String::new());
    let valid_from = RwSignal::new(String::new());
    let valid_to = RwSignal::new(String::new());
    let picking = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let held = Resource::new(
        move || revision.get(),
        move |_| async move { my_delegations().await },
    );

    let clear = move || {
        editing.set(None);
        delegate_id.set(String::new());
        delegate_name.set(String::new());
        valid_from.set(String::new());
        valid_to.set(String::new());
        error.set(None);
    };

    let save = move |_| {
        if delegate_id.get_untracked().is_empty() {
            error.set(Some("代理人を選んでください".into()));
            return;
        }
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match save_delegation(
                editing.get_untracked().unwrap_or_default(),
                delegate_id.get_untracked(),
                valid_from.get_untracked(),
                valid_to.get_untracked(),
            )
            .await
            {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    clear();
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let withdraw = move |id: String| {
        leptos::task::spawn_local(async move {
            match delete_delegation(id).await {
                Ok(()) => {
                    toasts.success("委任を取り消しました");
                    revision.update(|value| *value += 1);
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header"><h2>"委任の設定"</h2></header>
            <p class="muted">
                "不在のあいだ、自分の番の申請を代わりに決められる人を指定します。\
                 番そのものは自分のもののままで、代理人が決めた記録には両方の名前が残ります。"
            </p>

            <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                {move || held.get().map(|loaded| match loaded {
                    Err(failure) => view! {
                        <p class="alert alert-error">{readable(&failure)}</p>
                    }.into_any(),
                    Ok(all) if all.is_empty() => view! {
                        <p class="muted">"委任はありません"</p>
                    }.into_any(),
                    Ok(all) => view! {
                        <ul class="plain-list">
                            {all.into_iter().map(|one| {
                                let id = one.delegation_id.clone();
                                let editing_id = one.delegation_id.clone();
                                let who = one.delegate_id.clone();
                                let name = one.delegate.clone();
                                let from = one.valid_from.clone();
                                let to = one.valid_to.clone();
                                view! {
                                    <li class:selected=one.in_force>
                                        {one.delegate.clone()}
                                        <span class="muted">
                                            "　" {one.valid_from.clone()}
                                            " 〜 " {one.valid_to.clone()}
                                            {one.in_force.then_some("　（有効）")}
                                        </span>
                                        <button
                                            class="btn btn-secondary btn-small"
                                            on:click=move |_| {
                                                editing.set(Some(editing_id.clone()));
                                                delegate_id.set(who.clone());
                                                delegate_name.set(name.clone());
                                                valid_from.set(from.clone());
                                                valid_to.set(to.clone());
                                                error.set(None);
                                            }
                                        >"変更"</button>
                                        <button
                                            class="btn btn-danger btn-small"
                                            on:click=move |_| withdraw(id.clone())
                                        >"取り消す"</button>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                    }.into_any(),
                })}
            </Suspense>

            <h3 class="section-heading">
                {move || if editing.get().is_some() { "委任の変更" } else { "委任の追加" }}
            </h3>

            <div class="field">
                <label class="field-label">"代理人"</label>
                <span>
                    {move || {
                        let picked = delegate_name.get();
                        if picked.is_empty() { "未選択".to_string() } else { picked }
                    }}
                </span>
                <button
                    class="btn btn-secondary btn-small"
                    on:click=move |_| picking.set(true)
                >"選ぶ"</button>
            </div>

            <div class="field">
                <label class="field-label" for="d-from">"開始"</label>
                <input
                    id="d-from"
                    class="input input-narrow"
                    type="date"
                    prop:value=move || valid_from.get()
                    on:input=move |event| valid_from.set(event_target_value(&event))
                />
                " 〜 "
                <input
                    class="input input-narrow"
                    type="date"
                    prop:value=move || valid_to.get()
                    on:input=move |event| valid_to.set(event_target_value(&event))
                />
            </div>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=save>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
                <Show when=move || editing.get().is_some()>
                    <button class="btn btn-secondary" on:click=move |_| clear()>"やめる"</button>
                </Show>
            </div>

            <Show when=move || picking.get()>
                <MemberPicker
                    title="代理人を選ぶ"
                    kinds=vec![cobalt_core::models::common::PrincipalKind::User]
                    multiple=false
                    // 越境しない。代理人は同じ組織の人に限る（08_authz §15.2）。
                    scope=PickerScope::Own { allow_cross: false }
                    on_confirm=Callback::new(move |picked: Vec<Selection>| {
                        picking.set(false);
                        if let Some(one) = picked.into_iter().next() {
                            delegate_id.set(one.id);
                            delegate_name.set(one.name);
                        }
                    })
                    on_cancel=Callback::new(move |()| picking.set(false))
                />
            </Show>
        </section>
    }
}
