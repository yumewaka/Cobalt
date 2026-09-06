//! バックアップ・復旧（S-14-6）.
//!
//! Restoring is the one operation in cobalt that can lose everything, so it is
//! the one place with a double confirmation (E-14-22): the first asks, and the
//! second makes the person type the generation's own label. A dialog that only
//! needs a click is dismissed by reflex; typing 「2026-08-08_020000」 cannot be
//! done by accident.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, ErrorState, ListSkeleton, Modal, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::backup::{
    delete_backup_generation, get_backup_settings, restore_backup, run_backup_now,
    save_backup_settings,
};
use crate::server_fns::views::{BackupGenerationRow, BackupSettingsView};

/// S-14-6.
#[component]
pub fn BackupView() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let settings = Resource::new(
        move || revision.get(),
        |_| async move { get_backup_settings().await },
    );

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"バックアップ・復旧"</h2>
            </header>
            <Suspense fallback=|| view! { <ListSkeleton rows=8 /> }>
                {move || settings.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => view! { <Form loaded=loaded revision=revision /> }.into_any(),
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// The settings, the actions and the generation table.
#[component]
fn Form(loaded: BackupSettingsView, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();

    let path = RwSignal::new(loaded.path.clone());
    let database = RwSignal::new(loaded.include_database);
    let storage = RwSignal::new(loaded.include_storage);
    let scheduled = RwSignal::new(loaded.schedule_enabled);
    let at = RwSignal::new(loaded.schedule_time.clone());
    let keep = RwSignal::new(loaded.keep_generations.to_string());

    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let running = RwSignal::new(false);
    let removing = RwSignal::new(None::<BackupGenerationRow>);
    let restoring = RwSignal::new(None::<BackupGenerationRow>);
    let blocked = loaded.under_maintenance;

    let store = move |_| {
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = save_backup_settings(
                path.get_untracked(),
                database.get_untracked(),
                storage.get_untracked(),
                scheduled.get_untracked(),
                at.get_untracked(),
                keep.get_untracked().trim().parse().unwrap_or(0),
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

    let take_now = move |_| {
        running.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match run_backup_now().await {
                Ok(label) => {
                    toasts.success(format!("バックアップを取得しました（{label}）"));
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            running.set(false);
        });
    };

    view! {
        <Show when=move || blocked>
            <p class="alert alert-warning">"復旧作業中です。しばらくお待ちください。"</p>
        </Show>

        <div class="field">
            <label class="field-label" for="backup-path">"保存先"</label>
            <input
                id="backup-path"
                class="input"
                placeholder="/var/backups/cobalt"
                prop:disabled=move || blocked
                prop:value=move || path.get()
                on:input=move |event| path.set(event_target_value(&event))
            />
            <p class="caption muted">
                "サーバ上の絶対パス。ストレージ root の配下は指定できません。"
            </p>
        </div>

        <div class="field">
            <span class="field-label">"対象"</span>
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:disabled=move || blocked
                    prop:checked=move || database.get()
                    on:change=move |event| database.set(event_target_checked(&event))
                />
                " データベース"
            </label>
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:disabled=move || blocked
                    prop:checked=move || storage.get()
                    on:change=move |event| storage.set(event_target_checked(&event))
                />
                " Webストレージ"
            </label>
        </div>

        <div class="field-row">
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:disabled=move || blocked
                    prop:checked=move || scheduled.get()
                    on:change=move |event| scheduled.set(event_target_checked(&event))
                />
                " 毎日"
            </label>
            <input
                class="input input-narrow"
                type="time"
                aria-label="定期実行の時刻"
                prop:disabled=move || blocked || !scheduled.get()
                prop:value=move || at.get()
                on:input=move |event| at.set(event_target_value(&event))
            />
            <div class="field">
                <label class="field-label" for="keep-count">"保持世代"</label>
                <input
                    id="keep-count"
                    class="input input-narrow"
                    type="number"
                    min="1"
                    max="100"
                    prop:disabled=move || blocked
                    prop:value=move || keep.get()
                    on:input=move |event| keep.set(event_target_value(&event))
                />
            </div>
        </div>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error">{move || error.get()}</p>
        </Show>
        <div class="dialog-actions">
            <button
                class="btn btn-secondary"
                prop:disabled=move || blocked || running.get()
                on:click=take_now
            >
                {move || if running.get() { "取得中…" } else { "今すぐ実行" }}
            </button>
            <button
                class="btn btn-primary"
                prop:disabled=move || blocked || saving.get()
                on:click=store
            >
                {move || if saving.get() { "保存中…" } else { "保存" }}
            </button>
        </div>

        <h3 class="section-heading">"世代"</h3>
        {
            let rows = loaded.rows.clone();
            if rows.is_empty() {
                view! { <p class="muted">"まだバックアップがありません"</p> }.into_any()
            } else {
                view! {
                    <table class="backup-table">
                        <thead>
                            <tr>
                                <th scope="col">"世代"</th>
                                <th scope="col">"対象"</th>
                                <th scope="col">"サイズ"</th>
                                <th scope="col">"契機"</th>
                                <th scope="col">"状態"</th>
                                <th scope="col"></th>
                            </tr>
                        </thead>
                        <tbody>
                            {rows
                                .into_iter()
                                .map(|row| {
                                    let held = StoredValue::new(row.clone());
                                    let failed = row.status == "failed";
                                    view! {
                                        <tr class:failed=failed>
                                            <td>{row.label.clone()}</td>
                                            <td>{row.targets.clone()}</td>
                                            <td>{readable_size(row.size_bytes)}</td>
                                            <td>{row.trigger.clone()}</td>
                                            <td title=row.error_message.clone()>
                                                {status_mark(&row.status)}
                                            </td>
                                            <td class="backup-actions">
                                                <Show when=move || row.restorable && !blocked>
                                                    <button
                                                        class="btn btn-text"
                                                        on:click=move |_| {
                                                            restoring.set(Some(held.get_value()))
                                                        }
                                                    >
                                                        "この世代から復旧"
                                                    </button>
                                                </Show>
                                                <button
                                                    class="btn btn-text"
                                                    prop:disabled=move || blocked
                                                    on:click=move |_| {
                                                        removing.set(Some(held.get_value()))
                                                    }
                                                >
                                                    "削除"
                                                </button>
                                            </td>
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                }
                    .into_any()
            }
        }

        <Show when=move || removing.get().is_some()>
            {move || {
                removing
                    .get()
                    .map(|row| {
                        let id = StoredValue::new(row.generation_id.clone());
                        view! {
                            <ConfirmDialog
                                title="この世代を削除します"
                                target=row.label.clone()
                                confirm_label="削除する"
                                on_cancel=Callback::new(move |()| removing.set(None))
                                on_confirm=Callback::new(move |()| {
                                    removing.set(None);
                                    leptos::task::spawn_local(async move {
                                        match delete_backup_generation(id.get_value()).await {
                                            Ok(()) => {
                                                toasts.success(cobalt_core::messages::DELETED);
                                                revision.update(|value| *value += 1);
                                            }
                                            Err(failure) => toasts.error(readable(&failure)),
                                        }
                                    });
                                })
                            >
                                <p>"保存されているファイルも削除されます。"</p>
                            </ConfirmDialog>
                        }
                    })
            }}
        </Show>

        <Show when=move || restoring.get().is_some()>
            {move || {
                restoring
                    .get()
                    .map(|row| {
                        view! {
                            <RestoreDialog
                                row=row
                                revision=revision
                                on_close=Callback::new(move |()| restoring.set(None))
                            />
                        }
                    })
            }}
        </Show>
    }
}

/// The double confirmation of E-14-22.
#[component]
fn RestoreDialog(
    row: BackupGenerationRow,
    revision: RwSignal<u32>,
    on_close: Callback<()>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let typed = RwSignal::new(String::new());
    let working = RwSignal::new(false);
    let outcome = RwSignal::new(None::<String>);
    let id = StoredValue::new(row.generation_id.clone());
    let label = StoredValue::new(row.label.clone());

    // 世代の名前を打たせる。押すだけの確認は反射で閉じられてしまう。
    let ready = move || typed.get().trim() == label.get_value();

    let go = move |_| {
        working.set(true);
        outcome.set(None);
        leptos::task::spawn_local(async move {
            match restore_backup(id.get_value()).await {
                Ok(message) => {
                    toasts.success(message);
                    // 成功したらセッションは無効になっている。
                    if let Some(window) = web_sys::window() {
                        let _ = window.location().set_href("/login");
                    }
                }
                Err(failure) => outcome.set(Some(readable(&failure))),
            }
            working.set(false);
            revision.update(|value| *value += 1);
        });
    };

    view! {
        <Modal title="この世代から復旧します" on_close=on_close>
            <p class="alert alert-error">
                "復旧すると現在のデータは失われます。全ユーザーがログアウトされます。"
            </p>
            <dl class="settings-state">
                <dt>"世代"</dt>
                <dd>{row.label.clone()}</dd>
                <dt>"取得日時"</dt>
                <dd>{readable_time(&row.started_at)}</dd>
                <dt>"対象"</dt>
                <dd>{row.targets.clone()}</dd>
            </dl>
            <div class="field">
                <label class="field-label" for="restore-confirm">
                    "続けるには、世代の名前を入力してください"
                </label>
                <input
                    id="restore-confirm"
                    class="input"
                    placeholder=row.label.clone()
                    prop:value=move || typed.get()
                    on:input=move |event| typed.set(event_target_value(&event))
                />
            </div>
            <Show when=move || outcome.get().is_some()>
                <p class="alert alert-error">{move || outcome.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-secondary" on:click=move |_| on_close.run(())>
                    "キャンセル"
                </button>
                <button
                    class="btn btn-danger"
                    prop:disabled=move || !ready() || working.get()
                    on:click=go
                >
                    {move || if working.get() { "復旧中…" } else { "復旧する" }}
                </button>
            </div>
        </Modal>
    }
}

/// 「12.4 GB」 as the table shows it.
pub fn readable_size(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("GB", 1024 * 1024 * 1024),
        ("MB", 1024 * 1024),
        ("KB", 1024),
        ("B", 1),
    ];
    if bytes == 0 {
        return "-".to_string();
    }
    for (unit, size) in UNITS {
        if bytes >= size {
            return format!("{:.1} {unit}", bytes as f64 / size as f64);
        }
    }
    format!("{bytes} B")
}

/// 「2026-08-08 02:14」.
pub fn readable_time(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| raw.to_string())
}

/// The mark the state column shows.
pub fn status_mark(status: &str) -> &'static str {
    match status {
        "succeeded" => "✅ 成功",
        "failed" => "⚠ 失敗",
        _ => "… 実行中",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_the_way_the_wireframe_shows_them() {
        assert_eq!(readable_size(13_314_398_617), "12.4 GB");
        assert_eq!(readable_size(1024 * 1024), "1.0 MB");
        assert_eq!(readable_size(512), "512.0 B");
    }

    #[test]
    fn a_generation_with_no_size_shows_a_dash() {
        // 失敗した世代はサイズを持たない。0 と出すと、
        // 空のバックアップが取れたように読める。
        assert_eq!(readable_size(0), "-");
    }

    #[test]
    fn every_state_has_a_mark() {
        assert_eq!(status_mark("succeeded"), "✅ 成功");
        assert_eq!(status_mark("failed"), "⚠ 失敗");
        assert_eq!(status_mark("running"), "… 実行中");
        assert_eq!(status_mark("なにか"), "… 実行中");
    }
}
