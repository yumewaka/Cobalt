//! 通知設定（S-13-4）.
//!
//! The in-app column is drawn as a fixed ✓ rather than a disabled checkbox:
//! a checkbox that cannot be unticked invites the attempt. The wireframe says
//! 「✓ = 常に有効（変更できません）」 and that is what it looks like.

use leptos::prelude::*;

use crate::components::push_client;
use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::notifications::{
    get_notification_settings, register_push_subscription, save_notification_settings,
    unregister_push_subscription,
};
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
    let push_count = RwSignal::new(loaded.push_subscriptions);
    let public_key = StoredValue::new(loaded.push_public_key.clone());
    let push_busy = RwSignal::new(false);
    // この端末の状態（"subscribed" など）。描画後にブラウザへ聞く。
    let here = RwSignal::new(String::new());
    Effect::new(move |_| {
        leptos::task::spawn_local(async move {
            let _ = here.try_set(push_client::status_here().await);
        });
    });
    let subscribe_here = move |_| {
        if public_key.get_value().is_empty() {
            toasts.error("プッシュ配信の鍵がまだありません。サーバの起動時に作られます");
            return;
        }
        push_busy.set(true);
        leptos::task::spawn_local(async move {
            match push_client::subscribe_here(&public_key.get_value()).await {
                Ok(subscribed) => {
                    match register_push_subscription(
                        subscribed.endpoint,
                        subscribed.p256dh,
                        subscribed.auth,
                        subscribed.label,
                    )
                    .await
                    {
                        Ok(count) => {
                            toasts.success("この端末をプッシュ通知に登録しました");
                            let _ = push_count.try_set(count);
                            let _ = here.try_set("subscribed".to_string());
                        }
                        Err(failure) => toasts.error(readable(&failure)),
                    }
                }
                Err(message) => toasts.error(message),
            }
            let _ = push_busy.try_set(false);
        });
    };
    let unsubscribe_here = move |_| {
        push_busy.set(true);
        leptos::task::spawn_local(async move {
            match push_client::unsubscribe_here().await {
                Ok(endpoint) if !endpoint.is_empty() => {
                    match unregister_push_subscription(endpoint).await {
                        Ok(count) => {
                            toasts.success("この端末の登録を解除しました");
                            let _ = push_count.try_set(count);
                            let _ = here.try_set("granted".to_string());
                        }
                        Err(failure) => toasts.error(readable(&failure)),
                    }
                }
                Ok(_) => {
                    let _ = here.try_set("default".to_string());
                }
                Err(message) => toasts.error(message),
            }
            let _ = push_busy.try_set(false);
        });
    };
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

        <h3 class="section-heading">"ブラウザプッシュ"</h3>
        <p class="caption muted">
            {move || {
                let count = push_count.get();
                if count == 0 {
                    "プッシュ通知に登録された端末はありません".to_string()
                } else {
                    format!("プッシュ通知に登録された端末：{count}")
                }
            }}
        </p>
        // ブラウザの許可が取り消されていればそう言う（§4.3）。
        <Show when=move || here.get() == "denied">
            <p class="alert alert-error">
                "このブラウザでは通知が拒否されています。ブラウザの設定で許可してから登録してください"
            </p>
        </Show>
        <Show when=move || here.get() == "unsupported">
            <p class="caption muted">"このブラウザはプッシュ通知に対応していません"</p>
        </Show>
        <div class="dialog-actions" style="justify-content: flex-start">
            <Show when=move || matches!(here.get().as_str(), "default" | "granted")>
                <button
                    class="btn btn-secondary btn-small"
                    prop:disabled=move || push_busy.get()
                    on:click=subscribe_here
                >
                    {move || if push_busy.get() { "登録中…" } else { "この端末で受け取る" }}
                </button>
            </Show>
            <Show when=move || here.get() == "subscribed">
                <span class="caption">"この端末は登録済みです　"</span>
                <button
                    class="btn btn-text btn-small"
                    prop:disabled=move || push_busy.get()
                    on:click=unsubscribe_here
                >
                    "この端末の登録を解除"
                </button>
            </Show>
        </div>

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
