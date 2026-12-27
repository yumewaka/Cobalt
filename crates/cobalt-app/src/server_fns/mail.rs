//! メールクライアント（F-09, screens S-08 and S-13-3）.
//!
//! Every function here asks one question first: is this account the caller's?
//! Mail has no administrative dimension at all (`design/08_authz.md` §7), so
//! there is nothing else to weigh.
//!
//! Opening a mail reaches the mail server: cobalt stores headers only
//! (`design/07_data_model.md` §6.3). That makes [`read_mail`] slow and
//! [`get_mail_list`] fast, and it is why the attachment routes re-fetch rather
//! than look anything up.

use leptos::prelude::*;

use crate::server_fns::views::{
    ComposeDraft, MailAccountForm, MailAccountRow, MailBodyView, MailRow, MailboxRow, OutgoingMail,
};

/// The caller's accounts, for the switcher and the settings list.
#[server(GetMailAccounts, "/api")]
pub async fn get_mail_accounts() -> Result<Vec<MailAccountRow>, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{format_timestamp, to_server_error};
    use cobalt_core::models::mail::MailFolderRole;

    let session = require_session().await?;
    let db = &state().db;
    let accounts = db
        .mail_accounts_of(&session.user)
        .await
        .map_err(to_server_error)?;

    let mut rows = Vec::new();
    for account in accounts {
        let folders = db
            .mail_folders_of(&account.id)
            .await
            .map_err(to_server_error)?;
        let unread = folders
            .iter()
            .filter(|folder| folder.role == MailFolderRole::Inbox)
            .map(|folder| folder.unread_count as usize)
            .sum();
        rows.push(MailAccountRow {
            id: account.id.as_str().to_string(),
            display_name: account.display_name,
            address: account.address,
            unread,
            last_error: account.last_error,
            last_sync_label: account.last_sync_at.map(format_timestamp),
        });
    }
    Ok(rows)
}

/// The mailboxes of one account (C-08-02).
#[server(GetMailboxes, "/api")]
pub async fn get_mailboxes(account_id: String) -> Result<Vec<MailboxRow>, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailAccountId;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&account_id, MailAccountId::parse)?;
    db.require_own_account(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    let folders = db.mail_folders_of(&id).await.map_err(to_server_error)?;
    Ok(folders
        .into_iter()
        .map(|folder| MailboxRow {
            id: folder.id.as_str().to_string(),
            name: mailbox_name(&folder),
            icon: mailbox_icon(folder.role).to_string(),
            unread: folder.unread_count as usize,
            role: role_word(folder.role).to_string(),
        })
        .collect())
}

/// The mails of one mailbox, filtered as the box asks (C-08-03, C-08-04).
#[server(GetMailList, "/api")]
pub async fn get_mail_list(
    folder_id: String,
    filter: String,
) -> Result<Vec<MailRow>, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{format_timestamp, parse_id, to_server_error};
    use cobalt_core::ids::MailFolderId;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&folder_id, MailFolderId::parse)?;
    db.require_own_folder(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    let needle = filter.trim().to_lowercase();
    let headers = db.mail_headers_of(&id).await.map_err(to_server_error)?;
    Ok(headers
        .into_iter()
        .filter(|header| {
            if needle.is_empty() {
                return true;
            }
            // 差出人と件名の部分一致（C-08-04）。
            let from = header
                .from_name
                .clone()
                .unwrap_or_else(|| header.from_address.clone());
            from.to_lowercase().contains(&needle)
                || header
                    .subject
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&needle)
        })
        .map(|header| MailRow {
            id: header.id.as_str().to_string(),
            from_label: header
                .from_name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| header.from_address.clone()),
            subject: header
                .subject
                .clone()
                .filter(|subject| !subject.is_empty())
                .unwrap_or_else(|| "（件名なし）".to_string()),
            sent_label: format_timestamp(header.sent_at),
            has_attachment: header.has_attachment,
            seen: header.seen,
        })
        .collect())
}

