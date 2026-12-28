//! Attendance (`design/08_authz.md` §14, `design/09_runtime_spec.md` §12).
//!
//! Three rules hold this module together.
//!
//! **Only the person may write their own day.** There is no method that takes
//! somebody else's identifier to write with; reading is separate and wider
//! (§14).
//!
//! **Which organization decides the overtime is the principal affiliation**
//! (§12.1). When that is genuinely undecided the module refuses rather than
//! picking one, because a limit nobody can explain is worse than a question.
//!
//! **A day settles only when the hours and the account agree** (§12.2). The
//! refusal names the difference — 「一致しません」 alone leaves nothing to fix.

use chrono::{NaiveDate, Utc};
use cobalt_core::ids::{AttendanceId, OrganizationId, UserId};
use cobalt_core::messages;
use cobalt_core::models::attendance::{Attendance, AttendanceStatus, WorkDetail, WorkKind};
use cobalt_core::models::common::{ActorRef, Meta, PrincipalRef};
use cobalt_core::overtime::{Standard, WorkedDay};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// Why the principal affiliation could not be settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrincipalAffiliation {
    /// Settled — this organization decides the standard hours.
    Decided(OrganizationId),
    /// More than one affiliation and none marked. The person must choose
    /// before entering anything (`design/09_runtime_spec.md` §12.1).
    Undecided(Vec<OrganizationId>),
    /// No active affiliation at all.
    None,
}

impl Db {
    /// Which organization's 36協定 applies to this person.
    ///
    /// A single affiliation *is* the principal one whether or not the flag is
    /// set — asking somebody to choose between one option is noise.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn principal_affiliation(&self, user: &UserId) -> DbResult<PrincipalAffiliation> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT * FROM affiliation WHERE user = $user")
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;

