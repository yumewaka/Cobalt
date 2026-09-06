//! ファイル一覧（S-07-1）.
//!
//! Pane 2 is the directory tree, pane 3 the contents of whatever is open.
//! Every control that changes something is drawn only where the viewer may in
//! fact change it (`design/screen_storage.md` §3, 参照権限のみ).

use leptos::prelude::*;

use crate::components::{ConfirmDialog, EmptyState, ErrorState, ListSkeleton, Modal, Toasts};
use crate::pages::admin::readable;
use crate::pages::storage::acl::AclDialog;
use crate::pages::storage::editor::TextEditor;
use crate::pages::storage::tree::StorageTree;
use crate::server_fns::storage::{
    create_storage_directory, delete_storage_nodes, get_directory, get_storage_roots,
    rename_storage_node,
};
use crate::server_fns::views::{DirectoryView, StorageRow};
use crate::shell::use_current_user;

/// S-07.
#[component]
pub fn StoragePage() -> impl IntoView {
    let current = RwSignal::new(Option::<String>::None);
    let revision = RwSignal::new(0_u32);
    let editing = RwSignal::new(Option::<String>::None);
    let acl_for = RwSignal::new(Option::<String>::None);
    let user = use_current_user();

    // Start in the first place the viewer can see, so the screen is never
    // blank for someone who does have somewhere to be. The fallback is applied
    // while rendering rather than from an effect, so the server-drawn page
    // already shows that directory instead of an empty state that then flips.
    let roots = Resource::new(|| (), |()| get_storage_roots(false));
    // Once the page is live, record the choice so the tree can mark it.
    Effect::new(move |_| {
        if current.get_untracked().is_some() {
            return;
        }
        if let Some(Ok(found)) = roots.get() {
            if let Some(first) = found.first() {
                current.set(Some(first.id.clone()));
            }
        }
    });

    // 画面の材料。**部品はここで一度だけ組み立て、以降は中身だけが動く。**
    // 閉包の中で組み立て直すと、その部品の資源が新しい通し番号を取り、
    // 1度しか組み立てないブラウザとずれる（`design/HANDOFF.md` 2026-08-27）。
    //
    // **`Memo` ではなく `Signal::derive` を使う。** `Memo` は自分の中で計算
    // するので、`<Suspense>` の中から読んでも読み取り自体は囲いの外で起き、
    // ブラウザが値を見ない（同 2026-08-29）。
    let signed_in = Signal::derive(move || user.get().and_then(|held| held.ok().flatten()));
    let can_show_all = Signal::derive(move || {
        signed_in
            .get()
            .is_some_and(|current| current.is_system_admin)
    });
    let self_id = Signal::derive(move || {
        signed_in
            .get()
            .map(|current| current.user_id.as_str().to_string())
            .unwrap_or_default()
    });
    // 3枚目の窓。編集中は編集器が受け持ち、そうでなければ一覧が受け持つ。
    // どちらも**素の信号だけ**で決まる——資源から導いた値をここに混ぜると、
    // それが資源の鍵になり、鍵は記憶されるので読み取りが囲いの外へ逃げる。
    // 「どこも開いていないなら、見える最初の場所」の判断はサーバにある。
    let editing_now = Signal::derive(move || editing.get());
    let listing_open = Signal::derive(move || editing.get().is_none());

    view! {
        <aside class="pane-list">
            <StorageTree current=current revision=revision can_show_all=can_show_all />
        </aside>

        <main class="pane-main">
            <TextEditor
                node_id=editing_now
                revision=revision
                on_close=Callback::new(move |()| editing.set(None))
            />
            <DirectoryPane
                open=listing_open
                node_id=current
                current=current
                revision=revision
                editing=editing
                acl_for=acl_for
            />
        </main>

        <AclDialog node_id=acl_for self_user_id=self_id revision=revision />
    }
}