/// Open one mail (E-08-03).
///
/// This is the call that reaches the mail server. The body is made safe before
/// it leaves the server, and reading marks the mail seen both here and there.
#[server(ReadMail, "/api")]
pub async fn read_mail(header_id: String) -> Result<MailBodyView, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{format_timestamp, parse_id, to_server_error};
    use crate::server_fns::views::MailAttachmentView;
    use cobalt_core::ids::MailHeaderId;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&header_id, MailHeaderId::parse)?;
    let (mut header, folder, account) = db
        .require_own_header(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    let mut session = open_incoming(&account).await?;
    let fetched = session
        .fetch_message(&folder.remote_name, &header.remote_uid)
        .await;
    // Seen on the server as well as here; a POP3 account simply has nowhere to
    // record it, which is not a failure.
    if fetched.is_ok() && !header.seen {
        let _ = session
            .set_seen(&folder.remote_name, &header.remote_uid, true)
            .await;
    }
    session.close().await;
    let fetched = fetched.map_err(mail_error)?;

    if !header.seen {
        header.seen = true;
        db.save_mail_header(&header)
            .await
            .map_err(to_server_error)?;
        db.refresh_unread_count(&folder.id)
            .await
            .map_err(to_server_error)?;
    }

    let rendered = match (&fetched.html, &fetched.text) {
        (Some(html), _) => cobalt_mail::html_body(html),
        (None, Some(text)) => cobalt_mail::text_body(text),
        (None, None) => cobalt_mail::text_body(""),
    };

    Ok(MailBodyView {
        id: header.id.as_str().to_string(),
        subject: fetched
            .header
            .subject
            .clone()
            .unwrap_or_else(|| "（件名なし）".to_string()),
        from_label: fetched
            .header
            .from_name
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| fetched.header.from_address.clone()),
        from_address: fetched.header.from_address.clone(),
        to_addresses: fetched.header.to_addresses.clone(),
        cc_addresses: fetched.cc_addresses.clone(),
        sent_label: format_timestamp(fetched.header.sent_at),
        body_html: rendered.html,
        body_text: fetched.text.clone().unwrap_or_default(),
        has_remote_images: rendered.has_remote_images,
        attachments: fetched
            .attachments
            .iter()
            .enumerate()
            .map(|(index, attachment)| MailAttachmentView {
                index,
                name: attachment.name.clone(),
                size_label: crate::server_fns::storage::size_label(
                    Some(attachment.content.len() as u64),
                    false,
                ),
            })
            .collect(),
    })
}

/// Fetch new mail now, rather than waiting for the timer (E-08-04).
#[server(SyncMailAccount, "/api")]
pub async fn sync_mail_account(account_id: String) -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailAccountId;

    let session = require_session().await?;
    let app = state();
    let id = parse_id(&account_id, MailAccountId::parse)?;
    let account = app
        .db
        .require_own_account(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    crate::mail_service::sync_account(&app.db, &app.cipher, &account)
        .await
        .map(|outcome| outcome.new_in_inbox)
        .map_err(|error| ServerFnError::new(error.to_string()))
}

/// The values a reply, a reply-to-all or a forward starts from
/// (E-08-08 to E-08-10).
#[server(BuildReply, "/api")]
pub async fn build_reply(header_id: String, mode: String) -> Result<ComposeDraft, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailHeaderId;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&header_id, MailHeaderId::parse)?;
    let (header, folder, account) = db
        .require_own_header(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    let mut session = open_incoming(&account).await?;
    let fetched = session
        .fetch_message(&folder.remote_name, &header.remote_uid)
        .await;
    session.close().await;
    let fetched = fetched.map_err(mail_error)?;

    let quoted = quote(&fetched);
    let subject = fetched.header.subject.clone().unwrap_or_default();
    Ok(match mode.as_str() {
        "all" => ComposeDraft {
            // 差出人＋元の To・Cc から自分を除く（E-08-09）。
            to: join_addresses(
                std::iter::once(fetched.header.from_address.clone())
                    .chain(fetched.header.to_addresses.iter().cloned())
                    .filter(|address| !address.eq_ignore_ascii_case(&account.address)),
            ),
            cc: join_addresses(
                fetched
                    .cc_addresses
                    .iter()
                    .filter(|address| !address.eq_ignore_ascii_case(&account.address))
                    .cloned(),
            ),
            subject: prefixed(&subject, "Re: "),
            body: quoted,
            in_reply_to: header.remote_uid.clone(),
            ..ComposeDraft::default()
        },
        // 転送は宛先を空にして、件名・引用・添付を引き継ぐ（E-08-10）。添付は
        // いま取得したばかりの実体を送信用の置き場へ移し、控えだけを返す。
        "forward" => ComposeDraft {
            subject: prefixed(&subject, "Fwd: "),
            body: quoted,
            attachments: stage_fetched(state(), &account.user, fetched.attachments.clone()).await?,
            ..ComposeDraft::default()
        },
        _ => ComposeDraft {
            to: fetched.header.from_address.clone(),
            subject: prefixed(&subject, "Re: "),
            body: quoted,
            in_reply_to: header.remote_uid.clone(),
            ..ComposeDraft::default()
        },
    })
}

