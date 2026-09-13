//! メンバー検索／ピッカー（S-05）.
//!
//! One component serves every screen that needs to name an organization, a
//! department or a person. What differs per caller — which kinds may be
//! picked, how many, and how far the search reaches — arrives as properties
//! (`design/screen_search.md` §7), so the behaviour stays in one place and
//! each screen only says what it wants.

use leptos::prelude::*;

use crate::components::ListSkeleton;
use crate::server_fns::search::search_members;
use crate::server_fns::views::{kind_icon, PrincipalKind, SearchHit, SearchResults};

/// One thing the caller picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub kind: PrincipalKind,
    pub id: String,
    pub name: String,
    /// The organization the hit was found in, which a caller may need in
    /// order to act on it.
    pub organization_id: String,
}

/// How far the search reaches (`design/screen_search.md` §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerScope {
    /// The searcher's own organizations. `allow_cross` decides whether the
    /// 組織ID field is offered at all.
    Own { allow_cross: bool },
    /// Confined to the named organizations — the case for adding to one
    /// particular organization, or to one person's own organizations.
    Organizations(Vec<String>),
    /// 組織へメンバーを足す場面（S-03）。**部署はその組織のものだけ、ユーザは
    /// 全組織から**選ぶ。
    ///
    /// 両方をその組織に閉じると、まだ所属していない人が候補に出ず、追加が
    /// できない——実機でそうなった（不具合報告 2026-09-12）。全組織まで
    /// 広げるのは、その組織を管理できる人だけ。**判断はサーバがする**
    /// （要望 2026-09-13）。組織IDを明示する越境欄は出さない。
    AddingTo(String),
}

