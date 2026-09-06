//! Telling people about requests (`design/08_notification.md` §11).
//!
//! Who hears what follows the route, not the organization chart: the step that
//! is waiting decides who is asked, and the applicant hears every outcome.
//!
//! A delegate is told **as well as**, never instead of, the person whose turn
//! it is. The turn is still theirs; somebody else may merely take it.

use cobalt_core::ids::UserId;
use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
use cobalt_core::models::request::Request;
use cobalt_db::{Db, NewNotification};
use leptos::prelude::ServerFnError;

use crate::server_fns::views::RequestRowView;

/// Ask the waiting step to decide (`08_notification.md` §11).
pub async fn notify_pending(db: &Db, request: &Request) {
    let Some(step) = request.awaiting() else {
        return;
    };

    let mut recipients = step.candidates.clone();
    for candidate in &step.candidates {
        // 代理にも届ける。本人の番であることは変わらない。
        for delegate in db.delegates_of(candidate).await.unwrap_or_default() {
            if !recipients.contains(&delegate) {
                recipients.push(delegate);
            }
        }
    }

    let summary = format!("承認をお願いします：{}", request.form_name);
    let _ = db
        .notify(
            &recipients,
            &NewNotification {
                category: NotificationCategory::RequestPending,
                source_kind: NotificationSource::Request,
                source: request.id.as_str(),
                actor: Some(&request.applicant),
                summary: &summary,
            },
        )
        .await;
}

/// Tell the applicant what became of it.
pub async fn notify_decided(db: &Db, request: &Request, actor: &UserId, outcome: &str) {
    let (category, wording) = match outcome {
        "approved" => (
            NotificationCategory::RequestDecided,
            format!("申請が承認されました：{}", request.form_name),
        ),
        "rejected" => (
            NotificationCategory::RequestDecided,
            format!("申請が却下されました：{}", request.form_name),
        ),
        _ => (
            NotificationCategory::RequestReturned,
            format!("申請が差し戻されました：{}", request.form_name),
        ),
    };

    let _ = db
        .notify(
            std::slice::from_ref(&request.applicant),
            &NewNotification {
                category,
                source_kind: NotificationSource::Request,
                source: request.id.as_str(),
                actor: Some(actor),
                summary: &wording,
            },
        )
        .await;
}

/// One request as the listing shows it.
///
/// # Errors
/// Propagates a database failure while resolving names.
pub async fn row_view(db: &Db, request: &Request) -> Result<RequestRowView, ServerFnError> {
    use crate::server_fns::support::actor_label;
    use cobalt_core::models::request::{RequestStatus, StepDecision};

    let waiting_on = match request.awaiting() {
        Some(step) => {
            let mut names = Vec::new();
            for candidate in &step.candidates {
                names.push(actor_label(db, candidate).await?);
            }
            names.join("、")
        }
        None => String::new(),
    };

    // 差し戻しは状態ではない（§13.2）。一覧では見分けたいので、
    // 段の記録から読み取って別の言葉にする。
    let sent_back = request.status == RequestStatus::Pending
        && request
            .steps
            .iter()
            .any(|step| step.decision == StepDecision::Returned);

    Ok(RequestRowView {
        request_id: request.id.as_str().to_string(),
        form_name: request.form_name.clone(),
        applicant: actor_label(db, &request.applicant).await?,
        status: match request.status {
            RequestStatus::Draft => "draft",
            RequestStatus::Pending if sent_back => "returned",
            RequestStatus::Pending => "pending",
            RequestStatus::Approved => "approved",
            RequestStatus::Rejected => "rejected",
            RequestStatus::Withdrawn => "withdrawn",
        }
        .to_string(),
        current_step: request.current_step,
        total_steps: u8::try_from(request.steps.len()).unwrap_or(u8::MAX),
        waiting_on,
        submitted_at: request
            .submitted_at
            .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default(),
        stalled_days: request
            .submitted_at
            .map(|at| (chrono::Utc::now() - at).num_days().max(0))
            .unwrap_or(0),
    })
}

/// Chase the steps that have not moved (`08_notification.md` §11).
///
/// **Nothing is approved by waiting.** The reminder goes out and the decision
/// stays with a person — an approval that happens by expiry is not one.
///
/// Returns how many reminders were raised.
pub async fn remind_stalled(db: &Db) -> usize {
    let Ok(users) = db.list_all_active_users().await else {
        return 0;
    };

    let mut raised = 0;
    let mut seen: Vec<String> = Vec::new();
    for user in users {
        let Ok(waiting) = db.requests_awaiting(&user).await else {
            continue;
        };
        for request in waiting {
            let key = request.id.as_str().to_string();
            // 同じ申請を、候補者の数だけ数えない。
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            raised += chase(db, &request).await;
        }
    }
    raised
}

/// One stalled request.
async fn chase(db: &Db, request: &Request) -> usize {
    let Some(form) = db.find_request_form(&request.form).await.ok().flatten() else {
        return 0;
    };
    let Some(after_days) = form.remind_after_days else {
        return 0;
    };
    let Some(submitted) = request.submitted_at else {
        return 0;
    };
    let waited = (chrono::Utc::now() - submitted).num_days();
    if waited < i64::from(after_days) {
        return 0;
    }

    let Some(step) = request.awaiting() else {
        return 0;
    };
    // 同じ段では1日1回まで。何度も送ると読まれなくなる。
    let key = format!(
        "{}-{}-{}",
        request.id.as_str(),
        step.order,
        chrono::Utc::now().date_naive()
    );
    if db
        .notification_exists(NotificationCategory::RequestReminder, &key)
        .await
        .unwrap_or(false)
    {
        return 0;
    }

    let mut recipients = step.candidates.clone();
    // さらに同じ日数が過ぎたら、申請者にも知らせる。止まっていることを伝える。
    if waited >= i64::from(after_days) * 2 && !recipients.contains(&request.applicant) {
        recipients.push(request.applicant.clone());
    }

    let summary = format!("{}日間、承認されていません：{}", waited, request.form_name);
    db.notify(
        &recipients,
        &NewNotification {
            category: NotificationCategory::RequestReminder,
            source_kind: NotificationSource::Request,
            source: &key,
            actor: None,
            summary: &summary,
        },
    )
    .await
    .unwrap_or(0)
}
