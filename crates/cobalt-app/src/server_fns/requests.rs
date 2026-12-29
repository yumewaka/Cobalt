//! ワークフロー・申請（F-93, screens S-19）.
//!
//! The applicant never names an approver. Submitting builds the route from the
//! organization chart and freezes it (`design/09_runtime_spec.md` §13.1), so
//! this module's job is to carry values in and decisions back — not to decide
//! who sees what next.

use leptos::prelude::*;

use crate::server_fns::views::{
    DelegationView, FormEdit, FormFieldView, RequestDetailView, RequestFormView, RequestRowView,
};

/// The forms the caller may submit (S-19-3).
#[server(ListRequestForms, "/api")]
pub async fn list_request_forms() -> Result<Vec<(String, String, String)>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let app = state();
    let mut out = Vec::new();
    let mut organizations: Vec<_> = context.organizations.iter().cloned().collect();
    organizations.sort_by(|left, right| left.as_str().cmp(right.as_str()));

    for organization in organizations {
        for form in app
            .db
            .list_request_forms(&organization)
            .await
            .map_err(to_server_error)?
        {
            out.push((
                form.id.as_str().to_string(),
                form.name,
                form.kind.as_wire().to_string(),
            ));
        }
    }
    Ok(out)
}

/// The inputs one form asks for (C-19-03).
#[server(GetFormFields, "/api")]
pub async fn get_form_fields(form_id: String) -> Result<Vec<FormFieldView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::RequestFormId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&form_id, RequestFormId::parse)?;
    let Some(form) = app
        .db
        .find_request_form(&id)
        .await
        .map_err(to_server_error)?
        .filter(|form| form.meta.is_active())
    else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };
    if !context.belongs_to_organization(&form.organization) {
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }

    Ok(form
        .fields
        .into_iter()
        .map(|field| FormFieldView {
            key: field.key,
            label: field.label,
            field_type: field.field_type.as_wire().to_string(),
            required: field.required,
            choices: field.choices,
        })
        .collect())
}

/// Submit a request (E-19-01, E-19-02).
#[server(SubmitRequest, "/api")]
pub async fn submit_request(form_id: String, values: String) -> Result<String, ServerFnError> {
    use crate::request_service::notify_pending;
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::RequestFormId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&form_id, RequestFormId::parse)?;
    let entered: std::collections::BTreeMap<String, String> = serde_json::from_str(&values)
        .map_err(|_| ServerFnError::new("入力内容を読み取れませんでした"))?;

    let request = app
        .db
        .submit_request(&context.user, &id, entered)
        .await
        .map_err(to_server_error)?;
    notify_pending(&app.db, &request).await;
    Ok(request.id.as_str().to_string())
}

/// The requests the caller made (S-19-1).
#[server(MyRequests, "/api")]
pub async fn my_requests() -> Result<Vec<RequestRowView>, ServerFnError> {
    use crate::request_service::row_view;
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let app = state();
    let mut rows = Vec::new();
    for request in app
        .db
        .requests_by(&context.user)
        .await
        .map_err(to_server_error)?
    {
        rows.push(row_view(&app.db, &request).await?);
    }
    Ok(rows)
}

/// The requests waiting on the caller (S-19-2).
#[server(RequestsAwaitingMe, "/api")]
pub async fn requests_awaiting_me() -> Result<Vec<RequestRowView>, ServerFnError> {
    use crate::request_service::row_view;
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let app = state();
    let mut rows = Vec::new();
    for request in app
        .db
        .requests_awaiting(&context.user)
        .await
        .map_err(to_server_error)?
    {
        rows.push(row_view(&app.db, &request).await?);
    }
    Ok(rows)
}

