//! ユーザプロフィールカード（`design/10_standard_ui.md` §1.4）.
//!
//! What a name expands into when it is clicked. The mail address and 付加情報
//! appear only for someone in a shared organization — the server decides that
//! and simply leaves them out otherwise, so this component has nothing to
//! judge (`design/08_authz.md` §10).

use leptos::prelude::*;

use crate::components::{ListSkeleton, Modal, Toasts};
use crate::server_fns::search::get_user_profile;

/// The card, shown as a modal.
#[component]
pub fn UserProfileCard(
    /// Whose card to show. Clearing it closes the card.
    user_id: RwSignal<Option<String>>,
) -> impl IntoView {
    let profile = Resource::new(
        move || user_id.get(),
        |id| async move {
            match id {
                Some(id) => get_user_profile(id).await.map(Some),
                None => Ok(None),
            }
        },
    );
    let close = Callback::new(move |()| user_id.set(None));
    let toasts = expect_context::<Toasts>();

    view! {
        <Show when=move || user_id.get().is_some()>
            <Modal title="プロフィール" on_close=close>
                <Suspense fallback=|| view! { <ListSkeleton rows=3 /> }>
                    {move || profile.get().map(|__loaded| {
                        match __loaded {
                            Ok(Some(profile)) => {
                                let id_for_copy = profile.id.clone();
                                view! {
                                    <p style="font-size: var(--font-heading-size); font-weight: 600">
                                        {profile.display_name.clone()}
                                    </p>
                                    {profile
                                        .title
                                        .clone()
                                        .map(|title| view! { <p class="caption">{title}</p> })}
                                    {profile
                                        .affiliations
                                        .clone()
                                        .into_iter()
                                        .map(|line| view! { <p>{line}</p> })
                                        .collect_view()}
                                    <p>
                                        <span class="mono">{profile.id.clone()}</span>
                                        <button
                                            class="btn btn-text"
                                            title="ユーザIDをコピー"
                                            on:click=move |_| {
                                                copy_to_clipboard(&id_for_copy);
                                                toasts.success("ユーザIDをコピーしました");
                                            }
                                        >
                                            "コピー"
                                        </button>
                                    </p>
                                    {profile
                                        .email
                                        .clone()
                                        .map(|email| view! { <p class="caption">{email}</p> })}
                                    {profile
                                        .extra_info
                                        .clone()
                                        .map(|extra| view! { <p class="caption">{extra}</p> })}
                                    <Show when=move || profile.can_manage>
                                        <a class="btn btn-text" href="/admin/users">
                                            "ユーザ管理で開く"
                                        </a>
                                    </Show>
                                }
                                    .into_any()
                            }
                            Ok(None) => ().into_any(),
                            Err(_) => {
                                view! {
                                    <p class="alert alert-error">
                                        {cobalt_core::messages::FORBIDDEN}
                                    </p>
                                }
                                    .into_any()
                            }
                        }
                    })}
                </Suspense>
                <div class="modal-actions">
                    <button class="btn btn-secondary" on:click=move |_| close.run(())>
                        "閉じる"
                    </button>
                </div>
            </Modal>
        </Show>
    }
}

/// Put `text` on the clipboard (`design/10_standard_ui.md` §3.3).
fn copy_to_clipboard(text: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(window) = web_sys::window() {
        let _ = window.navigator().clipboard().write_text(text);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = text;
}
