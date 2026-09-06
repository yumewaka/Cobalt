//! ノード選択ダイアログ（S-07-4）.
//!
//! The other screens need to name a place in the storage without becoming the
//! storage screen: mail saves an attachment into a directory, a wiki page
//! links to a file (`design/screen_storage.md` §7.0). They open this.
//!
//! What may be chosen differs per caller, so it arrives as a property; a node
//! that does not qualify is still shown, greyed, rather than hidden — seeing
//! the shape of the tree is part of choosing a place in it.

use leptos::prelude::*;

use crate::components::{ListSkeleton, Modal};
use crate::pages::admin::readable;
use crate::server_fns::storage::{get_directory, get_storage_branch, get_storage_roots};
use crate::server_fns::views::StorageTreeNode;

/// What the caller is after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeChoice {
    /// A directory to put something in; only one the caller may write to
    /// counts (§7.0).
    WritableDirectory,
    /// A file to point at; anything visible counts.
    File,
}

/// What was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenNode {
    pub id: String,
    pub name: String,
}

/// The dialog.
#[component]
pub fn NodePicker(
    /// Heading, e.g. 「保存先を選択」.
    #[prop(into)]
    title: String,
    choice: NodeChoice,
    on_confirm: Callback<ChosenNode>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    // Which directory is open, and what inside it is currently picked.
    let open_directory = RwSignal::new(Option::<String>::None);
    let chosen = RwSignal::new(Option::<ChosenNode>::None);
    let notice = RwSignal::new(Option::<String>::None);
    let roots = Resource::new(|| (), |()| get_storage_roots(false));

    let confirm = move |_| {
        let Some(picked) = chosen.get_untracked() else {
            notice.set(Some(match choice {
                NodeChoice::WritableDirectory => "保存できる場所を選択してください".to_string(),
                NodeChoice::File => "ファイルを選択してください".to_string(),
            }));
            return;
        };
        on_confirm.run(picked);
    };

    view! {
        <Modal title=title on_close=on_cancel>
            <div class="picker-results">
                <Suspense fallback=|| view! { <ListSkeleton rows=4 /> }>
                    {move || roots.get().map(|__loaded| {
                        match __loaded {
                            Ok(nodes) => {
                                view! {
                                    <ul class="list" style="overflow: visible">
                                        {nodes
                                            .into_iter()
                                            .map(|node| {
                                                view! {
                                                    <PickerBranch
                                                        node=node
                                                        depth=0
                                                        choice=choice
                                                        open_directory=open_directory
                                                        chosen=chosen
                                                    />
                                                }
                                            })
                                            .collect_view()}
                                    </ul>
                                }
                                    .into_any()
                            }
                            Err(error) => {
                                view! { <p class="alert alert-error">{readable(&error)}</p> }
                                    .into_any()
                            }
                        }
                    })}
                </Suspense>
            </div>

            <p class="caption">
                {move || match chosen.get() {
                    Some(picked) => format!("選択中: {}", picked.name),
                    None => "選択されていません".to_string(),
                }}
            </p>
            <Show when=move || notice.get().is_some()>
                <p class="field-error">{move || notice.get().unwrap_or_default()}</p>
            </Show>

            <div class="modal-actions">
                <button class="btn btn-secondary" on:click=move |_| on_cancel.run(())>
                    "キャンセル"
                </button>
                <button class="btn btn-primary" on:click=confirm>
                    "選択"
                </button>
            </div>
        </Modal>
    }
}

/// One directory in the dialog's tree, with its contents on demand.
#[component]
fn PickerBranch(
    node: StorageTreeNode,
    depth: usize,
    choice: NodeChoice,
    open_directory: RwSignal<Option<String>>,
    chosen: RwSignal<Option<ChosenNode>>,
) -> AnyView {
    let id = StoredValue::new(node.id.clone());
    let name = StoredValue::new(node.name.clone());
    let is_open = Memo::new(move |_| open_directory.get().as_deref() == Some(&id.get_value()));
    let selectable = match choice {
        NodeChoice::WritableDirectory => node.can_write,
        NodeChoice::File => false,
    };
    let is_chosen = Memo::new(move |_| {
        chosen
            .get()
            .is_some_and(|picked| picked.id == id.get_value())
    });

    // Directories always; files too when the caller wants one.
    let contents = Resource::new(
        move || (id.get_value(), is_open.get()),
        move |(id, open)| async move {
            if !open {
                return Ok((Vec::new(), Vec::new()));
            }
            let branches = get_storage_branch(id.clone()).await?;
            let files = match choice {
                NodeChoice::File => get_directory(Some(id))
                    .await?
                    .map(|directory| directory.rows)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|row| !row.is_directory)
                    .collect(),
                NodeChoice::WritableDirectory => Vec::new(),
            };
            Ok::<_, ServerFnError>((branches, files))
        },
    );

    let indent = format!("padding-left: calc(var(--space-sm) + {depth} * var(--space-md))");

    view! {
        <li>
            <div
                class="list-row"
                class:list-row-selected=move || is_chosen.get()
                // 選べないノードは薄く見せる（C-07-14）。
                class:muted=move || !selectable
                style=indent
                role="button"
                tabindex="0"
                on:click=move |_| {
                    open_directory.set(Some(id.get_value()));
                    if selectable {
                        chosen
                            .set(Some(ChosenNode {
                                id: id.get_value(),
                                name: name.get_value(),
                            }));
                    }
                }
            >
                <span aria-hidden="true">{move || if is_open.get() { "▾" } else { "▸" }}</span>
                <span aria-hidden="true">"📁"</span>
                <span>{node.name.clone()}</span>
            </div>

            <Show when=move || is_open.get()>
                <Suspense fallback=|| view! { <ListSkeleton rows=1 /> }>
                    {move || contents.get().map(|__loaded| {
                        let (branches, files) = __loaded.unwrap_or_default();
                        view! {
                            <ul class="list" style="overflow: visible">
                                {branches
                                    .into_iter()
                                    .map(|child| {
                                        view! {
                                            <PickerBranch
                                                node=child
                                                depth=depth + 1
                                                choice=choice
                                                open_directory=open_directory
                                                chosen=chosen
                                            />
                                        }
                                    })
                                    .collect_view()}
                                {files
                                    .into_iter()
                                    .map(|file| {
                                        let file_id = file.id.clone();
                                        let file_name = file.name.clone();
                                        let picked = Memo::new({
                                            let file_id = file_id.clone();
                                            move |_| {
                                                chosen
                                                    .get()
                                                    .is_some_and(|held| held.id == file_id)
                                            }
                                        });
                                        view! {
                                            <li
                                                class="list-row"
                                                class:list-row-selected=move || picked.get()
                                                style=format!(
                                                    "padding-left: calc(var(--space-sm) + {} * var(--space-md))",
                                                    depth + 1,
                                                )
                                                role="button"
                                                tabindex="0"
                                                on:click=move |_| {
                                                    chosen
                                                        .set(Some(ChosenNode {
                                                            id: file_id.clone(),
                                                            name: file_name.clone(),
                                                        }));
                                                }
                                            >
                                                <span style="width: 1em"></span>
                                                <span aria-hidden="true">"📄"</span>
                                                <span>{file.name.clone()}</span>
                                            </li>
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
