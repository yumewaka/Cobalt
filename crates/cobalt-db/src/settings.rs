//! The single system-wide settings record (`design/07_data_model.md` §9.4).

use chrono::Utc;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::system::SystemSetting;

use crate::error::DbResult;
use crate::rows::{content_of, first_row_to_model, SELECT_ID};
use crate::store::Db;

/// Key of the one row in the `system_setting` table.
const SETTING_KEY: &str = "current";

impl Db {
    /// Read the system settings, creating them with their defaults the first
    /// time (`design/09_runtime_spec.md` §1.1 step 3).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn system_setting(&self) -> DbResult<SystemSetting> {
        if let Some(existing) = self.find_system_setting().await? {
            return Ok(existing);
        }
        let defaults = SystemSetting::defaults(Meta::created(ActorRef::System, Utc::now()));
        self.save_system_setting(&defaults).await?;
        Ok(defaults)
    }

    /// Read the system settings if they have been written already.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_system_setting(&self) -> DbResult<Option<SystemSetting>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('system_setting', $key)"
            ))
            .bind(("key", SETTING_KEY))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Change part of the system settings, stamping who did it.
    ///
    /// Each view of S-14 owns a few of the thirty-odd fields, so a save starts
    /// from what is stored and touches only its own — writing a whole record
    /// assembled from one screen would quietly put back the values that screen
    /// never showed. The stamp is applied here rather than by each caller
    /// because C-14-15 shows it on every view, and one forgotten `touch` would
    /// be a lie on the screen.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn update_system_setting<F>(
        &self,
        actor: ActorRef,
        change: F,
    ) -> DbResult<SystemSetting>
    where
        F: FnOnce(&mut SystemSetting),
    {
        let mut setting = self.system_setting().await?;
        change(&mut setting);
        setting.meta.touch(actor, Utc::now());
        self.save_system_setting(&setting).await?;
        Ok(setting)
    }

    /// Write the system settings, replacing whatever was stored.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_system_setting(&self, setting: &SystemSetting) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('system_setting', $key) CONTENT $body")
            .bind(("key", SETTING_KEY))
            .bind(("body", content_of(setting)?))
            .await?
            .check()?;
        Ok(())
    }
}