/// One request in full (S-19-3).
#[server(GetRequest, "/api")]
pub async fn get_request(request_id: String) -> Result<RequestDetailView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::RequestId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&request_id, RequestId::parse)?;
    let request = app
        .db
        .require_visible_request(&context.user, &id)
        .await
        .map_err(to_server_error)?;

    let mut steps = Vec::new();
    for step in &request.steps {
        let mut names = Vec::new();
        for candidate in &step.candidates {
            names.push(actor_label(&app.db, candidate).await?);
        }
        let decided_by = match &step.decided_by {
            Some(user) => actor_label(&app.db, user).await?,
            None => String::new(),
        };
        let on_behalf_of = match &step.on_behalf_of {
            Some(user) => actor_label(&app.db, user).await?,
            None => String::new(),
        };
        steps.push(crate::server_fns::views::StepView {
            order: step.order,
            candidates: names,
            decision: decision_word(step.decision).to_string(),
            decided_by,
            // 誰の権限で誰が決めたかを両方残す（07 §13.5）。
            on_behalf_of,
            decided_at: step
                .decided_at
                .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_default(),
            comment: step.comment.clone(),
            skipped_reason: step.skipped_reason.clone(),
            current: step.order == request.current_step,
        });
    }

    let acting_for = app
        .db
        .delegating_to(&context.user)
        .await
        .map_err(to_server_error)?;
    Ok(RequestDetailView {
        request_id: request.id.as_str().to_string(),
        form_id: request.form.as_str().to_string(),
        form_name: request.form_name.clone(),
        applicant: actor_label(&app.db, &request.applicant).await?,
        status: status_word(request.status).to_string(),
        fields: request
            .form_fields
            .iter()
            .map(|field| FormFieldView {
                key: field.key.clone(),
                label: field.label.clone(),
                field_type: field.field_type.as_wire().to_string(),
                required: field.required,
                choices: field.choices.clone(),
            })
            .collect(),
        values: request.values.clone().into_iter().collect(),
        steps,
        submitted_at: request
            .submitted_at
            .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default(),
        // どれも画面の推測ではなくサーバの答え。
        can_decide: request.awaits(&context.user)
            || acting_for.iter().any(|principal| request.awaits(principal)),
        can_withdraw: request.applicant == context.user
            && matches!(
                request.status,
                cobalt_core::models::request::RequestStatus::Draft
                    | cobalt_core::models::request::RequestStatus::Pending
            ),
        can_edit: request.applicant == context.user && request.editable(),
        is_mine: request.applicant == context.user,
    })
}

/// Correct a returned request and send it on from the same step (E-19-07).
#[server(ResubmitRequest, "/api")]
pub async fn resubmit_request(request_id: String, values: String) -> Result<(), ServerFnError> {
    use crate::request_service::notify_pending;
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::RequestId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&request_id, RequestId::parse)?;
    let entered: std::collections::BTreeMap<String, String> = serde_json::from_str(&values)
        .map_err(|_| ServerFnError::new("入力内容を読み取れませんでした"))?;

    let request = app
        .db
        .resubmit_request(&context.user, &id, entered)
        .await
        .map_err(to_server_error)?;
    // 戻った段の候補者へ、改めて知らせる。
    notify_pending(&app.db, &request).await;
    Ok(())
}

/// Approve, reject or send back (E-19-03〜E-19-05).
#[server(DecideRequest, "/api")]
pub async fn decide_request(
    request_id: String,
    decision: String,
    comment: String,
) -> Result<(), ServerFnError> {
    use crate::request_service::{notify_decided, notify_pending};
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::RequestId;
    use cobalt_core::models::request::{RequestStatus, StepDecision};

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&request_id, RequestId::parse)?;
    let wanted = match decision.as_str() {
        "approve" => StepDecision::Approved,
        "reject" => StepDecision::Rejected,
        "return" => StepDecision::Returned,
        _ => return Err(ServerFnError::new("判断を選んでください")),
    };

    let request = app
        .db
        .decide_request(&context.user, &id, wanted, &comment)
        .await
        .map_err(to_server_error)?;

    match request.status {
        // まだ続くなら、次の段の人へ。
        RequestStatus::Pending => {
            if wanted == StepDecision::Returned {
                notify_decided(&app.db, &request, &context.user, "returned").await;
            } else {
                notify_pending(&app.db, &request).await;
            }
        }
        RequestStatus::Approved => {
            notify_decided(&app.db, &request, &context.user, "approved").await;
        }
        RequestStatus::Rejected => {
            notify_decided(&app.db, &request, &context.user, "rejected").await;
        }
        RequestStatus::Draft | RequestStatus::Withdrawn => {}
    }
    Ok(())
}

/// Withdraw a request (E-19-08).
#[server(WithdrawRequest, "/api")]
pub async fn withdraw_request(request_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::RequestId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&request_id, RequestId::parse)?;
    app.db
        .withdraw_request(&context.user, &id)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

// --- 内側の道具 ------------------------------------------------------------

#[cfg(feature = "ssr")]
const fn status_word(status: cobalt_core::models::request::RequestStatus) -> &'static str {
    use cobalt_core::models::request::RequestStatus as S;
    match status {
        S::Draft => "draft",
        S::Pending => "pending",
        S::Approved => "approved",
        S::Rejected => "rejected",
        S::Withdrawn => "withdrawn",
    }
}

