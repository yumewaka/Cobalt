//! 表示設定（S-13-5）.
//!
//! Three choices, each saved the moment it changes and applied without a
//! reload (E-13-17 / E-13-18). The theme and density are attributes on the
//! document root that the stylesheet keys on; the first day of the week is
//! read by the calendar from the signed-in user.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::account::{get_display_settings, save_display_settings};
use crate::server_fns::views::DisplaySettingsView;
use crate::shell::use_current_user;

/// S-13-5.
#[component]
pub fn DisplayView() -> impl IntoView {
    let settings = Resource::new(|| (), |()| get_display_settings());

    view! {
        <section class="settings-section">
            <header class="main-header">
                <h2>"表示設定"</h2>
            </header>
            <Suspense fallback=|| view! { <ListSkeleton rows=4 /> }>
                {move || settings.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => view! { <Choices loaded=loaded /> }.into_any(),
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// C-13-14〜C-13-16.
#[component]
fn Choices(loaded: DisplaySettingsView) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let current_user = use_current_user();
    let theme = RwSignal::new(loaded.theme.clone());
    let density = RwSignal::new(loaded.density.clone());
    let week_start = RwSignal::new(loaded.week_start.clone());

    // 選んだ瞬間に反映し、保存はその後ろで行う。失敗したら知らせるが、
    // 画面は選んだままにしておく（戻すと「押したのに戻った」に見える）。
    let store = move || {
        apply_display(&theme.get_untracked(), &density.get_untracked());
        leptos::task::spawn_local(async move {
            let result = save_display_settings(
                theme.get_untracked(),
                density.get_untracked(),
                week_start.get_untracked(),
            )
            .await;
            match result {
                // カレンダーは利用者の情報から週の始まりを読むので、引き直す。
                Ok(()) => current_user.refetch(),
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <fieldset class="field display-choice">
            <legend class="field-label">"テーマ"</legend>
            {[("system", "OSの設定に従う"), ("light", "ライト"), ("dark", "ダーク")]
                .into_iter()
                .map(|(key, label)| {
                    view! {
                        <label class="field-check">
                            <input
                                type="radio"
                                name="theme"
                                value=key
                                prop:checked=move || theme.get() == key
                                on:change=move |_| {
                                    theme.set(key.to_string());
                                    store();
                                }
                            />
                            <span>{label}</span>
                        </label>
                    }
                })
                .collect_view()}
        </fieldset>

        <fieldset class="field display-choice">
            <legend class="field-label">"表示密度"</legend>
            {[("normal", "標準"), ("compact", "高密度（一覧の行を詰める）")]
                .into_iter()
                .map(|(key, label)| {
                    view! {
                        <label class="field-check">
                            <input
                                type="radio"
                                name="density"
                                value=key
                                prop:checked=move || density.get() == key
                                on:change=move |_| {
                                    density.set(key.to_string());
                                    store();
                                }
                            />
                            <span>{label}</span>
                        </label>
                    }
                })
                .collect_view()}
        </fieldset>

        <div class="field">
            <label class="field-label" for="week-start">"週の開始曜日"</label>
            <select
                id="week-start"
                class="input"
                prop:value=move || week_start.get()
                on:change=move |event| {
                    week_start.set(event_target_value(&event));
                    store();
                }
            >
                <option value="monday" selected=move || week_start.get() == "monday">
                    "月曜"
                </option>
                <option value="sunday" selected=move || week_start.get() == "sunday">
                    "日曜"
                </option>
            </select>
            <p class="caption muted">"カレンダー（スケジュール）の週と月の並びに反映します。"</p>
        </div>
    }
}

/// Put the theme and density on the document root, where the stylesheet
/// reads them (`main.scss` §1.2). 「OSの設定に従う」 and 「標準」 are the
/// absence of the attribute, so the media query and the defaults apply.
pub fn apply_display(theme: &str, density: &str) {
    #[cfg(feature = "hydrate")]
    {
        let Some(root) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.document_element())
        else {
            return;
        };
        // 属性の付け外しに失敗する状況は無い（要素は常にある）。失敗しても
        // 装飾が既定に戻るだけなので、結果は見ない。
        if theme == "system" {
            let _ = root.remove_attribute("data-theme");
        } else {
            let _ = root.set_attribute("data-theme", theme);
        }
        if density == "normal" {
            let _ = root.remove_attribute("data-density");
        } else {
            let _ = root.set_attribute("data-density", density);
        }
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = (theme, density);
}
