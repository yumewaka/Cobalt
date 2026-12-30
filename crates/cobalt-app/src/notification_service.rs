//! Delivering notifications beyond the notification centre (SSR only).
//!
//! `design/08_notification.md` §4.2 draws a line this module exists to hold:
//! **a notification mail carries the summary and a link, never the content**.
//! The body of a chat message, the body of a mail, the contents of a file —
//! none of it goes out this way, because mail leaves the system entirely and
//! nothing downstream re-checks who may read it
//! (`design/05_non_functional.md` §8).
//!
//! The in-app row is written before any of this runs, so a failure here loses
//! nothing: the notification is already in the centre, and §4.2 says to keep
//! it and carry on.

use chrono::Utc;
use cobalt_core::delivery::{channels_for, Available};
use cobalt_core::models::notification::{DeliveryChannel, Notification};
use cobalt_db::Db;
use tracing::warn;

/// Work out which routes a notification takes and use them.
///
/// Returns the channels actually delivered, which the caller records on the
/// row (§3 step 6).
pub async fn deliver(db: &Db, notification: &Notification) -> Vec<DeliveryChannel> {
    let preference = match db.notification_preference(&notification.recipient).await {
        Ok(preference) => Some(preference),
        Err(error) => {
            warn!(%error, "通知設定を読めませんでした。既定で配信します");
            None
        }
    };

    let setting = db.system_setting().await.ok();
    let smtp_configured = setting
        .as_ref()
        .is_some_and(|setting| setting.smtp.is_some() && setting.smtp_from_address.is_some());
    let has_push_subscription = db
        .push_subscriptions(&notification.recipient)
        .await
        .is_ok_and(|subscriptions| !subscriptions.is_empty());

    // 静かな時間帯は利用者の時計で判断する。表示のタイムゾーンは
    // ブラウザ側の話なので（§7）、サーバは UTC の壁時計で見る。
    let now = Utc::now().time();
    let channels = channels_for(
        notification.category,
        preference.as_ref(),
        Available {
            smtp_configured,
            has_push_subscription,
        },
        now,
    );

    let mut delivered = vec![DeliveryChannel::InApp];
    if channels.contains(&DeliveryChannel::Mail) && send_mail(db, notification).await {
        delivered.push(DeliveryChannel::Mail);
    }
    if channels.contains(&DeliveryChannel::Push) {
        let cipher = &crate::state::current().cipher;
        if crate::push_service::send_all(db, cipher, notification, route_for(notification)).await {
            delivered.push(DeliveryChannel::Push);
        }
    }
    delivered
}

/// Send one notification by mail through the system-wide SMTP settings.
///
/// Returns whether it went. A failure is logged and swallowed: §4.2 keeps the
/// notification either way, and the person still sees it in the centre.
async fn send_mail(db: &Db, notification: &Notification) -> bool {
    let Ok(setting) = db.system_setting().await else {
        return false;
    };
    let (Some(smtp), Some(from)) = (setting.smtp.clone(), setting.smtp_from_address.clone()) else {
        return false;
    };
    let Ok(Some(user)) = db.find_user(&notification.recipient).await else {
        return false;
    };

    let cipher = &crate::state::current().cipher;
    let Ok(password) = cipher.open(&smtp.password_enc) else {
        warn!("SMTP のパスワードを復号できませんでした");
        return false;
    };

    let outgoing = cobalt_mail::Outgoing {
        from_name: "cobalt".to_string(),
        from_address: from,
        to: vec![user.email.clone()],
        subject: format!("［cobalt］{}", notification.summary),
        body: mail_body(notification),
        ..cobalt_mail::Outgoing::default()
    };

    match cobalt_mail::send(
        cobalt_mail::Credentials {
            config: &smtp,
            password: &password,
        },
        &outgoing,
    )
    .await
    {
        Ok(_) => true,
        Err(error) => {
            // 本文も宛先も出さない。通知の中身は記録に残さない（05 §8）。
            warn!(%error, category = ?notification.category, "通知メールを送信できませんでした");
            false
        }
    }
}