#[cfg(feature = "ssr")]
const fn decision_word(decision: cobalt_core::models::request::StepDecision) -> &'static str {
    use cobalt_core::models::request::StepDecision as D;
    match decision {
        D::Pending => "pending",
        D::Approved => "approved",
        D::Rejected => "rejected",
        D::Returned => "returned",
        D::Skipped => "skipped",
    }
}

// --- 様式の管理（S-19-4） --------------------------------------------------

/// The forms the caller may edit, with their definitions (S-19-4).
///
/// Separate from [`list_request_forms`], which answers 「何を申請できるか」 for
/// everybody. This one answers 「何を直せるか」 and is narrowed by
/// [`can_manage_request_forms`](cobalt_core::authz::can_manage_request_forms).
#[server(ListManagedForms, "/api")]
pub async fn list_managed_forms() -> Result<Vec<RequestFormView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_manage_request_forms;

    let context = require_context().await?;
    let app = state();

    // 所属と管理範囲の両方を見る。所属していない組織を管理することはあり、
    // その場合も様式は直せる（08_authz §15.2）。「管理者」組織の人は全組織
    // （`form_organizations` と同じ範囲——候補と一覧がずれると、作った様式が
    // 作った本人に見えない。実機 2026-12-28）。
    let mut organizations: Vec<_> = if context.is_system_admin {
        app.db
            .list_organizations(false)
            .await
            .map_err(to_server_error)?
            .into_iter()
            .map(|organization| organization.id)
            .collect()
    } else {
        context
            .organizations
            .iter()
            .chain(context.admin_organizations.iter())
            .cloned()
            .collect()
    };
    organizations.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    organizations.dedup();

    let mut out = Vec::new();
    for organization in organizations {
        if !can_manage_request_forms(&context, &organization) {
            continue;
        }
        let label = app
            .db
            .find_organization(&organization)
            .await
            .map_err(to_server_error)?
            .map_or_else(|| organization.as_str().to_string(), |found| found.name);
        for form in app
            .db
            .list_request_forms(&organization)
            .await
            .map_err(to_server_error)?
        {
            out.push(RequestFormView {
                form_id: form.id.as_str().to_string(),
                name: form.name,
                kind: form.kind.as_wire().to_string(),
                steps: form.steps,
                remind_after_days: form
                    .remind_after_days
                    .map(|days| days.to_string())
                    .unwrap_or_default(),
                description: form.description,
                fields: form
                    .fields
                    .into_iter()
                    .map(|field| FormFieldView {
                        key: field.key,
                        label: field.label,
                        field_type: field.field_type.as_wire().to_string(),
                        required: field.required,
                        choices: field.choices,
                    })
                    .collect(),
                organization: label.clone(),
            });
        }
    }
    Ok(out)
}

/// The organizations whose forms the caller may edit (S-19-4).
#[server(FormOrganizations, "/api")]
pub async fn form_organizations() -> Result<Vec<(String, String)>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_manage_request_forms;

    let context = require_context().await?;
    let app = state();

    // 「管理者」組織の人は全組織の様式を扱える（`can_manage_request_forms`）が、
    // 候補を所属と権限から集めると自分の組織しか出ず、他組織の様式を作れなかった
    // （実機 2026-12-28）。判断の関数と同じ範囲を候補にする。
    let mut organizations: Vec<_> = if context.is_system_admin {
        app.db
            .list_organizations(false)
            .await
            .map_err(to_server_error)?
            .into_iter()
            .map(|organization| organization.id)
            .collect()
    } else {
        context
            .organizations
            .iter()
            .chain(context.admin_organizations.iter())
            .cloned()
            .collect()
    };
    organizations.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    organizations.dedup();

    let mut out = Vec::new();
    for organization in organizations {
        if !can_manage_request_forms(&context, &organization) {
            continue;
        }
        let label = app
            .db
            .find_organization(&organization)
            .await
            .map_err(to_server_error)?
            .map_or_else(|| organization.as_str().to_string(), |found| found.name);
        out.push((organization.as_str().to_string(), label));
    }
    Ok(out)
}

