//! ワークフロー・申請（S-19）.
//!
//! The applicant is never asked who should approve. They pick a form, fill it
//! in, and submit; the route comes from the organization chart
//! (`design/09_runtime_spec.md` §13.1). So this screen has no approver picker
//! at all — its absence is the feature.
//!
//! The route *is* shown, once it exists, with the waiting step marked. Knowing
//! where a request sits is different from choosing where it goes.

mod delegation;
mod detail;
mod form;
mod forms;

use leptos::prelude::*;

use crate::pages::admin::readable;
use crate::server_fns::requests::{form_organizations, my_requests, requests_awaiting_me};

use delegation::Delegations;
use detail::RequestDetail;
use form::NewRequest;
use forms::RequestForms;

/// Which list is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Awaiting,
    Mine,
    New,
    /// S-19-4. Only offered to whoever administers an organization.
    Forms,
    /// S-19-5. Offered to everybody: it is about your own turn.
    Delegation,
}

/// S-19.
#[component]
pub fn RequestScreen() -> impl IntoView {
    let pane = RwSignal::new(Pane::Awaiting);
    let opened = RwSignal::new(None::<String>);
    let revision = RwSignal::new(0_u32);
    // 複製（E-19-09）で新規の画面に渡す様式と値。提出するか他の画面へ移れば消える。
    let copying = RwSignal::new(None::<(String, Vec<(String, String)>)>);

    // 管理できる組織が1つでもあれば様式の入口を出す。空の一覧が返るなら
    // 入口は要らない。
    let manageable = Resource::new(|| (), |()| async move { form_organizations().await });
    // **`Memo` にしない。** `Memo` は自分の中で計算するので、`<Suspense>` の
    // 中から読んでも資源の読み取りは囲いの外で起き、ブラウザが頁と一緒に
    // 届いた値を見ない（`design/HANDOFF.md` の確定事項 2026-08-29）。
    let may_manage = Signal::derive(move || {
        manageable
            .get()
            .and_then(Result::ok)
            .is_some_and(|all| !all.is_empty())
    });

    let awaiting = Resource::new(
        move || revision.get(),
        move |_| async move { requests_awaiting_me().await },
    );
    let mine = Resource::new(
        move || revision.get(),
        move |_| async move { my_requests().await },
    );

    // 題名・申請者にかかる絞り込み（他画面と同じ扱い）。
    let filter = RwSignal::new(String::new());

    view! {
        <div class="split-pane">
            <nav class="pane-list">
                // **5つのボタンでは幅が足りない。** 280px に並べると
                // 見出しが1文字ずつ折り返して読めなかった（実機確認
                // 2026-09-05）。選択欄なら同じことを1行で言える。
                <div class="pane-header">
                    <select
                        class="input"
                        aria-label="表示する内容"
                        on:change=move |event| {
                            opened.set(None);
                            // 一覧から「新規」へ来たときは白紙から（複製の値は持ち越さない）。
                            copying.set(None);
                            pane.set(match event_target_value(&event).as_str() {
                                "mine" => Pane::Mine,
                                "new" => Pane::New,
                                "forms" => Pane::Forms,
                                "delegation" => Pane::Delegation,
                                _ => Pane::Awaiting,
                            });
                        }
                    >
                        <option value="awaiting" selected=move || pane.get() == Pane::Awaiting>
                            "承認待ち"
                            <Suspense fallback=|| ()>
                                {move || awaiting.get().and_then(Result::ok).map(|rows| {
                                    if rows.is_empty() {
                                        String::new()
                                    } else {
                                        format!("（{}）", rows.len())
                                    }
                                })}
                            </Suspense>
                        </option>
                        <option value="mine" selected=move || pane.get() == Pane::Mine>
                            "自分の申請"
                        </option>
                        <option value="new" selected=move || pane.get() == Pane::New>
                            "＋ 申請する"
                        </option>
                        // 様式の入口は管理権限がある人にだけ出す。ただし出し分けは
                        // 補助であって判断ではない。サーバ側で再判定している
                        // （05_non_functional.md §6.3）。
                        // 権限を読むので囲う（`shell/layout.rs` を参照）。
                        <Suspense fallback=|| ()>
                            <Show when=move || may_manage.get()>
                                <option value="forms" selected=move || pane.get() == Pane::Forms>
                                    "様式の管理"
                                </option>
                            </Show>
                        </Suspense>
                        <option value="delegation" selected=move || pane.get() == Pane::Delegation>
                            "委任の設定"
                        </option>
                    </select>

                    <input
                        class="input"
                        type="search"
                        placeholder="🔍 絞り込み"
                        aria-label="申請の絞り込み"
                        prop:value=move || filter.get()
                        on:input=move |event| filter.set(event_target_value(&event))
                    />
                </div>

                // 一覧を出さない面（様式・委任）の判定は `<Suspense>` の**中**で行う。
                // `<Show>` で囲うと、面が切り替わるたびに Suspense が作り直され、
                // 資源の読み取りが囲いの外で起きる警告が出ていた（2026-12-29）。
                <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                    {move || {
                        if matches!(pane.get(), Pane::Forms | Pane::Delegation) {
                            return None;
                        }
                        let loaded = if pane.get() == Pane::Mine { mine.get() } else { awaiting.get() };
                        loaded.map(|result| match result {
                            Err(failure) => view! {
                                <p class="alert alert-error">{readable(&failure)}</p>
                            }.into_any(),
                            Ok(rows) if rows.is_empty() => view! {
                                <p class="muted">
                                    {if pane.get() == Pane::Mine {
                                        "申請はまだありません"
                                    } else {
                                        "承認待ちの申請はありません"
                                    }}
                                </p>
                            }.into_any(),
                            Ok(rows) => view! {
                                <ul class="plain-list">
                                    {rows.into_iter().filter(|row| {
                                        let word = filter.get().trim().to_lowercase();
                                        word.is_empty()
                                            || row.form_name.to_lowercase().contains(&word)
                                            || row.applicant.to_lowercase().contains(&word)
                                    }).map(|row| {
                                        let id = row.request_id.clone();
                                        let stalled = row.stalled_days >= 3
                                            && row.status == "pending";
                                        view! {
                                            <li class:overdue=stalled>
                                                <button
                                                    class="link-button"
                                                    on:click=move |_| {
                                                        pane.set(Pane::Mine);
                                                        opened.set(Some(id.clone()));
                                                    }
                                                >{row.form_name}</button>
                                                <span class="muted">
                                                    "　" {status_label(&row.status)}
                                                    {if row.total_steps > 1 {
                                                        format!("（{}/{}段）", row.current_step, row.total_steps)
                                                    } else {
                                                        String::new()
                                                    }}
                                                    "　" {row.applicant}
                                                    {(stalled).then(|| format!("　⏳{}日", row.stalled_days))}
                                                </span>
                                            </li>
                                        }
                                    }).collect_view()}
                                </ul>
                            }.into_any(),
                        })
                    }}
                </Suspense>
            </nav>

            <section class="pane-main">
                {move || match pane.get() {
                    Pane::Forms => view! { <RequestForms/> }.into_any(),
                    Pane::Delegation => view! { <Delegations/> }.into_any(),
                    Pane::New if opened.get().is_none() => view! {
                        <NewRequest
                            copy_of=copying.get()
                            on_submitted=Callback::new(move |id: String| {
                                copying.set(None);
                                pane.set(Pane::Mine);
                                opened.set(Some(id));
                                revision.update(|value| *value += 1);
                            })
                        />
                    }.into_any(),
                    _ => view! {
                        <RequestDetail
                            request_id=opened.get()
                            on_changed=Callback::new(move |()| {
                                revision.update(|value| *value += 1);
                            })
                            on_duplicate=Callback::new(move |copy: (String, Vec<(String, String)>)| {
                                copying.set(Some(copy));
                                opened.set(None);
                                pane.set(Pane::New);
                            })
                        />
                    }.into_any(),
                }}
            </section>
        </div>
    }
}

