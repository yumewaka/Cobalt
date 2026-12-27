//! 監査ログ（S-15）.
//!
//! The screen offers no way to change or remove a record (E-15-07). That is
//! not an omission: a log that its readers can edit is not evidence of
//! anything, so there is deliberately no button for it here.
//!
//! Every filter re-reads from the server rather than narrowing what is already
//! on screen — the table is one page of up to five million records, and
//! filtering the visible fifty would answer a different question than the one
//! being asked.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton};
use crate::pages::admin::readable;
use crate::server_fns::audit::{search_audit_logs, AUDIT_PAGE};
use crate::server_fns::views::{AuditFeed, AuditRow};

/// The categories of C-15-03, in the order §3 lists them.
const CATEGORIES: [(&str, &str); 9] = [
    ("", "すべて"),
    ("login", "ログイン"),
    ("organization", "組織"),
    ("department", "部署"),
    ("user", "ユーザ"),
    ("permission", "権限変更"),
    ("file", "ファイル操作"),
    ("system_setting", "システム設定"),
    ("backup", "バックアップ"),
];

/// The outcomes of C-15-04.
const RESULTS: [(&str, &str); 3] = [("", "すべて"), ("success", "成功"), ("failure", "失敗")];

/// S-15.
#[component]
pub fn AuditPage() -> impl IntoView {
    // 既定は直近7日間（C-15-01）。
    let today = chrono::Utc::now().date_naive();
    let from = RwSignal::new(
        (today - chrono::Duration::days(7))
            .format("%Y-%m-%d")
            .to_string(),
    );
    let to = RwSignal::new(today.format("%Y-%m-%d").to_string());
    let actor = RwSignal::new(String::new());
    let category = RwSignal::new(String::new());
    let result = RwSignal::new(String::new());
    let target = RwSignal::new(String::new());
    let page = RwSignal::new(0_u32);
    let chosen = RwSignal::new(Option::<AuditRow>::None);

    let feed = Resource::new(
        move || {
            (
                from.get(),
                to.get(),
                actor.get(),
                category.get(),
                result.get(),
                target.get(),
                page.get(),
            )
        },
        |(from, to, actor, category, result, target, page)| async move {
            search_audit_logs(from, to, actor, category, result, target, page).await
        },
    );

    // 絞り込みを変えたら1ページ目に戻す。3ページ目のまま条件を変えると、
    // 該当が少ないときに空の画面だけが出る。
    let refilter = move || page.set(0);

    let export_href = move || {
        let query = [
            ("from", from.get()),
            ("to", to.get()),
            ("actor", actor.get()),
            ("category", category.get()),
            ("result", result.get()),
            ("target", target.get()),
        ]
        .into_iter()
        .map(|(name, value)| format!("{name}={}", urlencode(&value)))
        .collect::<Vec<_>>()
        .join("&");
        format!("/audit/export?{query}")
    };

    view! {
        <main class="pane-main audit-page">
            <crate::pages::admin::AdminTabs current="audit" />
            <header class="main-header">
                <h2>"監査ログ"</h2>
                // 資源の読み取りは囲いの中で起きなければならない。外だと
                // ブラウザは頁と一緒に届いた値を見ず、書き出しリンクが
                // 消えて水和がそこで止まる（`shell/layout.rs` を参照）。
                <Suspense fallback=|| ()>
                {move || {
                    let feed = feed.get().and_then(Result::ok);
                    let blocked = feed.as_ref().is_some_and(|f| f.too_many_to_export);
                    view! {
                        <a
                            class="btn btn-secondary"
                            class:disabled-link=blocked
                            href=move || if blocked { String::new() } else { export_href() }
                            download="cobalt_audit.csv"
                            title=if blocked {
                                "書き出せる件数の上限を超えています。期間を狭めてください"
                            } else {
                                "現在の絞り込み結果を CSV で書き出します"
                            }
                        >
                            "⬇ 書き出し"
                        </a>
                    }
                }}
                </Suspense>
            </header>

            <div class="audit-filters">
                <label class="field-inline">
                    "期間"
                    <input
                        class="input input-narrow"
                        type="date"
                        aria-label="開始日"
                        prop:value=move || from.get()
                        on:change=move |event| {
                            from.set(event_target_value(&event));
                            refilter();
                        }
                    />
                    "〜"
                    <input
                        class="input input-narrow"
                        type="date"
                        aria-label="終了日"
                        prop:value=move || to.get()
                        on:change=move |event| {
                            to.set(event_target_value(&event));
                            refilter();
                        }
                    />
                </label>
                <input
                    class="input input-narrow"
                    placeholder="操作者"
                    aria-label="操作者で絞り込む"
                    prop:value=move || actor.get()
                    on:change=move |event| {
                        actor.set(event_target_value(&event));
                        refilter();
                    }
                />
                <select
                    class="input input-narrow"
                    aria-label="種別"
                    on:change=move |event| {
                        category.set(event_target_value(&event));
                        refilter();
                    }
                >
                    {CATEGORIES
                        .into_iter()
                        .map(|(word, label)| {
                            view! {
                                <option value=word selected=move || category.get() == word>
                                    {label}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
                <select
                    class="input input-narrow"
                    aria-label="結果"
                    on:change=move |event| {
                        result.set(event_target_value(&event));
                        refilter();
                    }
                >
                    {RESULTS
                        .into_iter()
                        .map(|(word, label)| {
                            view! {
                                <option value=word selected=move || result.get() == word>
                                    {label}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
                <input
                    class="input input-narrow"
                    placeholder="対象"
                    aria-label="対象で絞り込む"
                    prop:value=move || target.get()
                    on:change=move |event| {
                        target.set(event_target_value(&event));
                        refilter();
                    }
                />
            </div>

            <Suspense fallback=|| view! { <ListSkeleton rows=10 /> }>
                {move || feed.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => {
                            view! { <Table feed=loaded chosen=chosen page=page /> }.into_any()
                        }
                        // 「管理者」組織でなければ、ここで共通の権限なし表示になる。
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>

            <Detail chosen=chosen />
        </main>
    }
}

/// The table and its pager (C-15-06).
#[component]
fn Table(
    feed: AuditFeed,
    chosen: RwSignal<Option<AuditRow>>,
    page: RwSignal<u32>,
) -> impl IntoView {
    if feed.rows.is_empty() {
        return view! { <p class="muted audit-empty">"該当する記録がありません"</p> }.into_any();
    }
    let total = feed.total;
    let shown = feed.rows.len();
    let first = page.get_untracked() as usize * AUDIT_PAGE + 1;

    view! {
        <table class="audit-table">
            <thead>
                <tr>
                    <th scope="col">"日時"</th>
                    <th scope="col">"操作者"</th>
                    <th scope="col">"種別"</th>
                    <th scope="col">"対象"</th>
                    <th scope="col">"結果"</th>
                </tr>
            </thead>
            <tbody>
                {feed
                    .rows
                    .into_iter()
                    .map(|row| {
                        let held = StoredValue::new(row.clone());
                        let picked = {
                            let id = row.entry_id.clone();
                            move || {
                                chosen
                                    .get()
                                    .is_some_and(|current| current.entry_id == id)
                            }
                        };
                        let failed = row.result == "失敗";
                        view! {
                            <tr
                                class="audit-row"
                                class:selected=picked
                                class:failed=failed
                                on:click=move |_| chosen.set(Some(held.get_value()))
                            >
                                <td>{short_time(&row.occurred_at)}</td>
                                <td>{row.actor_label.clone()}</td>
                                <td>{row.category.clone()}</td>
                                <td>{if row.target_label.is_empty() {
                                    "-".to_string()
                                } else {
                                    row.target_label.clone()
                                }}</td>
                                <td>{row.result.clone()}</td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>

        <div class="audit-pager">
            <button
                class="btn btn-text"
                prop:disabled=move || page.get() == 0
                on:click=move |_| page.update(|at| *at = at.saturating_sub(1))
            >
                "◀ 前へ"
            </button>
            <span class="caption muted">
                {format!("{first}〜{}件 / {total}件", first + shown - 1)}
            </span>
            // **閉包の本体は `{}` で包む。** 裸の `>=` は `view!` がタグの
            // 閉じ `>` と読み、残りの `= total on:click=…` が本文として画面に
            // 出る（実機 2026-12-25：ページ送りの脇にコードの断片が見えていた）。
            // `cargo check` も clippy も通る——正しい Rust ではあるため。
            <button
                class="btn btn-text"
                prop:disabled=move || { (page.get() as usize + 1) * AUDIT_PAGE >= total }
                on:click=move |_| page.update(|at| *at += 1)
            >
                "次へ ▶"
            </button>
        </div>
    }
    .into_any()
}

/// The detail of whichever row was clicked (C-15-07).
#[component]
fn Detail(chosen: RwSignal<Option<AuditRow>>) -> impl IntoView {
    view! {
        <section class="audit-detail">
            {move || match chosen.get() {
                None => {
                    view! { <p class="muted caption">"行を選択すると詳細を表示します"</p> }
                        .into_any()
                }
                Some(row) => {
                    view! {
                        <h3 class="section-heading">
                            {short_time(&row.occurred_at)} " " {row.category.clone()}
                            " / " {row.action.clone()}
                        </h3>
                        <dl class="audit-fields">
                            <dt>"操作者"</dt>
                            <dd>
                                {row.actor_label.clone()}
                                <Show when={
                                    let id = row.actor_id.clone();
                                    move || !id.is_empty()
                                }>
                                    <span class="caption muted">
                                        "（" {row.actor_id.clone()} "）"
                                    </span>
                                </Show>
                            </dd>
                            <dt>"接続元"</dt>
                            <dd>{if row.remote_addr.is_empty() {
                                "-".to_string()
                            } else {
                                row.remote_addr.clone()
                            }}</dd>
                            <dt>"対象"</dt>
                            <dd>
                                {if row.target_label.is_empty() {
                                    "-".to_string()
                                } else {
                                    row.target_label.clone()
                                }}
                                <Show when={
                                    let id = row.target_id.clone();
                                    move || !id.is_empty()
                                }>
                                    <span class="caption muted">
                                        "（" {row.target_id.clone()} "）"
                                    </span>
                                </Show>
                            </dd>
                            <dt>"結果"</dt>
                            <dd>{row.result.clone()}</dd>
                            <Show when={
                                let detail = row.detail.clone();
                                move || !detail.is_empty()
                            }>
                                <dt>"内容"</dt>
                                <dd>{row.detail.clone()}</dd>
                            </Show>
                        </dl>
                    }
                        .into_any()
                }
            }}
        </section>
    }
}

/// 「08-08 11:42」 as the table shows it.
pub fn short_time(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|at| at.format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| raw.to_string())
}

/// Percent-encode a query value.
///
/// Written out rather than pulled in: the values are dates, names and
/// identifiers, and one small function is cheaper than a dependency.
pub fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_shows_a_short_stamp() {
        assert_eq!(short_time("2026-08-08T11:42:00Z"), "08-08 11:42");
        assert_eq!(short_time("いつか"), "いつか");
    }

    #[test]
    fn a_query_value_is_escaped() {
        assert_eq!(urlencode("2026-08-01"), "2026-08-01");
        assert_eq!(
            urlencode("佐藤 太郎"),
            "%E4%BD%90%E8%97%A4%20%E5%A4%AA%E9%83%8E"
        );
        assert_eq!(urlencode("a&b=c"), "a%26b%3Dc");
    }

    #[test]
    fn an_ampersand_cannot_add_a_parameter() {
        // 書き出しの経路に載せる値なので、ここが漏れると条件を差し替えられる。
        assert!(!urlencode("x&category=login").contains('&'));
        assert!(!urlencode("x&category=login").contains('='));
    }

    #[test]
    fn every_category_of_the_specification_is_offered() {
        // §3 の7種別＋「すべて」。組織と部署は表では1行だが、記録上は別種別。
        assert_eq!(CATEGORIES.len(), 9);
        assert_eq!(CATEGORIES[0].0, "", "先頭は「すべて」");
    }
}