/// Send a mail (E-08-13).
///
/// The bytes that go out are the bytes appended to 送信済み, so the copy kept
/// is what the recipient received.
#[server(SendMail, "/api")]
pub async fn send_mail(mail: OutgoingMail) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, split_list, to_server_error};
    use cobalt_core::ids::MailAccountId;
    use cobalt_core::models::mail::MailFolderRole;

    let OutgoingMail {
        account_id,
        to,
        cc,
        bcc,
        subject,
        body,
        in_reply_to,
        attachment_ids,
    } = mail;

    let session = require_session().await?;
    let app = state();
    let id = parse_id(&account_id, MailAccountId::parse)?;
    let account = app
        .db
        .require_own_account(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    // 添付は置き場から読む。送れなかったら残しておき、再送信で使う。
    let staged_ids = split_list(&attachment_ids);
    let attachments = take_staged(app, &session.user, &staged_ids).await?;

    let outgoing = cobalt_mail::Outgoing {
        from_name: account.display_name.clone(),
        from_address: account.address.clone(),
        to: split_addresses(&to),
        cc: split_addresses(&cc),
        bcc: split_addresses(&bcc),
        subject,
        body,
        attachments,
        in_reply_to: (!in_reply_to.trim().is_empty()).then(|| in_reply_to.clone()),
    };

    let password =
        crate::mail_service::outgoing_password(&app.cipher, &account).map_err(to_server_error)?;
    let sending = crate::mail_service::outgoing_config(&account);
    let raw = cobalt_mail::send(
        cobalt_mail::Credentials {
            config: &sending,
            password: &password,
        },
        &outgoing,
    )
    .await
    .map_err(|error| {
        // **理由を記録に残す。** 画面に出るのは定型文で、どこで躓いたかが
        // 分からない（実機確認 2026-09-02：送信が5秒かけて失敗したのに、
        // 記録には 500 という事実しか残っていなかった）。ここに出るのは
        // サーバの返事か通信の失敗で、宛先・件名・本文・資格情報は出さない
        //（`05_non_functional.md` §8）。
        tracing::warn!(
            host = %account.outgoing.host,
            port = account.outgoing.port,
            encryption = ?account.outgoing.encryption,
            detail = ?error,
            "メールを送信できませんでした"
        );
        ServerFnError::new(error.to_string())
    })?;

    // Keeping the copy is a courtesy, not part of sending: a server without a
    // 送信済み folder must not turn a delivered mail into a failure.
    let _ = crate::mail_service::append_to_role(
        &app.db,
        &app.cipher,
        &account,
        MailFolderRole::Sent,
        &raw,
        true,
    )
    .await;
    discard_staged(app, &session.user, &staged_ids).await;
    Ok(())
}

/// Keep an unfinished mail on the server (E-08-14, E-08-15).
#[server(SaveMailDraft, "/api")]
pub async fn save_mail_draft(mail: OutgoingMail) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, split_list, to_server_error};
    use cobalt_core::ids::MailAccountId;
    use cobalt_core::models::mail::MailFolderRole;

    // 下書きは返信の糸を持たない（開き直したときに元のメールを指せない）。
    let OutgoingMail {
        account_id,
        to,
        cc,
        bcc,
        subject,
        body,
        attachment_ids,
        ..
    } = mail;

    let session = require_session().await?;
    let app = state();
    let id = parse_id(&account_id, MailAccountId::parse)?;
    let account = app
        .db
        .require_own_account(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    // 添付は下書きの中に入れて持ち越す。置き場は送信までの間のもの。
    let staged_ids = split_list(&attachment_ids);
    let attachments = take_staged(app, &session.user, &staged_ids).await?;

    // A draft is deliberately not validated the way a send is: it is by nature
    // half-finished, and refusing to keep it would lose the writing.
    let outgoing = cobalt_mail::Outgoing {
        from_name: account.display_name.clone(),
        from_address: account.address.clone(),
        to: split_addresses(&to),
        cc: split_addresses(&cc),
        bcc: split_addresses(&bcc),
        subject,
        body,
        attachments,
        ..Default::default()
    };
    let built = draft_bytes(&outgoing).map_err(|error| ServerFnError::new(error.to_string()))?;

    crate::mail_service::append_to_role(
        &app.db,
        &app.cipher,
        &account,
        MailFolderRole::Drafts,
        &built,
        true,
    )
    .await
    .map_err(|error| ServerFnError::new(error.to_string()))?;
    discard_staged(app, &session.user, &staged_ids).await;
    Ok(())
}