/// 状態の表示名.
///
/// **差し戻しは状態ではない**が、一覧では見分けたいので別の言葉を当てる
/// （`design/09_runtime_spec.md` §13.2）。
#[must_use]
pub fn status_label(status: &str) -> &'static str {
    match status {
        "draft" => "下書き",
        "returned" => "差し戻し",
        "approved" => "承認済",
        "rejected" => "却下",
        "withdrawn" => "取り下げ",
        _ => "審査中",
    }
}

/// 段の判断の表示名.
#[must_use]
pub fn decision_label(decision: &str) -> &'static str {
    match decision {
        "approved" => "承認",
        "rejected" => "却下",
        "returned" => "差し戻し",
        "skipped" => "承認者不在のため次の段へ",
        _ => "未決",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_returned_request_reads_apart_from_one_under_way() {
        assert_eq!(status_label("pending"), "審査中");
        assert_eq!(status_label("returned"), "差し戻し");
    }

    #[test]
    fn every_settled_state_reads_in_japanese() {
        assert_eq!(status_label("approved"), "承認済");
        assert_eq!(status_label("rejected"), "却下");
        assert_eq!(status_label("withdrawn"), "取り下げ");
        assert_eq!(status_label("draft"), "下書き");
    }

    #[test]
    fn a_skipped_step_says_why() {
        // 「未決」では、なぜ通ったのか読めない。
        assert_eq!(decision_label("skipped"), "承認者不在のため次の段へ");
        assert_eq!(decision_label("pending"), "未決");
    }

    #[test]
    fn an_unknown_word_does_not_blank_the_screen() {
        assert_eq!(status_label("知らない語"), "審査中");
        assert_eq!(decision_label("知らない語"), "未決");
    }
}