/// The picker, shown as a modal over the calling screen.
#[component]
pub fn MemberPicker(
    /// Heading, e.g. 「メンバーを選択」.
    #[prop(into)]
    title: String,
    /// Which kinds may be picked. Also limits what the search returns, so the
    /// list never offers something the caller cannot accept.
    kinds: Vec<PrincipalKind>,
    /// False for a picker that closes on the first choice (C-05-05 is then
    /// not drawn).
    #[prop(default = true)]
    multiple: bool,
    scope: PickerScope,
    /// Most the caller will take at once, if it has a limit.
    #[prop(optional)]
    limit: Option<usize>,
    on_confirm: Callback<Vec<Selection>>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let cross_id = RwSignal::new(String::new());
    // The organization identifier only takes effect when 検索 is pressed, so
    // typing one does not reach across on every keystroke (E-05-04).
    let cross_submitted = RwSignal::new(String::new());
    let active_kinds = RwSignal::new(kinds.clone());
    let chosen = RwSignal::new(Vec::<Selection>::new());
    let notice = RwSignal::new(Option::<String>::None);
    let highlighted = RwSignal::new(0_usize);

    let allow_cross = matches!(scope, PickerScope::Own { allow_cross: true });
    let scope_ids = StoredValue::new(match &scope {
        PickerScope::Own { .. } | PickerScope::AddingTo(_) => Vec::new(),
        PickerScope::Organizations(ids) => ids.clone(),
    });
    // メンバーを足そうとしている組織（`AddingTo` のときだけ）。
    // 部署をここに閉じ込め、権限があればユーザは全組織へ広げる——
    // 広げてよいかはサーバが決める。
    let adding_to = StoredValue::new(match &scope {
        PickerScope::AddingTo(id) => id.clone(),
        PickerScope::Own { .. } | PickerScope::Organizations(_) => String::new(),
    });
    let offered_kinds = StoredValue::new(kinds);

    // 打鍵のたびに探しに行かない（E-05-01：1文字以上なら **300ms後に** 検索）。
    // 待たずに投げると、10文字の名前で10回の問い合わせが走り、その多くは
    // 誰も見ない結果になる。
    let settled = RwSignal::new(String::new());
    let generation = StoredValue::new(0_u32);
    let type_into = move |value: String| {
        query.set(value.clone());
        highlighted.set(0);
        if value.trim().is_empty() {
            // 空にしたら待たずに初期状態へ戻す（E-05-02）。消す操作を
            // 待たせる理由が無い。
            settled.set(String::new());
            return;
        }
        let mine = generation.get_value() + 1;
        generation.set_value(mine);
        leptos::prelude::set_timeout(
            move || {
                // この予約より後に打たれていたら、こちらはもう古い。
                if generation.get_value() == mine {
                    settled.set(query.get_untracked());
                }
            },
            std::time::Duration::from_millis(300),
        );
    };

    let results = Resource::new(
        move || (settled.get(), active_kinds.get(), cross_submitted.get()),
        move |(query, kinds, cross): (String, Vec<PrincipalKind>, String)| async move {
            if query.trim().is_empty() {
                return Ok(SearchResults::default());
            }
            let kinds = kinds
                .iter()
                .map(|kind| kind.as_str())
                .collect::<Vec<_>>()
                .join(",");
            search_members(
                query,
                kinds,
                scope_ids.get_value().join(","),
                cross,
                adding_to.get_value(),
            )
            .await
        },
    );

    // Every hit currently on screen, in the order they are drawn, so the
    // arrow keys can walk them (E-05-12).
    let visible: Memo<Vec<(String, SearchHit)>> = Memo::new(move |_| {
        results
            .get()
            .and_then(Result::ok)
            .map(|found| {
                found
                    .groups
                    .into_iter()
                    .flat_map(|group| {
                        group
                            .hits
                            .into_iter()
                            .map(move |hit| (group.organization_id.clone(), hit))
                    })
                    .collect()
            })
            .unwrap_or_default()
    });

    let pick = move |organization_id: String, hit: SearchHit| {
        let selection = Selection {
            kind: hit.kind,
            id: hit.id.clone(),
            name: hit.name.clone(),
            organization_id,
        };
        if !multiple {
            on_confirm.run(vec![selection]);
            return;
        }
        // Picking the same thing twice adds nothing (E-05-07).
        if chosen
            .get_untracked()
            .iter()
            .any(|held| held.id == selection.id)
        {
            return;
        }
        if let Some(limit) = limit {
            if chosen.get_untracked().len() >= limit {
                notice.set(Some(format!("一度に選択できるのは{limit}件までです")));
                return;
            }
        }
        notice.set(None);
        chosen.update(|held| held.push(selection));
    };

    let confirm = move |_| {
        let picked = chosen.get_untracked();
        if picked.is_empty() {
            notice.set(Some("選択されていません".to_string()));
            return;
        }
        on_confirm.run(picked);
    };

    // ↑ / ↓ walk the candidates, Enter takes the highlighted one, Esc closes.
    let on_key = move |event: leptos::ev::KeyboardEvent| {
        let rows = visible.get_untracked();
        match crate::components::key_of(&event).as_str() {
            "ArrowDown" if !rows.is_empty() => {
                event.prevent_default();
                highlighted.update(|at| *at = (*at + 1).min(rows.len() - 1));
            }
            "ArrowUp" if !rows.is_empty() => {
                event.prevent_default();
                highlighted.update(|at| *at = at.saturating_sub(1));
            }
            "Enter" => {
                if let Some((organization, hit)) = rows.get(highlighted.get_untracked()).cloned() {
                    event.prevent_default();
                    pick(organization, hit);
                }
            }
            "Escape" => on_cancel.run(()),
            _ => {}
        }
    };

    view! {
        <div class="modal-overlay" role="presentation" on:click=move |_| on_cancel.run(())>
            <div
                class="modal picker"
                role="dialog"
                aria-modal="true"
                on:click=|event| event.stop_propagation()
                on:keydown=on_key
            >
                <div style="display: flex; align-items: center; gap: var(--space-md)">
                    <h2 class="section-heading" style="margin: 0; flex: 1">
                        {title}
                    </h2>
                    <button
                        class="btn btn-icon"
                        aria-label="閉じる"
                        on:click=move |_| on_cancel.run(())
                    >
                        "✕"
                    </button>
                </div>

                <div class="field">
                    <input
                        class="input"
                        type="search"
                        placeholder="名前・ID・メールアドレス・付加情報"
                        aria-label="検索"
                        autofocus
                        prop:value=move || query.get()
                        on:input=move |event| type_into(event_target_value(&event))
                    />
                </div>

                <Show when=move || { offered_kinds.get_value().len() > 1 }>
                    <div
                        class="field"
                        style="flex-direction: row; align-items: center; gap: var(--space-md)"
                        role="group"
                        aria-label="対象の種別"
                    >
                        <span class="caption">"対象:"</span>
                        {offered_kinds
                            .get_value()
                            .into_iter()
                            .map(|kind| {
                                let checked = move || active_kinds.get().contains(&kind);
                                view! {
                                    <label class="checkbox">
                                        <input
                                            type="checkbox"
                                            prop:checked=checked
                                            on:change=move |_| {
                                                active_kinds
                                                    .update(|held| {
                                                        if let Some(at)
                                                            = held.iter().position(|value| *value == kind)
                                                        {
                                                            held.remove(at);
                                                        } else {
                                                            held.push(kind);
                                                        }
                                                    });
                                            }
                                        />
                                        <span>{kind.label()}</span>
                                    </label>
                                }
                            })
                            .collect_view()}
                    </div>
                </Show>

                // 越境検索は、相手の組織IDを明示したときにだけ行う
                // （08_authz §10）。許されない呼び出し元では欄自体を出さない。
                <Show when=move || allow_cross>
                    <div class="input-with-affix" style="margin-bottom: var(--space-md)">
                        <input
                            class="input mono"
                            placeholder="他組織を検索: 組織ID"
                            aria-label="他組織の組織ID"
                            prop:value=move || cross_id.get()
                            on:input=move |event| cross_id.set(event_target_value(&event))
                        />
                        <button
                            class="btn btn-secondary"
                            on:click=move |_| {
                                let value = cross_id.get_untracked().trim().to_string();
                                if value.is_empty() {
                                    notice.set(Some("組織IDを入力してください".to_string()));
                                    return;
                                }
                                notice.set(None);
                                cross_submitted.set(value);
                            }
                        >
                            "検索"
                        </button>
                    </div>
                </Show>

                <div class="picker-results">
                    <Show
                        when=move || !query.get().trim().is_empty()
                        fallback=|| {
                            view! {
                                <p class="muted">"名前またはIDを入力して検索してください"</p>
                            }
                        }
                    >
                        <Suspense fallback=|| view! { <ListSkeleton rows=4 /> }>
                            {move || results.get().map(|__loaded| {
                                match __loaded {
                                    Ok(found) => {
                                        view! {
                                            <ResultList
                                                found=found
                                                allow_cross=allow_cross
                                                highlighted=highlighted
                                                visible=visible
                                                on_pick=Callback::new(move |
                                                    (organization, hit): (String, SearchHit)|
                                                {
                                                    pick(organization, hit)
                                                })
                                            />
                                        }
                                            .into_any()
                                    }
                                    Err(_) => {
                                        view! {
                                            <p class="alert alert-error">
                                                "検索に失敗しました。時間をおいて再試行してください"
                                            </p>
                                        }
                                            .into_any()
                                    }
                                }
                            })}
                        </Suspense>
                    </Show>
                </div>

                <Show when=move || multiple && !chosen.get().is_empty()>
                    <div class="chip-row">
                        <span class="caption">"選択中:"</span>
                        <For
                            each=move || chosen.get()
                            key=|selection| selection.id.clone()
                            let:selection
                        >
                            {
                                let id = selection.id.clone();
                                view! {
                                    <span class="chip">
                                        <span aria-hidden="true">{kind_icon(selection.kind)}</span>
                                        <span>{selection.name.clone()}</span>
                                        <button
                                            class="btn btn-text"
                                            style="padding: 0"
                                            aria-label=format!("{} の選択を解除", selection.name)
                                            on:click=move |_| {
                                                let id = id.clone();
                                                chosen.update(|held| held.retain(|kept| kept.id != id));
                                            }
                                        >
                                            "✕"
                                        </button>
                                    </span>
                                }
                            }
                        </For>
                    </div>
                </Show>

                <Show when=move || notice.get().is_some()>
                    <p class="field-error">{move || notice.get().unwrap_or_default()}</p>
                </Show>

                <div class="modal-actions">
                    <button class="btn btn-secondary" on:click=move |_| on_cancel.run(())>
                        "キャンセル"
                    </button>
                    <Show when=move || multiple>
                        <button class="btn btn-primary" on:click=confirm>
                            "追加"
                        </button>
                    </Show>
                </div>
            </div>
        </div>
    }
}