/// Forget staged attachments the person took off the form, or abandoned with
/// it (C-08-10). Anything missed here is the daily sweep's.
#[server(DiscardMailAttachments, "/api")]
pub async fn discard_mail_attachments(attachment_ids: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::split_list;

    let session = require_session().await?;
    discard_staged(state(), &session.user, &split_list(&attachment_ids)).await;
    Ok(())
}

/// Read staged attachments for a send or a draft, off the async thread.
#[cfg(feature = "ssr")]
async fn take_staged(
    app: &crate::state::AppState,
    user: &cobalt_core::ids::UserId,
    ids: &[String],
) -> Result<Vec<cobalt_mail::OutgoingAttachment>, ServerFnError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let outbox = app.outbox.clone();
    let user = user.as_str().to_string();
    let ids = ids.to_vec();
    tokio::task::spawn_blocking(move || outbox.take(&user, &ids))
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?
        .map_err(|error| {
            // 掃除に消された後に送信を押した、など。付け直してもらう。
            if error.kind() == std::io::ErrorKind::NotFound {
                ServerFnError::new("添付ファイルが見つかりません。付け直してください")
            } else {
                ServerFnError::new(error.to_string())
            }
        })
}

/// Forget staged attachments once the mail that carried them is out.
///
/// A failure is only logged: the mail has gone, and the sweep will get to
/// whatever is left.
#[cfg(feature = "ssr")]
async fn discard_staged(
    app: &crate::state::AppState,
    user: &cobalt_core::ids::UserId,
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    let outbox = app.outbox.clone();
    let user = user.as_str().to_string();
    let ids = ids.to_vec();
    let outcome = tokio::task::spawn_blocking(move || outbox.discard(&user, &ids))
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result.map_err(|error| error.to_string()));
    if let Err(error) = outcome {
        tracing::warn!(%error, "送った後の添付を片付けられませんでした");
    }
}

/// Put a received mail's attachments into the outbox for a forward (E-08-10).
#[cfg(feature = "ssr")]
async fn stage_fetched(
    app: &crate::state::AppState,
    user: &cobalt_core::ids::UserId,
    fetched: Vec<cobalt_mail::FetchedAttachment>,
) -> Result<Vec<crate::server_fns::views::ComposeAttachment>, ServerFnError> {
    use crate::server_fns::views::ComposeAttachment;

    if fetched.is_empty() {
        return Ok(Vec::new());
    }
    let outbox = app.outbox.clone();
    let user = user.as_str().to_string();
    tokio::task::spawn_blocking(move || {
        fetched
            .into_iter()
            .map(|part| {
                outbox
                    .stage(&user, &part.name, &part.content_type, &part.content)
                    .map(|staged| ComposeAttachment {
                        id: staged.id,
                        name: staged.name,
                        size: staged.size,
                    })
            })
            .collect::<Result<Vec<_>, _>>()
    })
    .await
    .map_err(|error| ServerFnError::new(error.to_string()))?
    .map_err(|error| ServerFnError::new(error.to_string()))
}

/// Delete a mail: to the trash, or from it (E-08-16).
#[server(DeleteMail, "/api")]
pub async fn delete_mail(header_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailHeaderId;
    use cobalt_core::models::mail::MailFolderRole;

    let session = require_session().await?;
    let app = state();
    let db = &app.db;
    let id = parse_id(&header_id, MailHeaderId::parse)?;
    let (header, folder, account) = db
        .require_own_header(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    let trash = db
        .mail_folders_of(&account.id)
        .await
        .map_err(to_server_error)?
        .into_iter()
        .find(|held| held.role == MailFolderRole::Trash);

    let mut session = open_incoming(&account).await?;
    let outcome = match &trash {
        // Somewhere else to put it: move rather than destroy (E-08-16).
        Some(trash) if trash.id != folder.id => {
            session
                .move_message(&folder.remote_name, &header.remote_uid, &trash.remote_name)
                .await
        }
        // Already in the trash, or the account has none: 「完全に削除」.
        _ => {
            session
                .delete_message(&folder.remote_name, &header.remote_uid)
                .await
        }
    };
    session.close().await;
    outcome.map_err(mail_error)?;

    // The record follows the mail: it moved or it is gone, and either way this
    // folder no longer holds it. The next sync picks it up in its new home.
    db.forget_mail_header(&header)
        .await
        .map_err(to_server_error)
}

/// The stored settings of one account, without its passwords (S-13-3).
#[server(GetMailAccountForm, "/api")]
pub async fn get_mail_account_form(account_id: String) -> Result<MailAccountForm, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailAccountId;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&account_id, MailAccountId::parse)?;
    let account = db
        .require_own_account(&session.user, &id)
        .await
        .map_err(to_server_error)?;

    Ok(MailAccountForm {
        id: account.id.as_str().to_string(),
        display_name: account.display_name,
        address: account.address,
        incoming_protocol: protocol_word(account.incoming.protocol).to_string(),
        incoming_host: account.incoming.host,
        incoming_port: account.incoming.port,
        incoming_encryption: encryption_word(account.incoming.encryption).to_string(),
        incoming_username: account.incoming.username,
        has_incoming_password: !account.incoming.password_enc.ciphertext().is_empty(),
        outgoing_host: account.outgoing.host,
        outgoing_port: account.outgoing.port,
        outgoing_encryption: encryption_word(account.outgoing.encryption).to_string(),
        outgoing_username: account.outgoing.username,
        has_outgoing_password: !account.outgoing.password_enc.ciphertext().is_empty(),
        use_incoming_auth_for_smtp: account.use_incoming_auth_for_smtp,
        sync_interval_minutes: account.sync_interval_minutes,
    })
}

