//! The directory tree, pane 2 of S-07 (C-07-01).
//!
//! Only what the viewer may see is in it: the root is never shown, and neither
//! are the chat-attachment and 個人用 containers
//! (`design/08_authz.md` §5.4). Branches load as they are opened, so a deep
//! tree costs nothing until it is explored.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton};
use crate::pages::admin::readable;
use crate::pages::storage::{use_open_branches, use_show_all};
use crate::server_fns::storage::{get_storage_branch, get_storage_roots};
use crate::server_fns::views::StorageTreeNode;

/// The tree.
#[component]
pub fn StorageTree(
    /// The directory currently open in pane 3.
    current: RwSignal<Option<String>>,
    /// Bumped by the listing after a change, so the tree refetches with it.
    revision: RwSignal<u32>,
    /// Whether the viewer may turn on 「全組織を表示」 (C-07-13).
    can_show_all: Signal<bool>,
) -> impl IntoView {
    let show_all = use_show_all();
    let roots = Resource::new(
        move || (show_all.0.get(), revision.get()),
        |(all, _)| async move { get_storage_roots(all).await },
    );

    view! {
        // **枝分かれにしない。** どちらの枝かでサーバとブラウザが食い違うと、
        // 水和はその位置で組み立てをやめ、画面ぜんたいが動かなくなる。出す/
        // 出さないは属性で決め、節点の形は常に同じにする。
        //
        // 使ってよいかの判断はサーバ側にある（越境の一覧は権限の無い相手には
        // 返さない）。画面は補助である（`05_non_functional.md` §6.3）。
        // 見せてよいかを読むので囲う（`shell/layout.rs` を参照）。ここには
        // 資源を持つ部品が無いので、作り直されても害が無い。
        //
        // 読み取りは**属性ではなく子**に置く。`hidden=` の中で読んでいた
        // ときだけ、この囲いが時々解決せず応答が終わらなかった（実測
        // 2026-08-29）。
        <Suspense fallback=|| ()>
            {move || {
                can_show_all
                    .get()
                    .then(|| {
                        view! {
                            <div class="list-filter">
                                <label class="checkbox">
                                    <input
                                        type="checkbox"
                                        prop:checked=move || show_all.0.get()
                                        on:change=move |event| {
                                            show_all.0.set(event_target_checked(&event))
                                        }
                                    />
                                    <span>"全組織を表示"</span>
                                </label>
                            </div>
                        }
                    })
            }}
        </Suspense>

        <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
            // **`.get()` で読む。** 頁は揃ってから一度に描かれるので、値は
            // HTML と一緒に届いており、ここは即座に答えられる。`.await` に
            // すると最初の組み立てで解決できず、「まだ無い」側を選んで
            // 出来上がった一覧と食い違う（実機確認 2026-08-27）。
            {move || roots.get().map(|loaded| {
                match loaded {
                    Ok(nodes) if nodes.is_empty() => {
                        view! { <p class="muted" style="padding: var(--space-md)">
                            "表示できるものがありません"
                        </p> }
                            .into_any()
                    }
                    Ok(nodes) => {
                        view! {
                            <ul class="list">
                                {nodes
                                    .into_iter()
                                    .map(|node| {
                                        view! {
                                            <TreeBranch
                                                node=node
                                                depth=0
                                                current=current
                                                revision=revision
                                            />
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// One directory in the tree, with its children loaded on demand.
///
/// The return type is written out because the component renders itself.
#[component]
fn TreeBranch(
    node: StorageTreeNode,
    depth: usize,
    current: RwSignal<Option<String>>,
    revision: RwSignal<u32>,
) -> AnyView {
    let branches = use_open_branches();
    let id = StoredValue::new(node.id.clone());
    let has_children = node.has_children;
    let is_open = Memo::new(move |_| branches.is_open(&id.get_value()));
    let is_current = Memo::new(move |_| current.get().as_deref() == Some(&id.get_value()));

    let children = Resource::new(
        move || (id.get_value(), is_open.get(), revision.get()),
        |(id, open, _)| async move {
            if !open {
                return Ok(Vec::new());
            }
            get_storage_branch(id).await
        },
    );

    let indent = format!("padding-left: calc(var(--space-sm) + {depth} * var(--space-md))");

    view! {
        <li>
            <div
                class="list-row"
                class:list-row-selected=move || is_current.get()
                style=indent
                role="button"
                tabindex="0"
                on:click=move |_| {
                    let id = id.get_value();
                    branches.open(&id);
                    current.set(Some(id));
                }
            >
                <Show
                    when=move || has_children
                    fallback=|| view! { <span style="width: 1em"></span> }
                >
                    <button
                        class="btn btn-text"
                        style="padding: 0"
                        aria-label="開閉"
                        on:click=move |event: leptos::ev::MouseEvent| {
                            event.stop_propagation();
                            branches.toggle(&id.get_value());
                        }
                    >
                        {move || if is_open.get() { "▾" } else { "▸" }}
                    </button>
                </Show>
                <span aria-hidden="true">"📁"</span>
                <span>{node.name.clone()}</span>
            </div>

            <Show when=move || is_open.get()>
                <Suspense fallback=|| view! { <ListSkeleton rows=1 /> }>
                    // 同上。
                    {move || children.get().map(|loaded| {
                        let found = loaded.unwrap_or_default();
                        view! {
                            <ul class="list" style="overflow: visible">
                                {found
                                    .into_iter()
                                    .map(|child| {
                                        view! {
                                            <TreeBranch
                                                node=child
                                                depth=depth + 1
                                                current=current
                                                revision=revision
                                            />
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                    })}
                </Suspense>
            </Show>
        </li>
    }
    .into_any()
}
