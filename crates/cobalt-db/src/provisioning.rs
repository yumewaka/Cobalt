//! Keeping the storage tree in step with the organization
//! (`design/09_runtime_spec.md` §3.1, `design/08_authz.md` §5.3).
//!
//! Creating an organization or registering a user has consequences on disk:
//! a directory per organization, a personal area per person, and a read
//! permission so the people in an organization can see its area. Those follow
//! automatically — an administrator never has to remember them
//! (`design/01_requirements.md` §8).
//!
//! The order is content first, metadata second (§2.2): a directory that could
//! not be created must not leave a record claiming it exists.

use cobalt_core::ids::{OrganizationId, UserId};
use cobalt_core::models::common::{ActorRef, PermissionLevel, PrincipalRef};
use cobalt_core::models::storage::NodeRole;
use cobalt_storage::{join_relative, StorageRoot, PERSONAL_ROOT_NAME};
use tracing::warn;

use crate::error::{DbError, DbResult};
use crate::storage_nodes::DirectorySpec;
use crate::store::Db;

/// How far the storage side of an operation got.
///
/// The storage root may be unconfigured (before the initial setup) or
/// unreachable (`design/09_runtime_spec.md` §11). Neither stops the
/// organization from being managed; the directories are filled in by the
/// startup reconciliation once the root is usable (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provisioned {
    /// Directories and permissions are in place.
    Complete,
    /// Records were written, but no directory exists yet because the root is
    /// not usable. The screen tells the operator so.
    Deferred,
}

impl Db {
    /// Prepare an organization's storage area.
    ///
    /// Creates `<組織名>/` and `<組織名>/個人用/`, and gives every active member
    /// of the organization read access to the former.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the directory cannot be created on a root that
    /// is otherwise usable — the caller must then abandon the whole operation
    /// (`design/screen_org.md` E-03-05).
    pub async fn provision_organization_storage(
        &self,
        organization: &OrganizationId,
        storage: Option<&StorageRoot>,
        actor: &UserId,
    ) -> DbResult<Provisioned> {
        let record = self
            .find_organization(organization)
            .await?
            .ok_or(DbError::NotFound)?;
        let org_path = record.name.clone();
        let personal_path = join_relative(&org_path, PERSONAL_ROOT_NAME)
            .map_err(|error| DbError::conflict(error.to_string()))?;

        let Some(root) = storage else {
            return Ok(Provisioned::Deferred);
        };

        // Content first: a record must never claim a directory that is absent.
        root.create_directory(&org_path).await.map_err(|error| {
            DbError::conflict(format!(
                "ストレージ領域を作成できませんでした。システム設定を確認してください（{error}）"
            ))
        })?;
        root.create_directory(&personal_path)
            .await
            .map_err(|error| {
                DbError::conflict(format!(
                    "ストレージ領域を作成できませんでした。システム設定を確認してください（{error}）"
                ))
            })?;

        let root_node = self.storage_root_node().await?;
        let org_node = self
            .ensure_directory_node(
                DirectorySpec {
                    fs_path: &org_path,
                    name: &record.name,
                    parent: Some(&root_node.id),
                    organization: Some(&record.id),
                    node_role: NodeRole::OrgRoot,
                    owner_user: None,
                },
                ActorRef::User(actor.clone()),
            )
            .await?;
        self.ensure_directory_node(
            DirectorySpec {
                fs_path: &personal_path,
                name: PERSONAL_ROOT_NAME,
                parent: Some(&org_node.id),
                organization: Some(&record.id),
                node_role: NodeRole::PersonalRoot,
                owner_user: None,
            },
            ActorRef::User(actor.clone()),
        )
        .await?;

        self.grant_organization_members_read(organization, actor)
            .await?;
        Ok(Provisioned::Complete)
    }

