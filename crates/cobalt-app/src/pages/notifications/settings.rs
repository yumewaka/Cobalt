//! 通知設定（S-13-4）.
//!
//! The in-app column is drawn as a fixed ✓ rather than a disabled checkbox:
//! a checkbox that cannot be unticked invites the attempt. The wireframe says
//! 「✓ = 常に有効（変更できません）」 and that is what it looks like.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::notifications::{get_notification_settings, save_notification_settings};
use crate::server_fns::views::NotificationRuleRow;

/// S-13-4, shown inside 個人設定.
#[component]
pub fn NotificationSettingsView() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let settings = Resource::new(
        move || revision.get(),
        |_| async move { get_notification_settings().await },
    );

    view! {
        <section class="settings-section">
            <header class="main-header">
                <h2>"通知設定"</h2>
            </header>
            <Suspense fallback=|| view! { <ListSkeleton rows=8 /> }>
                {move || settings.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => view! { <Table loaded=loaded revision=revision /> }.into_any(),
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// The table of C-13-12 plus the quiet hours of C-13-13.
#[component]
fn Table(
    loaded: crate::server_fns::views::NotificationSettingsView,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    // 行ごとの状態を持つ。保存は行の集合をまとめて送る。
    let rows: Vec<(NotificationRuleRow, RwSignal<bool>, RwSignal<bool>)> = loaded
        .rows
        .iter()
        .map(|row| {
            (
                row.clone(),
                RwSignal::new(row.mail),
                RwSignal::new(row.push),
            )
        })
        .collect();
    let held = StoredValue::new(rows.clone());

    let quiet = RwSignal::new(loaded.quiet_hours_enabled);
    let from = RwSignal::new(if loaded.quiet_from.is_empty() {
        "18:00".to_string()
    } else {
        loaded.quiet_from.clone()
    });
    let to = RwSignal::new(if loaded.quiet_to.is_empty() {
        "09:00".to_string()
    } else {
        loaded.quiet_to.clone()
    });

    let smtp_configured = loaded.smtp_configured;
    let push_count = loaded.push_subscriptions;
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let store = move |_| {
        saving.set(true);
        error.set(None);
        // `<category>:<mail>:<push>` をカンマで並べる。行が2つの category に
        // またがるときは、同じ設定を両方へ書く。
        let wire = held
            .get_value()
            .iter()
            .flat_map(|(row, mail, push)| {
                let (mail, push) = (mail.get_untracked(), push.get_untracked());
                row.categories
                    .split(',')
                    .map(move |category| {
                        format!("{category}:{}:{}", u8::from(mail), u8::from(push))
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join(",");

        leptos::task::spawn_local(async move {
            let outcome = save_notification_settings(
                wire,
                quiet.get_untracked(),
                from.get_untracked(),
                to.get_untracked(),
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    view! {
        <Show when=move || !smtp_configured>
            <p class="alert alert-warning">
                "メール送信が設定されていないため、メール通知は届きません"
            </p>
        </Show>

        <table class="notification-settings">
            <thead>
                <tr>
                    <th scope="col">"種類"</th>
                    <th scope="col">"アプリ内"</th>
                    <th scope="col">"メール"</th>
                    <th scope="col">"プッシュ"</th>
                </tr>
            </thead>
            <tbody>
                {rows
                    .into_iter()
                    .map(|(row, mail, push)| {
                        view! {
                            <tr>
                                <th scope="row">{row.label.clone()}</th>
                                <td class="always-on" title="常に有効（変更できません）">"✓"</td>
                                // **囲みのラベルで押す的を作る。** 印だけを
                                // 置くと的が 24px しかなく、指では狙えない。
                                // 中の文字は広い画面では隠す（見出しの行が
                                // 同じことを言っているため）。読み上げは
                                // `aria-label` が受け持つので `aria-hidden`。
                                <td>
                                    <label class="cell-check">
                                        <input
                                            type="checkbox"
                                            aria-label=format!("{} のメール通知", row.label)
                                            prop:checked=move || mail.get()
                                            on:change=move |event| {
                                                mail.set(event_target_checked(&event))
                                            }
                                        />
                                        <span class="cell-check-label" aria-hidden="true">
                                            "メール"
                                        </span>
                                    </label>
                                </td>
                                <td>
                                    <label class="cell-check">
                                        <input
                                            type="checkbox"
                                            aria-label=format!("{} のプッシュ通知", row.label)
                                            prop:checked=move || push.get()
                                            on:change=move |event| {
                                                push.set(event_target_checked(&event))
                                            }
                                        />
                                        <span class="cell-check-label" aria-hidden="true">
                                            "プッシュ"
                                        </span>
                                    </label>
                                </td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
        <p class="caption muted">"✓ = 常に有効（変更できません）"</p>

        <div class="field">
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || quiet.get()
                    on:change=move |event| quiet.set(event_target_checked(&event))
                />
                " 通知しない時間帯を設定する"
            </label>
            <div class="field-row">
                <input
                    class="input input-narrow"
                    type="time"
                    aria-label="通知しない時間帯の開始"
                    prop:disabled=move || !quiet.get()
                    prop:value=move || from.get()
                    on:input=move |event| from.set(event_target_value(&event))
                />
                "〜"
                <input
                    class="input input-narrow"
                    type="time"
                    aria-label="通知しない時間帯の終了"
                    prop:disabled=move || !quiet.get()
                    prop:value=move || to.get()
                    on:input=move |event| to.set(event_target_value(&event))
                />
            </div>
            <p class="caption muted">
                "この時間帯はメールとプッシュを送りません。通知センターには残ります。"
            </p>
        </div>

        <p class="caption muted">
            {if push_count == 0 {
                "この端末はプッシュ通知に登録されていません".to_string()
            } else {
                format!("プッシュ通知に登録された端末：{push_count}")
            }}
        </p>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error">{move || error.get()}</p>
        </Show>
        <div class="dialog-actions">
            <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=store>
                {move || if saving.get() { "保存中…" } else { "保存" }}
            </button>
        </div>
    }
}