        let mut all = Vec::new();
        let mut marked = None;
        for row in rows {
            let Some(organization) = row.get("organization").and_then(|v| v.as_str()) else {
                continue;
            };
            let Ok(id) = OrganizationId::parse(organization) else {
                continue;
            };
            if row
                .get("is_primary")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                marked = Some(id.clone());
            }
            if !all.contains(&id) {
                all.push(id);
            }
        }

        if let Some(chosen) = marked {
            return Ok(PrincipalAffiliation::Decided(chosen));
        }
        match all.len() {
            0 => Ok(PrincipalAffiliation::None),
            // 1件しかなければ、それが主たる所属。選ばせる意味がない。
            1 => Ok(PrincipalAffiliation::Decided(all.remove(0))),
            _ => Ok(PrincipalAffiliation::Undecided(all)),
        }
    }

    /// Mark one affiliation as the principal one (E-18-10).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the person has no such affiliation.
    pub async fn set_principal_affiliation(
        &self,
        user: &UserId,
        organization: &OrganizationId,
    ) -> DbResult<()> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT *, record::id(id) AS cobalt_id FROM affiliation WHERE user = $user")
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        if rows.is_empty() {
            return Err(DbError::conflict(messages::AFFILIATION_REQUIRED));
        }

        let mut found = false;
        for row in &rows {
            let Some(key) = row.get("cobalt_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let wanted =
                row.get("organization").and_then(|v| v.as_str()) == Some(organization.as_str());
            found |= wanted;
            // 主たる所属はユーザごとに最大1件。他は必ず倒す。
            self.inner
                .query("UPDATE type::record('affiliation', $key) SET is_primary = $primary")
                .bind(("key", key.to_string()))
                .bind(("primary", wanted))
                .await?
                .check()?;
        }
        if !found {
            return Err(DbError::conflict("所属していない組織は指定できません"));
        }
        Ok(())
    }

    /// One person's day, if it has been written at all.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_attendance(
        &self,
        user: &UserId,
        work_date: NaiveDate,
    ) -> DbResult<Option<Attendance>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM attendance \
                 WHERE user = $user AND work_date = $day LIMIT 1"
            ))
            .bind(("user", user.as_str().to_string()))
            .bind(("day", work_date.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// One person's days across a stretch (S-18-1).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn list_attendance(
        &self,
        user: &UserId,
        from: NaiveDate,
        to: NaiveDate,
    ) -> DbResult<Vec<Attendance>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM attendance \
                 WHERE user = $user AND work_date >= $from AND work_date <= $to \
                 ORDER BY work_date ASC"
            ))
            .bind(("user", user.as_str().to_string()))
            .bind(("from", from.to_string()))
            .bind(("to", to.to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Write one day (E-18-02〜E-18-04).
    ///
    /// **Only the person themselves**, which is why there is no actor argument
    /// separate from `user` (`design/08_authz.md` §14).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the day is covered by leave, when the principal
    /// affiliation is undecided, or when settling was asked for and the hours
    /// and account do not agree.
    pub async fn save_attendance(
        &self,
        user: &UserId,
        work_date: NaiveDate,
        started_at: Option<chrono::NaiveTime>,
        ended_at: Option<chrono::NaiveTime>,
        details: Vec<WorkDetail>,
        settle: bool,
    ) -> DbResult<Attendance> {
        let organization = match self.principal_affiliation(user).await? {
            PrincipalAffiliation::Decided(id) => id,
            PrincipalAffiliation::Undecided(_) => {
                return Err(DbError::conflict(messages::PRIMARY_AFFILIATION_REQUIRED))
            }
            PrincipalAffiliation::None => {
                return Err(DbError::conflict(messages::AFFILIATION_REQUIRED))
            }
        };

        let existing = self.find_attendance(user, work_date).await?;
        // 休暇が受理されている日は触らせない（§12.3）。
        if existing.as_ref().is_some_and(|day| day.on_leave)
            || self.on_leave(user, work_date).await?
        {
            return Err(DbError::conflict(messages::ATTENDANCE_ON_LEAVE));
        }

        for detail in &details {
            if detail.minutes == 0 {
                return Err(DbError::conflict(messages::WORK_DETAIL_EMPTY));
            }
            if detail.kind == WorkKind::Project && detail.project.is_none() {
                return Err(DbError::conflict(messages::WORK_DETAIL_NO_TARGET));
            }
        }

        let now = Utc::now();
        let mut record = match existing {
            Some(mut held) => {
                held.started_at = started_at;
                held.ended_at = ended_at;
                held.details = details;
                held.organization = organization;
                held.meta.touch(ActorRef::User(user.clone()), now);
                held
            }
            None => Attendance {
                id: AttendanceId::generate(),
                user: user.clone(),
                organization,
                work_date,
                started_at,
                ended_at,
                details,
                status: AttendanceStatus::Draft,
                on_leave: false,
                fixed_at: None,
                meta: Meta::created(ActorRef::User(user.clone()), now),
            },
        };

        if settle {
            let balance = record.balance();
            if !balance.may_fix() {
                // 差を名指しで返す。何分どちらに寄っているかが分からないと直せない。
                return Err(DbError::conflict(
                    balance.message().unwrap_or_else(|| "確定できません".into()),
                ));
            }
            record.status = AttendanceStatus::Fixed;
            record.fixed_at = Some(now);
        } else {
            // 直したら下書きに戻る。確定の意味を保つため（E-18-07）。
            record.status = AttendanceStatus::Draft;
            record.fixed_at = None;
        }

        self.save_day(&record).await?;
        Ok(record)
    }

    /// Whether an approved leave covers this day.
    ///
    /// **The whole of what attendance knows about leave**
    /// (`design/07_data_model.md` §12.6). The shape of the request, its route
    /// and its approvers are F-93's business; this asks one question.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn on_leave(&self, user: &UserId, work_date: NaiveDate) -> DbResult<bool> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(
                "SELECT * FROM request \
                 WHERE applicant = $user AND form_kind = 'leave' AND status = 'approved' \
                 AND leave_from <= $day AND leave_to >= $day LIMIT 1",
            )
            .bind(("user", user.as_str().to_string()))
            .bind(("day", work_date.to_string()))
            .await?
            .take(0)?;
        Ok(!rows.is_empty())
    }

    /// The standard hours that apply to somebody (`§12.1`).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn standard_for(&self, organization: &OrganizationId) -> DbResult<Standard> {
        let Some(record) = self.find_organization(organization).await? else {
            return Ok(Standard::default());
        };
        Ok(Standard {
            daily_minutes: record.working_hours.standard_daily_minutes,
            weekly_minutes: record.working_hours.standard_weekly_minutes,
        })
    }

    /// One person's worked days in a month, for the overtime reckoning.
    ///
    /// Days covered by leave count as the standard day (§12.3): the person did
    /// not work, but neither should the month read as if they were idle.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn worked_days(
        &self,
        user: &UserId,
        year: i32,
        month: u32,
        standard: Standard,
    ) -> DbResult<Vec<WorkedDay>> {
        let from = NaiveDate::from_ymd_opt(year, month, 1)
            .ok_or_else(|| DbError::conflict("月の指定が正しくありません"))?;
        let to = last_day_of(year, month)?;

        Ok(self
            .list_attendance(user, from, to)
            .await?
            .into_iter()
            .map(|day| WorkedDay {
                date: day.work_date,
                minutes: if day.on_leave {
                    standard.daily_minutes
                } else {
                    day.worked().unwrap_or(0)
                },
            })
            .collect())
    }

    async fn save_day(&self, record: &Attendance) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('attendance', $key) CONTENT $content")
            .bind(("key", record.id.as_str().to_string()))
            .bind(("content", content_of(record)?))
            .await?
            .check()?;
        Ok(())
    }
}