/// Create or change a form (C-19-10, E-19-10).
#[server(SaveRequestForm, "/api")]
pub async fn save_request_form(edit: FormEdit) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::authz::can_manage_request_forms;
    use cobalt_core::ids::{OrganizationId, RequestFormId};
    use cobalt_core::models::request::{FieldType, FormField, FormKind};
    use cobalt_db::FormDraft;

    let context = require_context().await?;
    let app = state();

    // どの組織のものかは、編集なら既存の様式が決める。呼び出し側の申告で
    // 別の組織へ移せてはならない。
    let (id, organization) = match edit.form_id.trim() {
        "" => (
            None,
            parse_id(edit.organization_id.trim(), OrganizationId::parse)?,
        ),
        raw => {
            let id = parse_id(raw, RequestFormId::parse)?;
            let Some(existing) = app
                .db
                .find_request_form(&id)
                .await
                .map_err(to_server_error)?
            else {
                return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
            };
            (Some(id), existing.organization)
        }
    };

    if !can_manage_request_forms(&context, &organization) {
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }

    let remind_after_days = match edit.remind_after_days.trim() {
        "" => None,
        raw => Some(
            raw.parse::<u32>()
                .map_err(|_| ServerFnError::new("催促の日数は0以上の数値で入力してください"))?,
        ),
    };

    let fields = edit
        .fields
        .into_iter()
        .enumerate()
        .map(|(order, field)| FormField {
            key: field.key.trim().to_string(),
            label: field.label.trim().to_string(),
            field_type: FieldType::from_wire(&field.field_type),
            required: field.required,
            choices: field
                .choices
                .split('、')
                .map(str::trim)
                .filter(|choice| !choice.is_empty())
                .map(ToString::to_string)
                .collect(),
            order: u32::try_from(order).unwrap_or(u32::MAX),
        })
        .collect();

    let draft = FormDraft {
        name: edit.name,
        kind: FormKind::from_wire(&edit.kind),
        steps: edit.steps,
        fields,
        remind_after_days,
        description: edit.description,
    };

    let saved = app
        .db
        .save_request_form(&context.user, organization, id, &draft)
        .await
        .map_err(to_server_error)?;
    Ok(saved.id.as_str().to_string())
}

/// Retire a form (E-19-11).
///
/// Requests already travelling are untouched: their route and their inputs were
/// copied at submission (`design/07_data_model.md` §13.0).
#[server(DisableRequestForm, "/api")]
pub async fn disable_request_form(form_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::authz::can_manage_request_forms;
    use cobalt_core::ids::RequestFormId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&form_id, RequestFormId::parse)?;

    let Some(form) = app
        .db
        .find_request_form(&id)
        .await
        .map_err(to_server_error)?
    else {
        // 見つからないときと権限が無いときで答えを変えない（08_authz §11）。
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    };
    if !can_manage_request_forms(&context, &form.organization) {
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }

    app.db
        .disable_request_form(&context.user, &id)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

// --- 委任の設定（S-19-5） --------------------------------------------------

/// The caller's own delegations (C-19-12).
///
/// There is no argument naming whose to read. **Only your own** — an argument
/// would invite a caller to ask for somebody else's (`08_authz.md` §15.2).
#[server(MyDelegations, "/api")]
pub async fn my_delegations() -> Result<Vec<DelegationView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, to_server_error};

    let context = require_context().await?;
    let app = state();
    let today = chrono::Utc::now().date_naive();

    let mut out = Vec::new();
    for held in app
        .db
        .list_delegations(&context.user)
        .await
        .map_err(to_server_error)?
    {
        out.push(DelegationView {
            delegation_id: held.id.as_str().to_string(),
            delegate: actor_label(&app.db, &held.delegate).await?,
            delegate_id: held.delegate.as_str().to_string(),
            valid_from: held.valid_from.to_string(),
            valid_to: held.valid_to.to_string(),
            in_force: held.covers(today),
        });
    }
    Ok(out)
}

/// Arrange or correct one (C-19-12, E-19-12).
#[server(SaveDelegation, "/api")]
pub async fn save_delegation(
    delegation_id: String,
    delegate_id: String,
    valid_from: String,
    valid_to: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{DelegationId, UserId};

    let context = require_context().await?;
    let app = state();

    let replacing = match delegation_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DelegationId::parse)?),
    };
    let delegate = parse_id(delegate_id.trim(), UserId::parse)?;
    let from = parse_day(&valid_from)?;
    let to = parse_day(&valid_to)?;

    // 本人のものだけを触る。`context.user` を渡すこと自体が §15.2 の実装で、
    // 誰の委任かを引数で受け取らないのはそのため。
    app.db
        .save_delegation(&context.user, &delegate, from, to, replacing)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

/// Withdraw one (C-19-12).
#[server(DeleteDelegation, "/api")]
pub async fn delete_delegation(delegation_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::DelegationId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&delegation_id, DelegationId::parse)?;

    app.db
        .disable_delegation(&context.user, &id)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

/// A date that must be present.
#[cfg(feature = "ssr")]
fn parse_day(raw: &str) -> Result<chrono::NaiveDate, ServerFnError> {
    raw.trim()
        .parse::<chrono::NaiveDate>()
        .map_err(|_| ServerFnError::new("日付を選んでください"))
}