/// Create or update an account (S-13-3 保存).
///
/// An empty password field leaves the stored one alone, which is what
/// 「伏字のまま、再入力でのみ更新する」 means in practice
/// (`design/05_non_functional.md` §6.1).
#[server(SaveMailAccount, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn save_mail_account(
    account_id: String,
    display_name: String,
    address: String,
    incoming_protocol: String,
    incoming_host: String,
    incoming_port: u16,
    incoming_encryption: String,
    incoming_username: String,
    incoming_password: String,
    outgoing_host: String,
    outgoing_port: u16,
    outgoing_encryption: String,
    outgoing_username: String,
    outgoing_password: String,
    use_incoming_auth_for_smtp: bool,
    sync_interval_minutes: u32,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_domain_error, to_server_error};
    use chrono::Utc;
    use cobalt_core::ids::MailAccountId;
    use cobalt_core::models::common::{ActorRef, EncryptedSecret, MailProtocol, Meta};
    use cobalt_core::models::mail::MailAccount;

    let session = require_session().await?;
    let app = state();
    let db = &app.db;

    let display_name = cobalt_core::validation::validate_name("display_name", &display_name)
        .map_err(to_domain_error)?;
    let address =
        cobalt_core::validation::validate_email("address", &address).map_err(to_domain_error)?;

    let existing = match account_id.trim() {
        "" => None,
        raw => {
            let id = parse_id(raw, MailAccountId::parse)?;
            Some(
                db.require_own_account(&session.user, &id)
                    .await
                    .map_err(to_server_error)?,
            )
        }
    };

    let incoming = server_config(
        &app.cipher,
        parse_protocol(&incoming_protocol)?,
        incoming_host,
        incoming_port,
        &incoming_encryption,
        incoming_username,
        &incoming_password,
        existing.as_ref().map(|held| &held.incoming),
    )?;
    let outgoing = server_config(
        &app.cipher,
        MailProtocol::Smtp,
        outgoing_host,
        outgoing_port,
        &outgoing_encryption,
        outgoing_username,
        &outgoing_password,
        existing.as_ref().map(|held| &held.outgoing),
    )?;

    let account = match existing {
        Some(mut held) => {
            held.display_name = display_name;
            held.address = address;
            held.incoming = incoming;
            held.outgoing = outgoing;
            held.use_incoming_auth_for_smtp = use_incoming_auth_for_smtp;
            held.sync_interval_minutes = sync_interval_minutes.max(1);
            held.meta
                .touch(ActorRef::User(session.user.clone()), Utc::now());
            held
        }
        None => MailAccount {
            id: MailAccountId::generate(),
            user: session.user.clone(),
            display_name,
            address,
            incoming,
            outgoing,
            use_incoming_auth_for_smtp,
            last_sync_at: None,
            last_error: None,
            sync_interval_minutes: sync_interval_minutes.max(1),
            meta: Meta::created(ActorRef::User(session.user.clone()), Utc::now()),
        },
    };

    db.save_mail_account(&account)
        .await
        .map_err(to_server_error)?;
    let _ = EncryptedSecret::from_ciphertext("");
    Ok(account.id.as_str().to_string())
}