/// The contents of one directory.
#[component]
fn DirectoryPane(
    /// Whether the listing has the pane at all (the editor takes it over).
    open: Signal<bool>,
    /// Which directory. Nothing means 「まだ決めていない」, and the server
    /// answers with the first place the viewer can see.
    node_id: RwSignal<Option<String>>,
    current: RwSignal<Option<String>>,
    revision: RwSignal<u32>,
    editing: RwSignal<Option<String>>,
    acl_for: RwSignal<Option<String>>,
) -> impl IntoView {
    let directory = Resource::new(
        move || (open.get(), node_id.get(), revision.get()),
        |(open, id, _)| async move {
            if open {
                get_directory(id).await
            } else {
                Ok(None)
            }
        },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || directory.get().map(|__loaded| {
                match __loaded {
                    // 開いていないか、そもそも見える場所が無い。
                    Ok(None) if !open.get() => ().into_any(),
                    Ok(None) => {
                        view! {
                            <div class="state-block">
                                <p>"表示できるファイルがありません"</p>
                            </div>
                        }
                            .into_any()
                    }
                    Ok(Some(view)) => {
                        view! {
                            <DirectoryContents
                                directory=view
                                current=current
                                revision=revision
                                editing=editing
                                acl_for=acl_for
                            />
                        }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The listing, its toolbar and its row actions.
#[component]
fn DirectoryContents(
    directory: DirectoryView,
    current: RwSignal<Option<String>>,
    revision: RwSignal<u32>,
    editing: RwSignal<Option<String>>,
    acl_for: RwSignal<Option<String>>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let selected = RwSignal::new(Vec::<String>::new());
    let creating = RwSignal::new(false);
    let new_name = RwSignal::new(String::new());
    let renaming = RwSignal::new(Option::<StorageRow>::None);
    let rename_to = RwSignal::new(String::new());
    let confirming_delete = RwSignal::new(false);
    // 1件だけ消すときの対象（E-07-09）。選択とは別に持つ——「選んだものを
    // まとめて」と「この行を」は別の操作で、混ぜると片方が他方を巻き込む。
    let deleting = RwSignal::new(None::<StorageRow>);
    let error = RwSignal::new(Option::<String>::None);
    let uploading = RwSignal::new(false);
    // The names the chosen files would land on top of. Non-empty means the
    // visitor is being asked what to do about them (E-07-05).
    let colliding = RwSignal::new(Vec::<String>::new());
    let file_input = NodeRef::<leptos::html::Input>::new();

    let id = StoredValue::new(directory.id.clone());
    let can_write = directory.can_write;
    let can_edit = directory.can_edit;
    let rows = StoredValue::new(directory.rows.clone());
    // 名前にかかる絞り込み（Chat・メールと同じ扱い）。
    let filter = RwSignal::new(String::new());
    let is_empty = directory.rows.is_empty();

    let create = move |_| {
        let parent = id.get_value();
        let name = new_name.get_untracked();
        leptos::task::spawn_local(async move {
            match create_storage_directory(parent, name).await {
                Ok(_) => {
                    creating.set(false);
                    new_name.set(String::new());
                    error.set(None);
                    revision.update(|value| *value += 1);
                    toasts.success("ディレクトリを作成しました");
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    let rename = move |_| {
        let Some(row) = renaming.get_untracked() else {
            return;
        };
        let name = rename_to.get_untracked();
        leptos::task::spawn_local(async move {
            match rename_storage_node(row.id, name).await {
                Ok(()) => {
                    renaming.set(None);
                    error.set(None);
                    revision.update(|value| *value += 1);
                    toasts.success(cobalt_core::messages::SAVED);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    let delete = move |()| {
        let targets = selected.get_untracked().join(",");
        leptos::task::spawn_local(async move {
            match delete_storage_nodes(targets).await {
                Ok(count) => {
                    confirming_delete.set(false);
                    selected.set(Vec::new());
                    revision.update(|value| *value += 1);
                    toasts.success(format!("{count}件を削除しました"));
                }
                Err(failure) => {
                    confirming_delete.set(false);
                    toasts.error(readable(&failure));
                }
            }
        });
    };

    let delete_one = move |()| {
        let Some(target) = deleting.get_untracked() else {
            return;
        };
        let id = target.id.clone();
        leptos::task::spawn_local(async move {
            let outcome = delete_storage_nodes(id).await;
            deleting.set(None);
            match outcome {
                Ok(_) => {
                    // 消したものが選ばれたままだと、次の一括削除が
                    // 「もう無いもの」を数えることになる。
                    selected.update(|held| held.retain(|one| *one != target.id));
                    revision.update(|value| *value += 1);
                    toasts.success(format!("{} を削除しました", target.name));
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    // Send whatever the file input is holding. `overwrite` replaces a file of
    // the same name; `rename` numbers the new one instead. Neither is set on
    // the first attempt — the visitor is asked first (E-07-05).
    let send = move |overwrite: bool, rename: bool| {
        let parent = id.get_value();
        #[cfg(feature = "hydrate")]
        {
            let Some(input) = file_input.get_untracked() else {
                return;
            };
            let Some(files) = input.files() else { return };
            let taken: Vec<String> = rows
                .get_value()
                .iter()
                .map(|row| row.name.clone())
                .collect();
            let form = web_sys::FormData::new().expect("form data");
            for index in 0..files.length() {
                let Some(file) = files.get(index) else {
                    continue;
                };
                if rename {
                    let name = free_name(&file.name(), &taken);
                    let _ = form.append_with_blob_and_filename("file", &file, &name);
                } else {
                    let _ = form.append_with_blob("file", &file);
                }
            }
            input.set_value("");
            colliding.set(Vec::new());
            uploading.set(true);
            leptos::task::spawn_local(async move {
                match send_upload(&parent, &form, overwrite).await {
                    Ok(failures) if failures.is_empty() => {
                        toasts.success("アップロードしました");
                    }
                    Ok(failures) => toasts.error(failures.join(" / ")),
                    Err(message) => toasts.error(message),
                }
                uploading.set(false);
                revision.update(|value| *value += 1);
            });
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = (parent, overwrite, rename);
    };

    let upload = move |_: leptos::ev::Event| {
        #[cfg(feature = "hydrate")]
        {
            let Some(input) = file_input.get_untracked() else {
                return;
            };
            let Some(files) = input.files() else { return };
            if files.length() == 0 {
                return;
            }
            // Names already in this directory would be refused by the server;
            // ask before sending rather than reporting a failure afterwards.
            let taken: Vec<String> = rows
                .get_value()
                .iter()
                .map(|row| row.name.clone())
                .collect();
            let clashes: Vec<String> = (0..files.length())
                .filter_map(|index| files.get(index))
                .map(|file| file.name())
                .filter(|name| taken.iter().any(|held| held == name))
                .collect();
            if clashes.is_empty() {
                send(false, false);
            } else {
                colliding.set(clashes);
            }
        }
    };

    // 中止: leave the directory as it is and forget the choice.
    let abandon_upload = move |()| {
        colliding.set(Vec::new());
        #[cfg(feature = "hydrate")]
        if let Some(input) = file_input.get_untracked() {
            input.set_value("");
        }
    };

    let toggle_row = move |row_id: String, on: bool| {
        selected.update(|held| {
            if on {
                if !held.contains(&row_id) {
                    held.push(row_id);
                }
            } else {
                held.retain(|kept| *kept != row_id);
            }
        });
    };

    view! {
        <nav class="breadcrumb-row" aria-label="現在位置">
            {directory
                .crumbs
                .clone()
                .into_iter()
                .map(|crumb| {
                    match crumb.name {
                        Some(name) => {
                            let target = crumb.id.clone();
                            view! {
                                <button
                                    class="btn btn-text"
                                    on:click=move |_| current.set(Some(target.clone()))
                                >
                                    {name}
                                </button>
                                <span aria-hidden="true">"›"</span>
                            }
                                .into_any()
                        }
                        // 参照できない上位は、あることだけ示して名前は出さない
                        // （08_authz §5.1）。
                        None => {
                            view! {
                                <span class="muted">"（参照権限なし）"</span>
                                <span aria-hidden="true">"›"</span>
                            }
                                .into_any()
                        }
                    }
                })
                .collect_view()}
            <span>{directory.name.clone()}</span>
        </nav>

        <div class="toolbar">
            <input
                class="input input-wide"
                type="search"
                placeholder="🔍 絞り込み"
                aria-label="ファイルの絞り込み"
                prop:value=move || filter.get()
                on:input=move |event| filter.set(event_target_value(&event))
            />
            <Show when=move || can_write>
                <button class="btn btn-secondary" on:click=move |_| creating.set(true)>
                    "＋ ディレクトリ"
                </button>
                <label class="btn btn-secondary">
                    "⬆ アップロード"
                    <input
                        type="file"
                        multiple
                        style="display: none"
                        node_ref=file_input
                        on:change=upload
                    />
                </label>
            </Show>
            <Show when=move || !selected.get().is_empty()>
                // 名前はサーバが決めるので `download` に値は与えず、
                // 横取りだけを止める（`chat/conversation.rs` を参照）。
                <a
                    class="btn btn-secondary"
                    rel="external"
                    href=move || format!("/files/zip?ids={}", selected.get().join(","))
                >
                    "⬇ ダウンロード"
                </a>
                <Show when=move || can_edit>
                    <button class="btn btn-danger" on:click=move |_| confirming_delete.set(true)>
                        "削除"
                    </button>
                </Show>
            </Show>
            <Show when=move || can_edit>
                <button
                    class="btn btn-secondary"
                    title="権限設定"
                    on:click=move |_| acl_for.set(Some(id.get_value()))
                >
                    "🔑 権限設定"
                </button>
            </Show>
        </div>

        <Show when=move || uploading.get()>
            <p class="alert">"アップロードしています…"</p>
        </Show>

        // E-07-05: 同名があるときは、送る前に本人に決めてもらう。
        <Show when=move || !colliding.get().is_empty()>
            <Modal
                title="同名のファイルが既に存在します"
                on_close=Callback::new(abandon_upload)
            >
                <ul class="plain-list">
                    {move || {
                        colliding
                            .get()
                            .into_iter()
                            .map(|name| view! { <li>{name}</li> })
                            .collect_view()
                    }}
                </ul>
                <div class="dialog-actions">
                    <button class="btn btn-secondary" on:click=move |_| abandon_upload(())>
                        "中止"
                    </button>
                    <button class="btn btn-secondary" on:click=move |_| send(false, true)>
                        "別名で保存"
                    </button>
                    <button class="btn btn-primary" on:click=move |_| send(true, false)>
                        "上書き"
                    </button>
                </div>
            </Modal>
        </Show>
        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>

        <Show
            when=move || !is_empty
            fallback=move || {
                view! { <EmptyState message="表示できるファイルがありません" /> }
            }
        >
            <table class="table">
                <thead>
                    <tr>
                        <th></th>
                        <th>"名称"</th>
                        <th>"種別"</th>
                        <th>"サイズ"</th>
                        <th>"更新日時"</th>
                        <th></th>
                    </tr>
                </thead>
                <tbody>
                    {move || rows
                        .get_value()
                        .into_iter()
                        .filter(|row| {
                            let word = filter.get().trim().to_lowercase();
                            word.is_empty() || row.name.to_lowercase().contains(&word)
                        })
                        .map(|row| {
                            let row_id = row.id.clone();
                            let open_id = row.id.clone();
                            let editable = row.editable_text && row.can_edit;
                            let missing = row.content_missing;
                            let is_directory = row.is_directory;
                            let for_rename = row.clone();
                            let for_acl = row.id.clone();
                            let for_edit = row.id.clone();
                            let for_select = row.id.clone();
                            let for_delete = row.clone();
                            let for_download = row.name.clone();
                            let download_href = format!("/files/download/{}", row.id);
                            view! {
                                <tr class:muted=move || missing>
                                    <td>
                                        <input
                                            type="checkbox"
                                            aria-label=format!("{} を選択", row.name)
                                            prop:checked=move || {
                                                selected.get().contains(&row_id)
                                            }
                                            on:change={
                                                let row_id = for_select.clone();
                                                move |event| {
                                                    toggle_row(
                                                        row_id.clone(),
                                                        event_target_checked(&event),
                                                    )
                                                }
                                            }
                                        />
                                    </td>
                                    <td>
                                        // E-07-02: 開ける形式はその場で、そうでない
                                        // ものはダウンロードする。実体が無い行は
                                        // どちらもせず、名称だけを示す。
                                        {
                                            let icon = if is_directory { "📁" } else { "📄" };
                                            let label = row.name.clone();
                                            if !is_directory && !editable && !missing {
                                                view! {
                                                    <a
                                                        class="btn btn-text"
                                                        href=download_href.clone()
                                                        download=row.name.clone()
                                                    >
                                                        <span aria-hidden="true">{icon}</span>
                                                        " "
                                                        {label}
                                                    </a>
                                                }
                                                    .into_any()
                                            } else if missing && !is_directory {
                                                view! {
                                                    <span class="btn btn-text">
                                                        <span aria-hidden="true">{icon}</span>
                                                        " "
                                                        {label}
                                                    </span>
                                                }
                                                    .into_any()
                                            } else {
                                                view! {
                                                    <button
                                                        class="btn btn-text"
                                                        on:click=move |_| {
                                                            if is_directory {
                                                                current.set(Some(open_id.clone()));
                                                            } else {
                                                                editing.set(Some(open_id.clone()));
                                                            }
                                                        }
                                                    >
                                                        <span aria-hidden="true">{icon}</span>
                                                        " "
                                                        {label}
                                                    </button>
                                                }
                                                    .into_any()
                                            }
                                        }
                                        <Show when=move || missing>
                                            <span class="caption">
                                                "ファイルの実体が見つかりません"
                                            </span>
                                        </Show>
                                    </td>
                                    <td class="caption">{row.kind_label.clone()}</td>
                                    <td class="caption">{row.size_label.clone()}</td>
                                    <td class="caption">{row.updated_label.clone()}</td>
                                    <td class="row-actions">
                                        <Show when=move || !missing>
                                            // ここも `download` が要る。
                                            // 変数名に download を含むため
                                            // 見落としていた（`href=download_href`）。
                                            <a
                                                class="btn btn-text"
                                                href=download_href.clone()
                                                download=for_download.clone()
                                                title="ダウンロード"
                                            >
                                                "⬇"
                                            </a>
                                        </Show>
                                        <Show when=move || editable && !missing>
                                            <button
                                                class="btn btn-text"
                                                on:click={
                                                    let target = for_edit.clone();
                                                    move |_| editing.set(Some(target.clone()))
                                                }
                                            >
                                                "編集"
                                            </button>
                                        </Show>
                                        <Show when=move || row.can_edit>
                                            <button
                                                class="btn btn-text"
                                                on:click={
                                                    let row = for_rename.clone();
                                                    move |_| {
                                                        rename_to.set(row.name.clone());
                                                        renaming.set(Some(row.clone()));
                                                    }
                                                }
                                            >
                                                "名称変更"
                                            </button>
                                            <button
                                                class="btn btn-text"
                                                title="権限設定"
                                                on:click={
                                                    let target = for_acl.clone();
                                                    move |_| acl_for.set(Some(target.clone()))
                                                }
                                            >
                                                "🔑"
                                            </button>
                                            // E-07-09。まとめての削除（E-07-22）は
                                            // 行を選んだときにしか出ないので、
                                            // 1件だけ消したい人には入口が無かった。
                                            <button
                                                class="btn btn-text"
                                                title="削除"
                                                on:click={
                                                    let target = for_delete.clone();
                                                    move |_| deleting.set(Some(target.clone()))
                                                }
                                            >
                                                "🗑"
                                            </button>
                                        </Show>
                                    </td>
                                </tr>
                            }
                        })
                        .collect_view()}
                </tbody>
            </table>
        </Show>

        <Show when=move || creating.get()>
            <Modal title="ディレクトリの作成" on_close=Callback::new(move |()| creating.set(false))>
                <div class="field">
                    <label class="field-label field-required" for="new-directory">
                        "名称"
                    </label>
                    <input
                        id="new-directory"
                        class="input"
                        autofocus
                        prop:value=move || new_name.get()
                        on:input=move |event| new_name.set(event_target_value(&event))
                    />
                </div>
                <div class="modal-actions">
                    <button class="btn btn-secondary" on:click=move |_| creating.set(false)>
                        "キャンセル"
                    </button>
                    <button class="btn btn-primary" on:click=create>
                        "作成"
                    </button>
                </div>
            </Modal>
        </Show>

        <Show when=move || renaming.get().is_some()>
            <Modal title="名称の変更" on_close=Callback::new(move |()| renaming.set(None))>
                <div class="field">
                    <label class="field-label field-required" for="rename-node">
                        "名称"
                    </label>
                    <input
                        id="rename-node"
                        class="input"
                        autofocus
                        prop:value=move || rename_to.get()
                        on:input=move |event| rename_to.set(event_target_value(&event))
                    />
                </div>
                <div class="modal-actions">
                    <button class="btn btn-secondary" on:click=move |_| renaming.set(None)>
                        "キャンセル"
                    </button>
                    <button class="btn btn-primary" on:click=rename>
                        "保存"
                    </button>
                </div>
            </Modal>
        </Show>

        <Show when=move || deleting.get().is_some()>
            {move || deleting.get().map(|target| {
                let directory = target.is_directory;
                view! {
                    <ConfirmDialog
                        title="削除しますか？"
                        target=target.name.clone()
                        confirm_label="削除する"
                        on_confirm=Callback::new(delete_one)
                        on_cancel=Callback::new(move |()| deleting.set(None))
                    >
                        <p class="caption">
                            {if directory {
                                "配下ごと一覧から外れます。実体のファイルは残ります。"
                            } else {
                                "一覧から外れます。実体のファイルは残ります。"
                            }}
                        </p>
                    </ConfirmDialog>
                }
            })}
        </Show>

        <Show when=move || confirming_delete.get()>
            <ConfirmDialog
                title="削除しますか？"
                target=format!("対象: {}件", selected.get().len())
                confirm_label="削除する"
                on_confirm=Callback::new(delete)
                on_cancel=Callback::new(move |()| confirming_delete.set(false))
            >
                <p class="caption">
                    "ディレクトリは配下ごと一覧から外れます。実体のファイルは残ります。"
                </p>
            </ConfirmDialog>
        </Show>
    }
}

/// A name that no one in `taken` is using, made by numbering the original
/// (`design/screen_storage.md` E-07-05, 別名で保存).
///
/// Only the browser build calls it; it sits here beside the upload code that
/// needs it, and the tests below cover the rule itself.
#[cfg(any(feature = "hydrate", test))]
fn free_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|held| held == name) {
        return name.to_string();
    }
    let (stem, suffix) = match name.rfind('.') {
        // A leading dot is part of the name, not an extension.
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    for number in 2..1000 {
        let candidate = format!("{stem} ({number}){suffix}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    name.to_string()
}

/// Post the chosen files to the upload route.
///
/// Returns the per-file failures, so the ones that worked are kept
/// (`design/screen_storage.md` §3, アップロード失敗).
#[cfg(feature = "hydrate")]
async fn send_upload(
    parent: &str,
    form: &web_sys::FormData,
    overwrite: bool,
) -> Result<Vec<String>, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or("ブラウザの状態を取得できません")?;
    let options = web_sys::RequestInit::new();
    options.set_method("POST");
    options.set_body(form);
    let request = web_sys::Request::new_with_str_and_init(
        &format!("/files/upload?parent={parent}&overwrite={overwrite}"),
        &options,
    )
    .map_err(|_| "リクエストを組み立てられません".to_string())?;

    let response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| "アップロードに失敗しました".to_string())?
        .dyn_into::<web_sys::Response>()
        .map_err(|_| "応答を読み取れません".to_string())?;
    let text = JsFuture::from(
        response
            .text()
            .map_err(|_| "応答を読み取れません".to_string())?,
    )
    .await
    .map_err(|_| "応答を読み取れません".to_string())?
    .as_string()
    .unwrap_or_default();

    if !response.ok() {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| value["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| "アップロードに失敗しました".to_string());
        return Err(message);
    }

    #[derive(serde::Deserialize)]
    struct Outcome {
        name: String,
        error: Option<String>,
    }
    let outcomes: Vec<Outcome> = serde_json::from_str(&text).unwrap_or_default();
    Ok(outcomes
        .into_iter()
        .filter_map(|outcome| {
            outcome
                .error
                .map(|reason| format!("{} のアップロードに失敗しました: {reason}", outcome.name))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::free_name;

    #[test]
    fn a_free_name_is_left_alone() {
        assert_eq!(free_name("計画.md", &["実績.csv".into()]), "計画.md");
    }

    #[test]
    fn a_taken_name_is_numbered_before_the_extension() {
        let taken = vec!["計画.md".to_string(), "計画 (2).md".to_string()];
        assert_eq!(free_name("計画.md", &taken), "計画 (3).md");
    }

    #[test]
    fn a_name_without_an_extension_is_numbered_at_the_end() {
        let taken = vec!["控え".to_string()];
        assert_eq!(free_name("控え", &taken), "控え (2)");
    }

    #[test]
    fn a_leading_dot_is_part_of_the_name() {
        let taken = vec![".gitignore".to_string()];
        assert_eq!(free_name(".gitignore", &taken), ".gitignore (2)");
    }
}
