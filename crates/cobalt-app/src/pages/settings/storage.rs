//! ストレージ（S-14-1）.
//!
//! The state line is the part worth care: an operator arriving here because
//! files stopped working needs to see *why* in one glance, so the reason a
//! root is unusable is shown next to it rather than hidden in a log.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::settings::save_storage_settings;
use crate::server_fns::views::{SettingsView, StorageState};

/// S-14-1.
#[component]
pub fn StorageView(settings: SettingsView, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let held = StoredValue::new(settings.clone());

    let path = RwSignal::new(settings.storage_root_path.clone());
    let file_limit = RwSignal::new(settings.max_file_size_gb.to_string());
    let org_quota = RwSignal::new(settings.default_org_quota_gb.to_string());
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    // root を差し替えるときだけ確認を挟む（E-14-03）。
    let confirming = RwSignal::new(false);

    let store = move || {
        saving.set(true);
        error.set(None);
        confirming.set(false);
        leptos::task::spawn_local(async move {
            let outcome = save_storage_settings(
                path.get_untracked(),
                file_limit.get_untracked().trim().parse().unwrap_or(0),
                org_quota.get_untracked().trim().parse().unwrap_or(0),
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

    let submit = move |_| {
        let previous = held.get_value().storage_root_path;
        // 既に設定済みで、しかも変えようとしているときだけ尋ねる。
        if !previous.trim().is_empty() && previous.trim() != path.get_untracked().trim() {
            confirming.set(true);
            return;
        }
        store();
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"Webストレージ"</h2>
            </header>

            <StateLine state=settings.storage_state.clone() />

            <div class="field">
                <label class="field-label field-required" for="storage-root">"root パス"</label>
                <input
                    id="storage-root"
                    class="input"
                    prop:value=move || path.get()
                    on:input=move |event| path.set(event_target_value(&event))
                />
                <p class="caption muted">"サーバ上の絶対パスを指定します"</p>
            </div>

            <div class="field-row">
                <div class="field">
                    <label class="field-label" for="file-limit">"1ファイルの上限"</label>
                    <input
                        id="file-limit"
                        class="input input-narrow"
                        type="number"
                        min="1"
                        max="100"
                        prop:value=move || file_limit.get()
                        on:input=move |event| file_limit.set(event_target_value(&event))
                    />
                    " GB"
                </div>
                <div class="field">
                    <label class="field-label" for="org-quota">"組織ごとの上限"</label>
                    <input
                        id="org-quota"
                        class="input input-narrow"
                        type="number"
                        min="0"
                        prop:value=move || org_quota.get()
                        on:input=move |event| org_quota.set(event_target_value(&event))
                    />
                    " GB（0で無制限）"
                </div>
            </div>

            <p class="alert alert-warning">
                "⚠ root パスの変更は既存ファイルの参照に影響します。移行手順は運用手順書を参照してください。"
            </p>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>

            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </div>
        </section>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="root パスを変更します"
                target=path.get()
                confirm_label="変更する"
                on_confirm=Callback::new(move |()| store())
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p>
                    "root パスを変更すると、既存ファイルを参照できなくなる場合があります。"
                </p>
            </ConfirmDialog>
        </Show>
    }
}

/// 状態・空き容量（C-14-03）.
#[component]
fn StateLine(state: StorageState) -> impl IntoView {
    let (mark, word) = match state.status.as_str() {
        "ready" => ("✅", "読み書き可能"),
        "unavailable" => ("⚠", "書き込みできません"),
        _ => ("―", "未設定"),
    };
    let room = state
        .available_bytes
        .zip(state.total_bytes)
        .map(|(available, total)| format!("{} / {}", gigabytes(available), gigabytes(total)));

    view! {
        <dl class="settings-state">
            <dt>"状態"</dt>
            <dd>
                {mark} " " {word}
                <Show when={
                    let reason = state.reason.clone();
                    move || !reason.is_empty()
                }>
                    <span class="muted">" — " {state.reason.clone()}</span>
                </Show>
            </dd>
            <Show when={
                let room = room.clone();
                move || room.is_some()
            }>
                <dt>"空き容量"</dt>
                <dd>
                    {room.clone()}
                    <Show when=move || state.running_low>
                        <span class="alert-inline">" ⚠ 空き容量が少なくなっています"</span>
                    </Show>
                </dd>
            </Show>
        </dl>
    }
}

/// Bytes as the screen shows them: 「412 GB」, or 「1.0 TB」 once it is large.
fn gigabytes(bytes: u64) -> String {
    const GB: f64 = 1_073_741_824.0;
    let value = bytes as f64 / GB;
    if value >= 1024.0 {
        format!("{:.1} TB", value / 1024.0)
    } else {
        format!("{value:.0} GB")
    }
}

/// An RFC 3339 stamp as 「2026-08-11 20:15」.
pub fn readable_time(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_the_way_the_wireframe_shows_them() {
        assert_eq!(gigabytes(442_381_631_488), "412 GB");
        assert_eq!(gigabytes(1_099_511_627_776), "1.0 TB");
        assert_eq!(gigabytes(0), "0 GB");
    }

    #[test]
    fn an_unparsable_stamp_is_shown_as_it_came() {
        assert_eq!(readable_time("2026-08-11T20:15:00Z"), "2026-08-11 20:15");
        assert_eq!(readable_time("いつか"), "いつか");
    }
}
