//! 日の詳細（S-18-2）.
//!
//! The difference between the hours and the account is shown as **a number of
//! minutes in a named direction** — 「30分足りません」 — because 「一致しません」
//! leaves the person nothing to correct. The wording comes from the server so
//! that every screen says it the same way.

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::pages::attendance::duration;
use crate::server_fns::attendance::{get_attendance_month, list_work_targets, save_attendance_day};
use crate::server_fns::views::WorkDetailInput;

/// S-18-2.
#[component]
pub fn DayForm(work_date: String, on_saved: Callback<()>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let day = StoredValue::new(work_date.clone());
    let started = RwSignal::new(String::new());
    let ended = RwSignal::new(String::new());
    let lines = RwSignal::new(Vec::<WorkDetailInput>::new());
    let balance = RwSignal::new(String::new());
    let can_settle = RwSignal::new(false);
    let on_leave = RwSignal::new(false);
    let fixed = RwSignal::new(false);
    let worked = RwSignal::new(0_u32);
    let accounted = RwSignal::new(0_u32);
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let targets = Resource::new(|| (), |()| async move { list_work_targets().await });

    // その日の内容を読み込む。月をまとめて取り、その中から選ぶ。
    let loaded = Resource::new(
        move || day.get_value(),
        move |wanted| async move {
            let parts: Vec<&str> = wanted.split('-').collect();
            let year = parts.first().and_then(|v| v.parse().ok()).unwrap_or(2026);
            let month = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
            get_attendance_month(String::new(), year, month).await
        },
    );
    Effect::new(move |_| {
        let Some(Ok(view)) = loaded.get() else {
            return;
        };
        let wanted = day.get_value();
        let Some(entry) = view
            .days
            .into_iter()
            .find(|entry| entry.work_date == wanted)
        else {
            // まだ書かれていない日。空のまま始める。
            started.set(String::new());
            ended.set(String::new());
            lines.set(Vec::new());
            balance.set(String::new());
            can_settle.set(false);
            on_leave.set(false);
            fixed.set(false);
            worked.set(0);
            accounted.set(0);
            return;
        };
        started.set(entry.started_at);
        ended.set(entry.ended_at);
        lines.set(entry.details);
        balance.set(entry.balance_message);
        can_settle.set(entry.can_settle);
        on_leave.set(entry.on_leave);
        fixed.set(entry.fixed);
        worked.set(entry.worked_minutes);
        accounted.set(entry.accounted_minutes);
    });

    let submit = move |settle: bool| {
        saving.set(true);
        error.set(None);
        let payload = serde_json::to_string(&lines.get_untracked()).unwrap_or_else(|_| "[]".into());
        leptos::task::spawn_local(async move {
            let outcome = save_attendance_day(
                day.get_value(),
                started.get_untracked(),
                ended.get_untracked(),
                payload,
                settle,
            )
            .await;
            match outcome {
                Ok(view) => {
                    balance.set(view.balance_message);
                    can_settle.set(view.can_settle);
                    fixed.set(view.fixed);
                    worked.set(view.worked_minutes);
                    accounted.set(view.accounted_minutes);
                    toasts.success(cobalt_core::messages::SAVED);
                    on_saved.run(());
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>{work_date.clone()}</h2>
                <Show when=move || fixed.get()>
                    <span class="muted">"✓ 確定済み"</span>
                </Show>
            </header>

            <Show when=move || on_leave.get()>
                <p class="alert alert-warning">
                    "休暇が受理されている日です。入力はできません。標準勤務時間として\
                     計算されます。"
                </p>
            </Show>

            <Show when=move || !on_leave.get()>
                <div class="field">
                    <label class="field-label" for="a-from">"勤務"</label>
                    <input
                        id="a-from"
                        class="input input-narrow"
                        type="time"
                        prop:value=move || started.get()
                        on:input=move |event| started.set(event_target_value(&event))
                    />
                    " 〜 "
                    <input
                        class="input input-narrow"
                        type="time"
                        prop:value=move || ended.get()
                        on:input=move |event| ended.set(event_target_value(&event))
                    />
                    <span class="muted">
                        "　勤務時間 " {move || duration(worked.get())}
                    </span>
                </div>

                <h3 class="section-heading">"作業明細"</h3>
                {move || lines.get().into_iter().enumerate().map(|(index, line)| {
                    let target = line.target.clone();
                    let minutes = line.minutes.clone();
                    let note = line.note.clone();
                    view! {
                        <div class="field">
                            <select
                                class="input input-narrow"
                                on:change=move |event| lines.update(|held| {
                                    if let Some(row) = held.get_mut(index) {
                                        row.target = event_target_value(&event);
                                    }
                                })
                            >
                                <option value="break" selected=target == "break">"休憩"</option>
                                <Suspense fallback=|| ()>
                                    {
                                        let chosen = target.clone();
                                        move || targets.get().and_then(Result::ok).map(|all| {
                                            let chosen = chosen.clone();
                                            all.into_iter().map(|(id, name)| {
                                                let picked = chosen == id;
                                                view! {
                                                    <option value=id selected=picked>{name}</option>
                                                }
                                            }).collect_view()
                                        })
                                    }
                                </Suspense>
                            </select>
                            <input
                                class="input input-narrow"
                                type="number"
                                min="1"
                                prop:value=minutes
                                on:input=move |event| lines.update(|held| {
                                    if let Some(row) = held.get_mut(index) {
                                        row.minutes = event_target_value(&event);
                                    }
                                })
                            />
                            " 分 "
                            <input
                                class="input"
                                placeholder="備考"
                                prop:value=note
                                on:input=move |event| lines.update(|held| {
                                    if let Some(row) = held.get_mut(index) {
                                        row.note = event_target_value(&event);
                                    }
                                })
                            />
                            <button
                                class="btn btn-secondary btn-small"
                                on:click=move |_| lines.update(|held| {
                                    if index < held.len() {
                                        held.remove(index);
                                    }
                                })
                            >"削除"</button>
                        </div>
                    }
                }).collect_view()}

                <div class="dialog-actions">
                    <button
                        class="btn btn-secondary btn-small"
                        on:click=move |_| lines.update(|held| held.push(WorkDetailInput {
                            target: "break".to_string(),
                            minutes: String::new(),
                            note: String::new(),
                        }))
                    >"＋行を追加"</button>
                </div>

                <p class="muted">"明細合計 " {move || duration(accounted.get())}</p>

                // 差はサーバの言葉のまま出す。何分どちらに寄っているかを言う。
                <Show when=move || !balance.get().is_empty()>
                    <p class="alert alert-warning">{move || balance.get()}</p>
                </Show>
                <Show when=move || balance.get().is_empty() && can_settle.get()>
                    <p class="alert">"勤務時間と作業明細が一致しています"</p>
                </Show>

                <Show when=move || error.get().is_some()>
                    <p class="alert alert-error">{move || error.get()}</p>
                </Show>
                <div class="dialog-actions">
                    <button
                        class="btn btn-secondary"
                        prop:disabled=move || saving.get()
                        on:click=move |_| submit(false)
                    >"下書き保存"</button>
                    <button
                        class="btn btn-primary"
                        prop:disabled=move || saving.get()
                        on:click=move |_| submit(true)
                    >"確定"</button>
                </div>
            </Show>
        </section>
    }
}