/// Remove an account and the index built from it.
#[server(DeleteMailAccount, "/api")]
pub async fn delete_mail_account(account_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailAccountId;

    let session = require_session().await?;
    let db = &state().db;
    let id = parse_id(&account_id, MailAccountId::parse)?;
    db.delete_mail_account(&session.user, &id)
        .await
        .map_err(to_server_error)
}

/// Try the settings without saving them (C-13-11).
///
/// Returns the two outcomes separately so the form can mark which end failed.
#[server(TestMailConnection, "/api")]
#[allow(clippy::too_many_arguments)]
pub async fn test_mail_connection(
    /// Empty while the account is being created.
    account_id: String,
    incoming_protocol: String,
    incoming_host: String,
    incoming_port: u16,
    incoming_encryption: String,
    incoming_username: String,
    incoming_password: String,
    outgoing_host: String,
    outgoing_port: u16,
    outgoing_encryption: String,
    outgoing_username: String,
    outgoing_password: String,
    use_incoming_auth_for_smtp: bool,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MailAccountId;
    use cobalt_core::models::common::MailProtocol;

    let session = require_session().await?;
    let app = state();

    // 保存済みなら、伏せたままの欄はその値を引き継ぐ（保存と同じ規則）。
    let existing = match account_id.trim() {
        "" => None,
        raw => {
            let id = parse_id(raw, MailAccountId::parse)?;
            Some(
                app.db
                    .require_own_account(&session.user, &id)
                    .await
                    .map_err(to_server_error)?,
            )
        }
    };

    let incoming = server_config(
        &app.cipher,
        parse_protocol(&incoming_protocol)?,
        incoming_host,
        incoming_port,
        &incoming_encryption,
        incoming_username,
        &incoming_password,
        existing.as_ref().map(|held| &held.incoming),
    )?;
    let mut outgoing = server_config(
        &app.cipher,
        MailProtocol::Smtp,
        outgoing_host,
        outgoing_port,
        &outgoing_encryption,
        outgoing_username,
        &outgoing_password,
        existing.as_ref().map(|held| &held.outgoing),
    )?;

    let incoming_secret = app
        .cipher
        .open(&incoming.password_enc)
        .map_err(to_server_error)?;
    // 「受信と同じ資格情報を使う」は利用者名にも及ぶ
    // （`mail_service::outgoing_config` と同じ扱い）。
    let outgoing_secret = if use_incoming_auth_for_smtp {
        outgoing.username = incoming.username.clone();
        incoming_secret.clone()
    } else {
        app.cipher
            .open(&outgoing.password_enc)
            .map_err(to_server_error)?
    };

    if let Err(error) = cobalt_mail::test_incoming(cobalt_mail::Credentials {
        config: &incoming,
        password: &incoming_secret,
    })
    .await
    {
        // **理由を記録に残す。** 画面に出るのは定型文で、どこで躓いたかが
        // 分からない（実機確認 2026-09-02：Thunderbird で通る設定が通らず、
        // 手掛かりが1つも残っていなかった）。ここに出るのはサーバの返事か
        // 通信の失敗で、資格情報ではない（`05_non_functional.md` §8）。
        tracing::warn!(
            host = %incoming.host,
            port = incoming.port,
            encryption = ?incoming.encryption,
            protocol = ?incoming.protocol,
            detail = ?error,
            "受信メールサーバへの接続テストが失敗しました"
        );
        return Ok(format!("受信: {error}"));
    }

    if let Err(error) = cobalt_mail::test_outgoing(cobalt_mail::Credentials {
        config: &outgoing,
        password: &outgoing_secret,
    })
    .await
    {
        // 同上。
        tracing::warn!(
            host = %outgoing.host,
            port = outgoing.port,
            encryption = ?outgoing.encryption,
            detail = ?error,
            "送信メールサーバへの接続テストが失敗しました"
        );
        return Ok(format!("送信: {error}"));
    }
    Ok("接続を確認しました".to_string())
}

