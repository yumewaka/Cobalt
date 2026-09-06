//! Web会議（S-14-4）.
//!
//! Saved without a media server, the screen says what that costs (E-14-14)
//! rather than storing an empty setting quietly and leaving S-10 to fail.
//!
//! The relay (C-14-20) is a separate form on purpose. It fails differently: no
//! media server means nobody can meet, while no relay means only the people
//! behind a restrictive network are shut out
//! (`design/09_runtime_spec.md` §6.6). Saving them together would blur that.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, Toasts};
use crate::pages::admin::readable;
use crate::pages::settings::auth::ProbeLine;
use crate::server_fns::settings::{save_meeting_settings, save_turn_settings, test_media_server};
use crate::server_fns::views::SettingsView;

/// S-14-4.
#[component]
pub fn MeetingView(settings: SettingsView, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();

    let url = RwSignal::new(settings.media_server_url.clone());
    let api_key = RwSignal::new(settings.media_server_api_key.clone());
    let secret = RwSignal::new(String::new());
    let recording = RwSignal::new(settings.recording_enabled);
    let retention = RwSignal::new(settings.recording_retention_days.to_string());
    let egress_path = RwSignal::new(settings.recording_egress_path.clone());
    let exchange_path = RwSignal::new(settings.recording_exchange_path.clone());
    let secret_stored = settings.media_server_secret_stored;

    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let probe = RwSignal::new(None::<(bool, String)>);
    let probing = RwSignal::new(false);
    let confirming = RwSignal::new(false);

    // 中継サーバ（C-14-20）。接続先は改行区切りで扱う。
    let relays = RwSignal::new(settings.turn_endpoints.join(
        "
",
    ));
    let relay_secret = RwSignal::new(String::new());
    let ttl = RwSignal::new(settings.credential_ttl_hours.to_string());
    let relay_secret_stored = settings.turn_secret_stored;
    let relay_error = RwSignal::new(None::<String>);
    let relay_saving = RwSignal::new(false);
    let relay_confirming = RwSignal::new(false);

    let store = move || {
        saving.set(true);
        error.set(None);
        confirming.set(false);
        leptos::task::spawn_local(async move {
            let outcome = save_meeting_settings(
                url.get_untracked(),
                api_key.get_untracked(),
                secret.get_untracked(),
                recording.get_untracked(),
                retention.get_untracked().trim().parse().unwrap_or(0),
                egress_path.get_untracked(),
                exchange_path.get_untracked(),
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    secret.set(String::new());
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let submit = move |_| {
        // 未設定のまま保存するときは、その意味を伝えてからにする（E-14-14）。
        if url.get_untracked().trim().is_empty() {
            confirming.set(true);
            return;
        }
        store();
    };

    let store_relays = move || {
        relay_saving.set(true);
        relay_error.set(None);
        relay_confirming.set(false);
        leptos::task::spawn_local(async move {
            let outcome = save_turn_settings(
                relays.get_untracked(),
                relay_secret.get_untracked(),
                ttl.get_untracked().trim().parse().unwrap_or(0),
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    relay_secret.set(String::new());
                    revision.update(|value| *value += 1);
                }
                Err(failure) => relay_error.set(Some(readable(&failure))),
            }
            relay_saving.set(false);
        });
    };

    let submit_relays = move |_| {
        // 中継が無くても会議はできる。その差を伝えてから保存する（E-14-27）。
        if relays.get_untracked().trim().is_empty() {
            relay_confirming.set(true);
            return;
        }
        store_relays();
    };

    let try_server = move |_| {
        probing.set(true);
        probe.set(None);
        leptos::task::spawn_local(async move {
            match test_media_server(url.get_untracked()).await {
                Ok(result) => probe.set(Some((result.ok, result.detail))),
                Err(failure) => probe.set(Some((false, readable(&failure)))),
            }
            probing.set(false);
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"Web会議"</h2>
            </header>

            <Show when=move || url.get().trim().is_empty()>
                <p class="alert alert-warning">
                    "メディアサーバが未設定のため、Web会議は利用できません"
                </p>
            </Show>

            <div class="field">
                <label class="field-label" for="media-url">"メディアサーバ"</label>
                <input
                    id="media-url"
                    class="input"
                    placeholder="https://media.example.jp"
                    prop:value=move || url.get()
                    on:input=move |event| url.set(event_target_value(&event))
                />
                <p class="field-hint">
                    "参加者が接続する先。`https://` か `http://` で書く                     （手元で試すときは `http://127.0.0.1:7880`）。"
                </p>
            </div>
            <div class="field">
                <label class="field-label" for="media-key">"APIキー"</label>
                <input
                    id="media-key"
                    class="input"
                    placeholder="cobalt"
                    prop:value=move || api_key.get()
                    on:input=move |event| api_key.set(event_target_value(&event))
                />
                <p class="field-hint">
                    "どの鍵で署名したかを示す識別子。メディアサーバ側の設定と                     同じ値にする。合っていないと参加トークンが拒まれる。"
                </p>
            </div>
            <div class="field">
                <label class="field-label" for="media-secret">"接続の秘密"</label>
                <input
                    id="media-secret"
                    class="input"
                    type="password"
                    autocomplete="new-password"
                    placeholder=if secret_stored { "保存済み（変更する場合のみ入力）" } else { "" }
                    prop:value=move || secret.get()
                    on:input=move |event| secret.set(event_target_value(&event))
                />
            </div>

            <div class="dialog-actions">
                <button
                    class="btn btn-secondary"
                    prop:disabled=move || probing.get()
                    on:click=try_server
                >
                    {move || if probing.get() { "確認中…" } else { "接続テスト" }}
                </button>
            </div>
            <ProbeLine probe=probe />

            <h3 class="section-heading">"中継サーバ"</h3>
            <p class="field-hint">
                "直接つながらない回線からの参加を救うための中継先。1台でも UDP・TCP・TLS で                 複数の接続先になるため、1行に1つずつ書く。"
            </p>
            <div class="field">
                <label class="field-label" for="turn-endpoints">"接続先"</label>
                <textarea
                    id="turn-endpoints"
                    class="input"
                    rows="3"
                    placeholder="turn:turn.example.jp:3478?transport=udp"
                    prop:value=move || relays.get()
                    on:input=move |event| relays.set(event_target_value(&event))
                ></textarea>
            </div>
            <div class="field">
                <label class="field-label" for="turn-secret">"共有秘密"</label>
                <input
                    id="turn-secret"
                    class="input"
                    type="password"
                    autocomplete="new-password"
                    placeholder=if relay_secret_stored { "保存済み（変更する場合のみ入力）" } else { "" }
                    prop:value=move || relay_secret.get()
                    on:input=move |event| relay_secret.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="turn-ttl">"資格情報の有効期間"</label>
                <input
                    id="turn-ttl"
                    class="input input-narrow"
                    type="number"
                    min="1"
                    max="24"
                    prop:value=move || ttl.get()
                    on:input=move |event| ttl.set(event_target_value(&event))
                />
                " 時間（1〜24。参加トークンと共通）"
            </div>
            <Show when=move || relay_error.get().is_some()>
                <p class="alert alert-error">{move || relay_error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button
                    class="btn btn-primary"
                    prop:disabled=move || relay_saving.get()
                    on:click=submit_relays
                >
                    {move || if relay_saving.get() { "保存中…" } else { "中継サーバを保存" }}
                </button>
            </div>

            <h3 class="section-heading">"録画"</h3>
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || recording.get()
                    on:change=move |event| recording.set(event_target_checked(&event))
                />
                " 録画を許可する"
            </label>
            <div class="field">
                <label class="field-label" for="rec-days">"保存期間"</label>
                <input
                    id="rec-days"
                    class="input input-narrow"
                    type="number"
                    min="0"
                    prop:value=move || retention.get()
                    on:input=move |event| retention.set(event_target_value(&event))
                />
                " 日（0で無期限）"
            </div>

            <div class="field">
                <label class="field-label" for="rec-egress">"録画の書き出し先"</label>
                <input
                    id="rec-egress"
                    class="input"
                    placeholder="/out"
                    prop:value=move || egress_path.get()
                    on:input=move |event| egress_path.set(event_target_value(&event))
                />
                <p class="field-hint">"メディアサーバから見たパス。"</p>
            </div>
            <div class="field">
                <label class="field-label" for="rec-exchange">"同（cobalt から見たパス）"</label>
                <input
                    id="rec-exchange"
                    class="input"
                    placeholder="/var/lib/cobalt-recordings"
                    prop:value=move || exchange_path.get()
                    on:input=move |event| exchange_path.set(event_target_value(&event))
                />
                <p class="field-hint">
                    "同じ場所を指す。メディアサーバが容器の中で動く場合、                     同じ場所でも名前が違うため2つに分けている。"
                </p>
            </div>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </div>
        </section>

        <Show when=move || relay_confirming.get()>
            <ConfirmDialog
                title="中継サーバを設定せずに保存します"
                target="中継サーバ"
                confirm_label="このまま保存"
                on_confirm=Callback::new(move |()| store_relays())
                on_cancel=Callback::new(move |()| relay_confirming.set(false))
            >
                <p>
                    "設定しない場合、社外や制限の厳しい回線からは会議に接続できないことが                     あります。Web会議そのものは利用できます。"
                </p>
            </ConfirmDialog>
        </Show>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="メディアサーバを設定せずに保存します"
                target="Web会議"
                confirm_label="このまま保存"
                on_confirm=Callback::new(move |()| store())
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p>"設定しない場合、Web会議は利用できません。"</p>
            </ConfirmDialog>
        </Show>
    }
}
