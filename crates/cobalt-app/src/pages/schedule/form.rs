//! 予定の詳細・編集（S-09-2）.
//!
//! A repeating event asks which occurrences an edit applies to before it saves
//! (E-09-10). That question is the reason this form is more than a set of
//! fields: the same button means three different things depending on the
//! answer.

use leptos::prelude::*;

use crate::components::{
    ErrorState, ListSkeleton, MemberPicker, Modal, PickerScope, Selection, Toasts,
};
use crate::pages::admin::readable;
use crate::pages::schedule::grid::clashes;
use crate::pages::schedule::{use_schedule_state, Editing};
use crate::server_fns::schedule::{
    create_event, delete_event, get_calendar, get_event_detail, update_event,
};
use crate::server_fns::views::{EventDetail, ParticipantRow, PrincipalKind};

/// The detail and edit pane.
#[component]
pub fn EventForm(opened_for: Editing) -> impl IntoView {
    let opened = StoredValue::new(opened_for);

    let existing = Resource::new(
        move || opened.get_value(),
        |opened| async move {
            match opened {
                Editing::New { .. } => Ok(None),
                Editing::Existing {
                    event_id,
                    occurrence_start,
                } => get_event_detail(event_id, occurrence_start).await.map(Some),
            }
        },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || existing.get().map(|__loaded| {
                match __loaded {
                    Ok(held) => {
                        view! { <Fields opened=opened.get_value() held=held /> }.into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The fields themselves.
#[component]
fn Fields(opened: Editing, held: Option<EventDetail>) -> impl IntoView {
    let schedule = use_schedule_state();
    let toasts = expect_context::<Toasts>();

    let event_id = StoredValue::new(
        held.as_ref()
            .map(|d| d.event_id.clone())
            .unwrap_or_default(),
    );
    let occurrence = StoredValue::new(
        held.as_ref()
            .map(|d| d.occurrence_start.clone())
            .unwrap_or_default(),
    );
    let repeating = held.as_ref().is_some_and(|d| d.repeating);
    // 参加者は見ることしかできない立場もある（E-09-18）。
    let editable = held.as_ref().is_none_or(|d| d.editable);
    let organizer = held
        .as_ref()
        .map(|d| d.organizer_name.clone())
        .unwrap_or_default();

    let (initial_start, initial_end, initial_participants) = match &opened {
        Editing::New {
            start_at,
            end_at,
            participants,
        } => (
            start_at.format("%Y-%m-%dT%H:%M").to_string(),
            end_at.format("%Y-%m-%dT%H:%M").to_string(),
            participants.clone(),
        ),
        Editing::Existing { .. } => (
            held.as_ref()
                .map(|d| local_input(&d.start_at))
                .unwrap_or_default(),
            held.as_ref()
                .map(|d| local_input(&d.end_at))
                .unwrap_or_default(),
            Vec::new(),
        ),
    };

    let title = RwSignal::new(held.as_ref().map(|d| d.title.clone()).unwrap_or_default());
    let start_at = RwSignal::new(initial_start);
    let end_at = RwSignal::new(initial_end);
    let all_day = RwSignal::new(held.as_ref().is_some_and(|d| d.all_day));
    let location = RwSignal::new(
        held.as_ref()
            .map(|d| d.location.clone())
            .unwrap_or_default(),
    );
    let note = RwSignal::new(held.as_ref().map(|d| d.note.clone()).unwrap_or_default());
    let visibility = RwSignal::new(
        held.as_ref()
            .map_or_else(|| "title".to_string(), |d| d.visibility.clone()),
    );
    let notify_by_mail = RwSignal::new(held.as_ref().is_some_and(|d| d.notify_by_mail));
    let participants = RwSignal::new(
        held.as_ref()
            .map(|d| d.participants.clone())
            .unwrap_or_else(|| {
                initial_participants
                    .into_iter()
                    .map(|id| ParticipantRow {
                        kind: PrincipalKind::User,
                        principal_id: id,
                        name: String::new(),
                    })
                    .collect()
            }),
    );

    // 繰り返し（C-09-09）。
    let frequency = RwSignal::new(
        held.as_ref()
            .and_then(|d| d.recurrence.as_ref())
            .map_or_else(|| "none".to_string(), |r| r.frequency.clone()),
    );
    let interval = RwSignal::new(
        held.as_ref()
            .and_then(|d| d.recurrence.as_ref())
            .map_or(1, |r| r.interval)
            .to_string(),
    );
    let end_kind = RwSignal::new(
        held.as_ref()
            .and_then(|d| d.recurrence.as_ref())
            .map_or_else(|| "never".to_string(), |r| r.end_kind.clone()),
    );
    let end_count = RwSignal::new(
        held.as_ref()
            .and_then(|d| d.recurrence.as_ref())
            .and_then(|r| r.count)
            .map(|count| count.to_string())
            .unwrap_or_else(|| "10".to_string()),
    );
    let end_until = RwSignal::new(
        held.as_ref()
            .and_then(|d| d.recurrence.as_ref())
            .and_then(|r| r.until.clone())
            .unwrap_or_default(),
    );

    let error = RwSignal::new(Option::<String>::None);
    let saving = RwSignal::new(false);
    let picking = RwSignal::new(false);
    // §3, 予定の重複: 保存は妨げず、知らせるだけ。
    let clash = RwSignal::new(false);
    // 繰り返し予定は、保存も削除も適用範囲を尋ねてから（E-09-10）。
    let asking_scope = RwSignal::new(Option::<Pending>::None);

    let wire_participants = move || {
        participants
            .get_untracked()
            .iter()
            .map(|row| format!("{}:{}", kind_word(row.kind), row.principal_id))
            .collect::<Vec<_>>()
            .join(",")
    };
    let wire_recurrence = move || {
        let frequency = frequency.get_untracked();
        if frequency == "none" {
            return String::new();
        }
        let end_kind = end_kind.get_untracked();
        let value = match end_kind.as_str() {
            "count" => end_count.get_untracked(),
            "until" => format!("{}T00:00:00Z", end_until.get_untracked()),
            _ => String::new(),
        };
        format!(
            "{frequency}:{}:{end_kind}:{value}",
            interval.get_untracked()
        )
    };

    let persist = move |scope: &'static str| {
        saving.set(true);
        error.set(None);
        let id = event_id.get_value();
        let participants = wire_participants();
        let recurrence = wire_recurrence();
        leptos::task::spawn_local(async move {
            let outcome = if id.is_empty() {
                create_event(
                    title.get_untracked(),
                    to_rfc3339(&start_at.get_untracked()),
                    to_rfc3339(&end_at.get_untracked()),
                    all_day.get_untracked(),
                    location.get_untracked(),
                    note.get_untracked(),
                    visibility.get_untracked(),
                    participants,
                    notify_by_mail.get_untracked(),
                    recurrence,
                )
                .await
                .map(|_| ())
            } else {
                update_event(
                    id,
                    occurrence.get_value(),
                    scope.to_string(),
                    title.get_untracked(),
                    to_rfc3339(&start_at.get_untracked()),
                    to_rfc3339(&end_at.get_untracked()),
                    all_day.get_untracked(),
                    location.get_untracked(),
                    note.get_untracked(),
                    visibility.get_untracked(),
                    participants,
                    notify_by_mail.get_untracked(),
                    recurrence,
                )
                .await
                .map(|_| ())
            };
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    schedule.editing.set(None);
                    schedule.refresh();
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
            asking_scope.set(None);
        });
    };

    let remove = move |scope: &'static str| {
        let id = event_id.get_value();
        leptos::task::spawn_local(async move {
            match delete_event(id, occurrence.get_value(), scope.to_string()).await {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::DELETED);
                    schedule.editing.set(None);
                    schedule.refresh();
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            asking_scope.set(None);
        });
    };

    // 同じ時間帯に自分の予定があるかを見る。妨げないので、結果は表示だけに使う。
    let check_clash = move || {
        let (Ok(from), Ok(to)) = (
            chrono::DateTime::parse_from_rfc3339(&to_rfc3339(&start_at.get_untracked())),
            chrono::DateTime::parse_from_rfc3339(&to_rfc3339(&end_at.get_untracked())),
        ) else {
            return;
        };
        let (from, to) = (
            from.with_timezone(&chrono::Utc),
            to.with_timezone(&chrono::Utc),
        );
        let mine = event_id.get_value();
        leptos::task::spawn_local(async move {
            let Ok(blocks) = get_calendar(
                (from - chrono::Duration::days(1)).to_rfc3339(),
                (to + chrono::Duration::days(1)).to_rfc3339(),
                String::new(),
            )
            .await
            else {
                return;
            };
            let overlapping = blocks.iter().any(|block| {
                if block.event_id == mine {
                    return false;
                }
                let (Ok(other_from), Ok(other_to)) = (
                    chrono::DateTime::parse_from_rfc3339(&block.start_at),
                    chrono::DateTime::parse_from_rfc3339(&block.end_at),
                ) else {
                    return false;
                };
                clashes(
                    (from, to),
                    (
                        other_from.with_timezone(&chrono::Utc),
                        other_to.with_timezone(&chrono::Utc),
                    ),
                )
            });
            clash.set(overlapping);
        });
    };

    let save = move |_| {
        check_clash();
        if repeating {
            asking_scope.set(Some(Pending::Save));
            return;
        }
        persist("all");
    };
    let delete = move |_| {
        if repeating {
            asking_scope.set(Some(Pending::Delete));
            return;
        }
        remove("all");
    };

    view! {
        <section class="event-form">
            <header class="main-header">
                <h2>
                    {match (event_id.get_value().is_empty(), editable) {
                        (true, _) => "予定を作成",
                        (false, true) => "予定を編集",
                        // 招待された側は読むだけ（E-09-18）。
                        (false, false) => "予定",
                    }}
                </h2>
                <button
                    class="btn btn-text"
                    title="閉じる"
                    on:click=move |_| schedule.editing.set(None)
                >
                    "✕"
                </button>
            </header>

            <Show when=move || !editable>
                <p class="alert" role="status">
                    "主催者: " {organizer.clone()} "。参加者は内容を変更できません。"
                </p>
            </Show>

            <div class="field">
                <label class="field-label field-required" for="event-title">"件名"</label>
                <input
                    id="event-title"
                    class="input"
                    maxlength="200"
                    prop:disabled=!editable
                    prop:value=move || title.get()
                    on:input=move |event| title.set(event_target_value(&event))
                />
            </div>

            <div class="field-row">
                <input
                    class="input"
                    type="datetime-local"
                    aria-label="開始日時"
                    prop:disabled=!editable
                    prop:value=move || start_at.get()
                    on:input=move |event| start_at.set(event_target_value(&event))
                />
                <input
                    class="input"
                    type="datetime-local"
                    aria-label="終了日時"
                    prop:disabled=!editable
                    prop:value=move || end_at.get()
                    on:input=move |event| end_at.set(event_target_value(&event))
                />
                <label class="field-check">
                    <input
                        type="checkbox"
                        prop:disabled=!editable
                        prop:checked=move || all_day.get()
                        on:change=move |event| all_day.set(event_target_checked(&event))
                    />
                    " 終日"
                </label>
            </div>

            <div class="field-row">
                <select
                    class="input"
                    aria-label="繰り返し"
                    prop:disabled=!editable
                    on:change=move |event| frequency.set(event_target_value(&event))
                >
                    {["none", "daily", "weekly", "monthly", "yearly"]
                        .into_iter()
                        .map(|value| {
                            let label = match value {
                                "daily" => "毎日",
                                "weekly" => "毎週",
                                "monthly" => "毎月",
                                "yearly" => "毎年",
                                _ => "繰り返さない",
                            };
                            view! {
                                <option value=value selected=move || frequency.get() == value>
                                    {label}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
                // E-09-09: 繰り返しを選んだときだけ終了条件を出す。
                <Show when=move || frequency.get() != "none">
                    <select
                        class="input"
                        aria-label="繰り返しの終了"
                        prop:disabled=!editable
                        on:change=move |event| end_kind.set(event_target_value(&event))
                    >
                        <option value="never" selected=move || end_kind.get() == "never">
                            "無期限"
                        </option>
                        <option value="count" selected=move || end_kind.get() == "count">
                            "回数を指定"
                        </option>
                        <option value="until" selected=move || end_kind.get() == "until">
                            "終了日を指定"
                        </option>
                    </select>
                    <Show when=move || end_kind.get() == "count">
                        <input
                            class="input input-narrow"
                            aria-label="繰り返し回数"
                            prop:value=move || end_count.get()
                            on:input=move |event| end_count.set(event_target_value(&event))
                        />
                    </Show>
                    <Show when=move || end_kind.get() == "until">
                        <input
                            class="input"
                            type="date"
                            aria-label="繰り返しの終了日"
                            prop:value=move || end_until.get()
                            on:input=move |event| end_until.set(event_target_value(&event))
                        />
                    </Show>
                </Show>
            </div>

            <div class="field">
                <label class="field-label" for="event-location">"場所"</label>
                <input
                    id="event-location"
                    class="input"
                    maxlength="200"
                    prop:disabled=!editable
                    prop:value=move || location.get()
                    on:input=move |event| location.set(event_target_value(&event))
                />
            </div>

            <div class="field">
                <span class="field-label">"公開範囲"</span>
                <label class="field-check">
                    <input
                        type="radio"
                        name="visibility"
                        prop:disabled=!editable
                        prop:checked=move || visibility.get() == "title"
                        on:change=move |_| visibility.set("title".into())
                    />
                    " 表題まで公開"
                </label>
                <label class="field-check">
                    <input
                        type="radio"
                        name="visibility"
                        prop:disabled=!editable
                        prop:checked=move || visibility.get() == "private"
                        on:change=move |_| visibility.set("private".into())
                    />
                    " 非公開（他の人には「予定あり」とだけ見えます）"
                </label>
            </div>

            <div class="field">
                <span class="field-label">"参加者"</span>
                <ul class="plain-list">
                    {move || {
                        participants
                            .get()
                            .into_iter()
                            .map(|row| {
                                // `Show` の中で複数回呼ばれるので、消せる値ではなく
                                // 複製できる置き場に持たせる。
                                let id = StoredValue::new(row.principal_id.clone());
                                view! {
                                    <li class="member-row">
                                        {crate::server_fns::views::kind_icon(row.kind)}
                                        " "
                                        {if row.name.is_empty() {
                                            row.principal_id.clone()
                                        } else {
                                            row.name.clone()
                                        }}
                                        <Show when=move || editable>
                                            <button
                                                class="btn btn-text"
                                                title="外す"
                                                on:click=move |_| {
                                                    let id = id.get_value();
                                                    participants
                                                        .update(|held| {
                                                            held.retain(|kept| kept.principal_id != id)
                                                        });
                                                }
                                            >
                                                "✕"
                                            </button>
                                        </Show>
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
                <Show when=move || editable>
                    <button class="btn btn-secondary" on:click=move |_| picking.set(true)>
                        "＋ 招待"
                    </button>
                    <label class="field-check">
                        <input
                            type="checkbox"
                            prop:checked=move || notify_by_mail.get()
                            on:change=move |event| notify_by_mail.set(event_target_checked(&event))
                        />
                        " 招待をメールで通知する"
                    </label>
                </Show>
            </div>

            <div class="field">
                <label class="field-label" for="event-note">"メモ"</label>
                <textarea
                    id="event-note"
                    class="input"
                    rows="4"
                    maxlength="5000"
                    prop:disabled=!editable
                    prop:value=move || note.get()
                    on:input=move |event| note.set(event_target_value(&event))
                ></textarea>
            </div>

            // 情報として示すだけで、保存は止めない（§3）。
            <Show when=move || clash.get()>
                <p class="alert alert-warning" role="status">
                    "同じ時間帯に別の予定があります"
                </p>
            </Show>
            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>

            <Show when=move || editable>
                <div class="dialog-actions">
                    <Show when=move || !event_id.get_value().is_empty()>
                        <button class="btn btn-danger" on:click=delete>"削除"</button>
                    </Show>
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| schedule.editing.set(None)
                    >
                        "キャンセル"
                    </button>
                    <button
                        class="btn btn-primary"
                        prop:disabled=move || saving.get()
                        on:click=save
                    >
                        "保存"
                    </button>
                </div>
            </Show>
        </section>

        // 招待できるのは自組織のみ（E-09-08）。
        <Show when=move || picking.get()>
            <MemberPicker
                title="招待する相手を選択"
                kinds=vec![PrincipalKind::Department, PrincipalKind::User]
                scope=PickerScope::Own { allow_cross: false }
                on_cancel=Callback::new(move |()| picking.set(false))
                on_confirm=Callback::new(move |chosen: Vec<Selection>| {
                    participants
                        .update(|held| {
                            for selection in chosen {
                                if held.iter().any(|row| row.principal_id == selection.id) {
                                    continue;
                                }
                                held.push(ParticipantRow {
                                    kind: selection.kind,
                                    principal_id: selection.id,
                                    name: selection.name,
                                });
                            }
                        });
                    picking.set(false);
                })
            />
        </Show>

        // E-09-10: 繰り返し予定は、どこまで効かせるかを尋ねてから適用する。
        <Show when=move || asking_scope.get().is_some()>
            <Modal
                title="繰り返しの予定です"
                on_close=Callback::new(move |()| asking_scope.set(None))
            >
                <p>
                    {move || {
                        match asking_scope.get() {
                            Some(Pending::Delete) => "どの回を削除しますか？",
                            _ => "どの回に変更を適用しますか？",
                        }
                    }}
                </p>
                <div class="dialog-actions">
                    {["this", "following", "all"]
                        .into_iter()
                        .map(|scope| {
                            let label = match scope {
                                "this" => "この回のみ",
                                "following" => "この回以降すべて",
                                _ => "すべて",
                            };
                            view! {
                                <button
                                    class="btn btn-secondary"
                                    on:click=move |_| {
                                        match asking_scope.get_untracked() {
                                            Some(Pending::Delete) => remove(scope),
                                            _ => persist(scope),
                                        }
                                    }
                                >
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </Modal>
        </Show>
    }
}

/// Which action is waiting on the scope question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Save,
    Delete,
}

/// The wire word for a principal kind.
fn kind_word(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Organization => "organization",
        PrincipalKind::Department => "department",
        PrincipalKind::User => "user",
    }
}

/// Turn what `datetime-local` produced into what the server reads.
///
/// The input has no zone, and the server works in UTC; treating it as UTC
/// keeps the round trip exact. Showing local time is a display setting that
/// S-13-5 will bring (`design/screen_account.md`).
fn to_rfc3339(local: &str) -> String {
    if local.is_empty() {
        return String::new();
    }
    format!("{local}:00Z")
}

/// Turn an RFC 3339 timestamp into what `datetime-local` wants.
fn local_input(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|at| {
            at.with_timezone(&chrono::Utc)
                .format("%Y-%m-%dT%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