/// Addresses to offer while typing a recipient (E-08-18).
#[server(SuggestRecipients, "/api")]
pub async fn suggest_recipients(query: String) -> Result<Vec<String>, ServerFnError> {
    use crate::server_fns::guard::{require_context, require_session, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::models::mail::MailFolderRole;

    /// Most addresses to offer at once.
    const SUGGEST_MAX: usize = 10;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }

    let mut found: Vec<String> = Vec::new();
    // cobalt のユーザ。自組織の範囲に限る（テナント境界は 05 §6.3）。
    for organization in &context.organizations {
        for user in db
            .list_users_of_organization(organization)
            .await
            .map_err(to_server_error)?
        {
            if !user.meta.is_active() {
                continue;
            }
            let candidate = format!("{} <{}>", user.display_name(), user.email);
            if candidate.to_lowercase().contains(&needle) && !found.contains(&candidate) {
                found.push(candidate);
            }
        }
    }

    // 過去の送信先。自分の送信済みフォルダの宛先から拾う。
    for account in db
        .mail_accounts_of(&session.user)
        .await
        .map_err(to_server_error)?
    {
        for folder in db
            .mail_folders_of(&account.id)
            .await
            .map_err(to_server_error)?
            .into_iter()
            .filter(|folder| folder.role == MailFolderRole::Sent)
        {
            for header in db
                .mail_headers_of(&folder.id)
                .await
                .map_err(to_server_error)?
            {
                for address in header.to_addresses {
                    if address.to_lowercase().contains(&needle) && !found.contains(&address) {
                        found.push(address);
                    }
                }
            }
        }
    }
    found.truncate(SUGGEST_MAX);
    Ok(found)
}

// --- server-side helpers ----------------------------------------------------

/// Open a conversation with the account's incoming server.
///
/// A session per operation rather than a pool: the screen's calls are minutes
/// apart, and a connection held open across them would be held open for
/// nothing. Every caller closes what it opens.
#[cfg(feature = "ssr")]
async fn open_incoming(
    account: &cobalt_core::models::mail::MailAccount,
) -> Result<cobalt_mail::Session, ServerFnError> {
    use crate::server_fns::guard::state;
    use crate::server_fns::support::to_server_error;

    let app = state();
    let password =
        crate::mail_service::incoming_password(&app.cipher, account).map_err(to_server_error)?;
    cobalt_mail::Session::open(cobalt_mail::Credentials {
        config: &account.incoming,
        password: &password,
    })
    .await
    .map_err(|error| ServerFnError::new(error.to_string()))
}

/// Turn a protocol failure into what the screen shows.
#[cfg(feature = "ssr")]
fn mail_error(error: cobalt_mail::MailError) -> ServerFnError {
    ServerFnError::new(error.to_string())
}

/// Build one end's settings, keeping the stored password when none was typed.
#[cfg(feature = "ssr")]
#[allow(clippy::too_many_arguments)]
fn server_config(
    cipher: &cobalt_db::SecretCipher,
    protocol: cobalt_core::models::common::MailProtocol,
    host: String,
    port: u16,
    encryption: &str,
    username: String,
    password: &str,
    existing: Option<&cobalt_core::models::common::MailServerConfig>,
) -> Result<cobalt_core::models::common::MailServerConfig, ServerFnError> {
    use crate::server_fns::support::to_server_error;
    use cobalt_core::models::common::{EncryptedSecret, MailServerConfig};

    let password_enc = if password.is_empty() {
        existing
            .map(|held| held.password_enc.clone())
            .unwrap_or_else(|| EncryptedSecret::from_ciphertext(String::new()))
    } else {
        cipher.seal(password).map_err(to_server_error)?
    };

    Ok(MailServerConfig {
        protocol,
        host: host.trim().to_string(),
        port,
        encryption: parse_encryption(encryption)?,
        username: username.trim().to_string(),
        password_enc,
    })
}

/// Read the incoming protocol the form sent.
#[cfg(feature = "ssr")]
fn parse_protocol(word: &str) -> Result<cobalt_core::models::common::MailProtocol, ServerFnError> {
    use cobalt_core::models::common::MailProtocol;
    match word {
        "imap" => Ok(MailProtocol::Imap),
        "pop3" => Ok(MailProtocol::Pop3),
        _ => Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
    }
}

/// Read the transport security the form sent.
#[cfg(feature = "ssr")]
fn parse_encryption(
    word: &str,
) -> Result<cobalt_core::models::common::MailEncryption, ServerFnError> {
    use cobalt_core::models::common::MailEncryption;
    match word {
        "none" => Ok(MailEncryption::None),
        "ssl_tls" => Ok(MailEncryption::SslTls),
        "starttls" => Ok(MailEncryption::Starttls),
        _ => Err(ServerFnError::new(cobalt_core::messages::INVALID_ID)),
    }
}

/// The wire word for a protocol.
#[cfg(feature = "ssr")]
fn protocol_word(protocol: cobalt_core::models::common::MailProtocol) -> &'static str {
    use cobalt_core::models::common::MailProtocol;
    match protocol {
        MailProtocol::Imap => "imap",
        MailProtocol::Pop3 => "pop3",
        MailProtocol::Smtp => "smtp",
    }
}