    /// Give every active member of an organization read access to its
    /// directory, skipping anyone who already has it or more
    /// (`design/08_authz.md` §5.3).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn grant_organization_members_read(
        &self,
        organization: &OrganizationId,
        actor: &UserId,
    ) -> DbResult<()> {
        let record = self
            .find_organization(organization)
            .await?
            .ok_or(DbError::NotFound)?;
        let Some(mut org_node) = self.find_storage_node_by_path(&record.name).await? else {
            return Ok(());
        };
        for affiliation in self.list_affiliations_of_organization(organization).await? {
            let is_active = self
                .find_user(&affiliation.user)
                .await?
                .is_some_and(|user| user.meta.is_active());
            if !is_active {
                continue;
            }
            self.grant_on_node_if_absent(
                &mut org_node,
                PrincipalRef::User(affiliation.user.clone()),
                PermissionLevel::View,
                actor,
            )
            .await?;
        }
        Ok(())
    }

    /// Prepare one user's storage: read access to each organization they
    /// belong to, and a personal area under the primary one
    /// (`design/09_runtime_spec.md` §3.1 steps 3–4).
    ///
    /// The personal area stays where it was first made even if the primary
    /// affiliation changes later, so existing references keep resolving.
    ///
    /// A failure here does not undo the user: they are registered, and the
    /// startup reconciliation completes the area (§3.1 note).
    ///
    /// # Errors
    /// Propagates a database failure. A storage failure is reported as
    /// [`Provisioned::Deferred`], not an error.
    pub async fn provision_user_storage(
        &self,
        user: &UserId,
        storage: Option<&StorageRoot>,
        actor: &UserId,
    ) -> DbResult<Provisioned> {
        let affiliations = self.list_affiliations_of_user(user).await?;
        let Some(root) = storage else {
            return Ok(Provisioned::Deferred);
        };

        let mut outcome = Provisioned::Complete;
        for affiliation in &affiliations {
            let Some(organization) = self.find_organization(&affiliation.organization).await?
            else {
                continue;
            };
            // The organization directory may be missing when the root was
            // configured after the organization was created.
            if root.create_directory(&organization.name).await.is_err() {
                outcome = Provisioned::Deferred;
                continue;
            }
            let root_node = self.storage_root_node().await?;
            let mut org_node = self
                .ensure_directory_node(
                    DirectorySpec {
                        fs_path: &organization.name,
                        name: &organization.name,
                        parent: Some(&root_node.id),
                        organization: Some(&organization.id),
                        node_role: NodeRole::OrgRoot,
                        owner_user: None,
                    },
                    ActorRef::User(actor.clone()),
                )
                .await?;
            self.grant_on_node_if_absent(
                &mut org_node,
                PrincipalRef::User(user.clone()),
                PermissionLevel::View,
                actor,
            )
            .await?;
        }

        // The personal area belongs to the primary affiliation, or to the only
        // one when none is marked primary.
        let home = affiliations
            .iter()
            .find(|affiliation| affiliation.is_primary)
            .or_else(|| affiliations.first());
        let Some(home) = home else {
            return Ok(outcome);
        };
        let Some(organization) = self.find_organization(&home.organization).await? else {
            return Ok(outcome);
        };

        let personal_root = match join_relative(&organization.name, PERSONAL_ROOT_NAME) {
            Ok(path) => path,
            Err(error) => {
                warn!(%error, "個人用領域のパスを組み立てられませんでした");
                return Ok(Provisioned::Deferred);
            }
        };
        let personal_path = match join_relative(&personal_root, user.as_str()) {
            Ok(path) => path,
            Err(error) => {
                warn!(%error, "個人用領域のパスを組み立てられませんでした");
                return Ok(Provisioned::Deferred);
            }
        };
        if root.create_directory(&personal_path).await.is_err() {
            warn!(user = %user, "個人用領域を作成できませんでした。次回の起動時検査で補完します");
            return Ok(Provisioned::Deferred);
        }

        let org_node = self.find_storage_node_by_path(&organization.name).await?;
        let personal_root_node = self
            .ensure_directory_node(
                DirectorySpec {
                    fs_path: &personal_root,
                    name: PERSONAL_ROOT_NAME,
                    parent: org_node.as_ref().map(|node| &node.id),
                    organization: Some(&organization.id),
                    node_role: NodeRole::PersonalRoot,
                    owner_user: None,
                },
                ActorRef::User(actor.clone()),
            )
            .await?;
        self.ensure_directory_node(
            DirectorySpec {
                fs_path: &personal_path,
                name: user.as_str(),
                parent: Some(&personal_root_node.id),
                organization: Some(&organization.id),
                node_role: NodeRole::PersonalUser,
                owner_user: Some(user),
            },
            ActorRef::User(actor.clone()),
        )
        .await?;

        Ok(outcome)
    }
}