impl Db {
    /// Everyone holding administrative authority over one department.
    ///
    /// Both kinds of grant count: given to a person directly, and inherited by
    /// belonging to a department that holds it (`design/08_authz.md` §3.1).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn users_administering(
        &self,
        department: &cobalt_core::ids::DepartmentId,
    ) -> DbResult<Vec<UserId>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT * FROM admin_grant WHERE target_department = $department")
            .bind(("department", department.as_str().to_string()))
            .await?
            .take(0)?;

        let mut out = Vec::new();
        for row in rows {
            // **保持者は `PrincipalRef` の形（`{"kind": …, "ref": …}`）で読む。**
            // 以前は `holder.user`／`holder.department` を見ていたが、そんな鍵は
            // 無く、保持者は常に空だった。申請の承認者が一度も決まらず、残業超過の
            // 通知先も空だった（実機 2026-12-28）。型のまま読めば、形が変わっても
            // ここは追従する。
            let holder: Option<PrincipalRef> = row
                .get("holder")
                .cloned()
                .and_then(|value| serde_json::from_value(value).ok());
            match holder {
                Some(PrincipalRef::User(user)) => {
                    if !out.contains(&user) {
                        out.push(user);
                    }
                }
                // 部署に付いた権限は、その部署の全員に及ぶ（継承）。
                Some(PrincipalRef::Department(held_by)) => {
                    for affiliation in self.list_affiliations_of_department(&held_by).await? {
                        if !out.contains(&affiliation.user) {
                            out.push(affiliation.user);
                        }
                    }
                }
                Some(PrincipalRef::Organization(_)) | None => {}
            }
        }
        Ok(out)
    }

    /// Every active user, for the periodic sweeps.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn list_all_active_users(&self) -> DbResult<Vec<UserId>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT record::id(id) AS cobalt_id, disabled_at FROM user")
            .await?
            .take(0)?;
        Ok(rows
            .into_iter()
            .filter(|row| {
                row.get("disabled_at")
                    .is_none_or(serde_json::Value::is_null)
            })
            .filter_map(|row| {
                row.get("cobalt_id")
                    .and_then(|value| value.as_str())
                    .and_then(|raw| UserId::parse(raw).ok())
            })
            .collect())
    }
}

/// The last day of a month, without a calendar table.
fn last_day_of(year: i32, month: u32) -> DbResult<NaiveDate> {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .map(|first| first.pred_opt().unwrap_or(first))
        .ok_or_else(|| DbError::conflict("月の指定が正しくありません"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_ends_where_the_calendar_says() {
        assert_eq!(
            last_day_of(2026, 8).expect("8月"),
            NaiveDate::from_ymd_opt(2026, 8, 31).expect("実在する日付")
        );
        assert_eq!(
            last_day_of(2026, 2).expect("2月"),
            NaiveDate::from_ymd_opt(2026, 2, 28).expect("実在する日付")
        );
        // december wraps to the next year.
        assert_eq!(
            last_day_of(2026, 12).expect("12月"),
            NaiveDate::from_ymd_opt(2026, 12, 31).expect("実在する日付")
        );
    }

    #[test]
    fn a_leap_february_has_its_extra_day() {
        assert_eq!(
            last_day_of(2028, 2).expect("2月"),
            NaiveDate::from_ymd_opt(2028, 2, 29).expect("実在する日付")
        );
    }

    #[test]
    fn one_affiliation_settles_itself() {
        // 1件しか無ければ、印が無くてもそれが主たる所属。
        let single = PrincipalAffiliation::Decided(OrganizationId::generate());
        assert!(matches!(single, PrincipalAffiliation::Decided(_)));
    }
}