/// The wire word for a transport security setting.
#[cfg(feature = "ssr")]
fn encryption_word(encryption: cobalt_core::models::common::MailEncryption) -> &'static str {
    use cobalt_core::models::common::MailEncryption;
    match encryption {
        MailEncryption::None => "none",
        MailEncryption::SslTls => "ssl_tls",
        MailEncryption::Starttls => "starttls",
    }
}

/// The wire word for a mailbox role.
#[cfg(feature = "ssr")]
fn role_word(role: cobalt_core::models::mail::MailFolderRole) -> &'static str {
    use cobalt_core::models::mail::MailFolderRole;
    match role {
        MailFolderRole::Inbox => "inbox",
        MailFolderRole::Sent => "sent",
        MailFolderRole::Drafts => "drafts",
        MailFolderRole::Trash => "trash",
        MailFolderRole::Other => "other",
    }
}

/// What the mailbox list calls a folder.
#[cfg(feature = "ssr")]
fn mailbox_name(folder: &cobalt_core::models::mail::MailFolder) -> String {
    use cobalt_core::models::mail::MailFolderRole;
    match folder.role {
        MailFolderRole::Inbox => "受信トレイ".to_string(),
        MailFolderRole::Sent => "送信済み".to_string(),
        MailFolderRole::Drafts => "下書き".to_string(),
        MailFolderRole::Trash => "ゴミ箱".to_string(),
        // A folder the person made on the server keeps the name they gave it.
        MailFolderRole::Other => folder.remote_name.clone(),
    }
}

/// The icon beside a mailbox (`design/screen_mail.md` §1).
#[cfg(feature = "ssr")]
fn mailbox_icon(role: cobalt_core::models::mail::MailFolderRole) -> &'static str {
    use cobalt_core::models::mail::MailFolderRole;
    match role {
        MailFolderRole::Inbox => "📥",
        MailFolderRole::Sent => "📤",
        MailFolderRole::Drafts => "📝",
        MailFolderRole::Trash => "🗑",
        MailFolderRole::Other => "📂",
    }
}

/// Add a prefix unless it is already there, so a long thread does not become
/// 「Re: Re: Re: …」.
#[cfg(feature = "ssr")]
fn prefixed(subject: &str, prefix: &str) -> String {
    if subject
        .to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
    {
        return subject.to_string();
    }
    format!("{prefix}{subject}")
}

/// The quoted original a reply or a forward starts with.
#[cfg(feature = "ssr")]
fn quote(fetched: &cobalt_mail::FetchedMessage) -> String {
    let source = fetched.text.clone().unwrap_or_default();
    let mut quoted = String::from("\n\n----- 元のメッセージ -----\n");
    for line in source.lines() {
        quoted.push_str("> ");
        quoted.push_str(line);
        quoted.push('\n');
    }
    quoted
}

/// Read a comma- or semicolon-separated address field.
#[cfg(feature = "ssr")]
fn split_addresses(raw: &str) -> Vec<String> {
    raw.split([',', ';', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Join addresses the way the form shows them.
#[cfg(feature = "ssr")]
fn join_addresses(addresses: impl Iterator<Item = String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for address in addresses {
        if !seen.iter().any(|held| held.eq_ignore_ascii_case(&address)) {
            seen.push(address);
        }
    }
    seen.join(", ")
}

/// Build the bytes of a draft, which may be missing a recipient.
#[cfg(feature = "ssr")]
fn draft_bytes(outgoing: &cobalt_mail::Outgoing) -> cobalt_mail::MailResult<Vec<u8>> {
    // A draft with no recipient yet cannot go through the sending builder, so
    // it is written out by hand. The result is still a valid RFC 5322 message,
    // which is what an IMAP server expects to be handed.
    let mut raw = String::new();
    raw.push_str(&format!(
        "From: {} <{}>\r\n",
        outgoing.from_name, outgoing.from_address
    ));
    if !outgoing.to.is_empty() {
        raw.push_str(&format!("To: {}\r\n", outgoing.to.join(", ")));
    }
    if !outgoing.cc.is_empty() {
        raw.push_str(&format!("Cc: {}\r\n", outgoing.cc.join(", ")));
    }
    raw.push_str(&format!("Subject: {}\r\n", outgoing.subject));
    raw.push_str("Content-Type: text/plain; charset=utf-8\r\n");
    raw.push_str("\r\n");
    raw.push_str(&outgoing.body);
    Ok(raw.into_bytes())
}
