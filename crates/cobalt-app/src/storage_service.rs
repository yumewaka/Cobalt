//! Bringing the storage tree in line with the records (SSR only).
//!
//! `design/09_runtime_spec.md` §2.3 asks for this at startup, and E-14-01 asks
//! for the same thing the moment a root is named on S-14-1 — the two are the
//! same job, so they share one implementation. It is idempotent: a call with
//! nothing to fix does nothing.
//!
//! A failure on one directory is reported and stepped over. One unwritable
//! organization must not stop an instance from starting, nor stop the setting
//! that was just saved from taking effect.

use cobalt_core::ids::UserId;
use cobalt_db::Db;
use cobalt_storage::StorageRoot;
use tracing::warn;

/// Give every active organization and person the directory their records say
/// they have.
pub async fn reconcile(db: &Db, root: &StorageRoot) {
    // The rows carry an author, and here that is the instance's own
    // administrator rather than whoever happens to be logged in.
    let Some(actor) = system_actor(db).await else {
        warn!("「管理者」組織のメンバーが見つからず、ストレージの検査を省略しました");
        return;
    };

    let organizations = match db.list_organizations(false).await {
        Ok(organizations) => organizations,
        Err(error) => {
            warn!(%error, "組織一覧を取得できず、ディレクトリの検査を省略しました");
            return;
        }
    };
    for organization in &organizations {
        if let Err(error) = db
            .provision_organization_storage(&organization.id, Some(root), &actor)
            .await
        {
            warn!(
                organization = %organization.name,
                %error,
                "組織名ディレクトリを用意できませんでした"
            );
        }
    }

    // Personal areas, for everyone who is still active.
    let mut people = Vec::new();
    for organization in &organizations {
        match db.list_users_of_organization(&organization.id).await {
            Ok(found) => people.extend(
                found
                    .into_iter()
                    .filter(|user| user.meta.is_active())
                    .map(|user| user.id),
            ),
            Err(error) => warn!(%error, "利用者一覧を取得できませんでした"),
        }
    }
    people.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    people.dedup();
    for user in people {
        if let Err(error) = db.provision_user_storage(&user, Some(root), &actor).await {
            warn!(%user, %error, "個人用領域を用意できませんでした");
        }
    }
}

/// A user to attribute these writes to: the first active member of the
/// 「管理者」 organization.
pub async fn system_actor(db: &Db) -> Option<UserId> {
    let organization = db.system_admin_organization().await.ok().flatten()?;
    let members = db.list_users_of_organization(&organization.id).await.ok()?;
    members
        .into_iter()
        .find(|user| user.meta.is_active())
        .map(|user| user.id)
}