/// What the notification mail says (§4.2).
///
/// The summary and a path — deliberately not an absolute URL. The public
/// address of an instance is not a setting cobalt holds (`08_notification.md`
/// §8.1 leaves it open), and guessing one from a request would put whatever
/// host header arrived into a mail.
fn mail_body(notification: &Notification) -> String {
    let where_to = path_for(notification);
    format!(
        "{summary}\n\n\
         cobalt を開いて {where_to} をご確認ください。\n\n\
         ——\n\
         この案内は cobalt の通知設定によって送信されています。\n\
         受け取り方は「個人設定 › 通知設定」で変更できます。",
        summary = notification.summary,
    )
}

/// Which screen a notification points at (`screen_notification.md` §3).
pub fn path_for(notification: &Notification) -> &'static str {
    use cobalt_core::models::notification::NotificationSource;
    match notification.source_kind {
        NotificationSource::Message => "チャット",
        NotificationSource::Event => "スケジュール",
        NotificationSource::Meeting => "Web会議",
        NotificationSource::MailAccount => "メール",
        NotificationSource::StorageNode => "Webストレージ",
        NotificationSource::WikiPage => "Wiki",
        NotificationSource::Issue => "課題",
        NotificationSource::Attendance => "勤怠",
        NotificationSource::Request => "申請",
        NotificationSource::User => "個人設定",
        NotificationSource::System => "システム設定",
    }
}

/// The path a push notification opens when pressed (`screen_notification.md` §3).
pub fn route_for(notification: &Notification) -> &'static str {
    use cobalt_core::models::notification::NotificationSource;
    match notification.source_kind {
        NotificationSource::Message => "/chat",
        NotificationSource::Event => "/schedule",
        NotificationSource::Meeting => "/meeting",
        NotificationSource::MailAccount => "/mail",
        NotificationSource::StorageNode => "/storage",
        NotificationSource::WikiPage => "/wiki",
        NotificationSource::Issue => "/issues",
        NotificationSource::Attendance => "/attendance",
        NotificationSource::Request => "/requests",
        NotificationSource::User => "/account",
        NotificationSource::System => "/settings",
    }
}

/// Deliver everything that has not been through this step yet.
///
/// Returns how many were handled. Called from the periodic job rather than
/// from wherever a notification is raised: sending a chat message must not
/// wait on an SMTP server, and the in-app row — the one §5 of
/// `design/05_non_functional.md` gives three seconds — is already written by
/// the time this runs.
///
/// A notification is marked as handled whatever happened, so a failed mail is
/// not retried forever. §4.2 keeps the notification either way.
pub async fn deliver_pending(db: &Db, limit: usize) -> usize {
    let pending = match db.undelivered_notifications(limit).await {
        Ok(pending) => pending,
        Err(error) => {
            warn!(%error, "未配信の通知を取得できませんでした");
            return 0;
        }
    };

    let mut handled = 0;
    for notification in pending {
        let delivered = deliver(db, &notification).await;
        if let Err(error) = db
            .record_delivery(notification.id.as_str(), &delivered)
            .await
        {
            warn!(%error, "配信経路を記録できませんでした");
            // 記録できないものを数えない。次の回でまた拾われる。
            continue;
        }
        handled += 1;
    }
    handled
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::ids::{NotificationId, UserId};
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};

    fn notification(summary: &str) -> Notification {
        Notification {
            id: NotificationId::generate(),
            recipient: UserId::generate(),
            category: NotificationCategory::Mention,
            source_kind: NotificationSource::Message,
            source: "MSG-XXXXXXXX".into(),
            actor: None,
            summary: summary.into(),
            read: false,
            read_at: None,
            occurred_at: Utc::now(),
            delivered_channels: Vec::new(),
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    #[test]
    fn the_mail_carries_the_summary_and_nothing_else() {
        let body = mail_body(&notification("田中 花子 があなたをメンションしました"));
        assert!(body.contains("田中 花子 があなたをメンションしました"));
        assert!(body.contains("チャット"), "行き先を示す");
        assert!(body.contains("通知設定"), "受け取り方の変え方を添える");
    }

    #[test]
    fn nothing_of_the_original_content_reaches_the_body() {
        // 要約だけを渡した以上、本文に紛れ込む余地が無いことを固定する。
        let body = mail_body(&notification("新着メール 3件"));
        assert!(!body.contains("MSG-"), "発生元のIDも出さない");
        assert_eq!(body.matches("新着メール 3件").count(), 1);
    }
}