/// The hits, grouped by the organization they were found in.
#[component]
fn ResultList(
    found: SearchResults,
    allow_cross: bool,
    highlighted: RwSignal<usize>,
    visible: Memo<Vec<(String, SearchHit)>>,
    on_pick: Callback<(String, SearchHit)>,
) -> impl IntoView {
    let empty = found.groups.is_empty();
    let error = found.cross_organization_error.clone();
    let had_error = error.is_some();

    view! {
        {found
            .groups
            .into_iter()
            .map(|group| {
                let organization_id = group.organization_id.clone();
                let heading = if group.is_own {
                    format!("{}（自組織）", group.organization_name)
                } else {
                    format!("{}（他組織）", group.organization_name)
                };
                view! {
                    <h3 class="caption" style="margin: var(--space-md) 0 var(--space-xs)">
                        {heading}
                    </h3>
                    <ul class="list" style="overflow: visible">
                        {group
                            .hits
                            .into_iter()
                            .map(|hit| {
                                let organization_id = organization_id.clone();
                                let row = hit.clone();
                                let position = visible
                                    .get_untracked()
                                    .iter()
                                    .position(|(_, candidate)| {
                                        candidate.id == hit.id && candidate.kind == hit.kind
                                    })
                                    .unwrap_or(usize::MAX);
                                view! {
                                    <li
                                        class="list-row"
                                        class:list-row-selected=move || {
                                            highlighted.get() == position
                                        }
                                        role="button"
                                        tabindex="0"
                                        on:click=move |_| {
                                            on_pick.run((organization_id.clone(), row.clone()))
                                        }
                                    >
                                        <span aria-hidden="true">{kind_icon(hit.kind)}</span>
                                        <span style="flex: 1">{hit.name.clone()}</span>
                                        {hit
                                            .detail
                                            .clone()
                                            .map(|detail| view! { <span class="caption">{detail}</span> })}
                                        <span class="caption mono">{hit.id.clone()}</span>
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
            })
            .collect_view()}

        <Show when=move || empty && !had_error>
            <p class="muted">"該当するユーザ・部署が見つかりません"</p>
            <Show when=move || allow_cross>
                <p class="caption">"他組織を検索するには組織IDを入力してください"</p>
            </Show>
        </Show>

        {error.map(|message| view! { <p class="alert alert-error">{message}</p> })}
    }
}
