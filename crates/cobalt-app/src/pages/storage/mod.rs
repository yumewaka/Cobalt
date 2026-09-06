//! Webストレージ（S-07）.

pub mod acl;
pub mod editor;
pub mod listing;
pub mod tree;

pub use listing::StoragePage;

use leptos::prelude::*;

/// Whether 「全組織を表示」 is on (C-07-13).
///
/// Held at the application root so the choice survives leaving the screen
/// (`design/screen_storage.md` E-07-23).
#[derive(Clone, Copy)]
pub struct ShowAllOrganizations(pub RwSignal<bool>);

/// Which branches of the storage tree are open.
#[derive(Clone, Copy)]
pub struct OpenBranches(pub RwSignal<Vec<String>>);

impl OpenBranches {
    /// Whether a branch is expanded. Branches start closed — a storage tree
    /// can be deep, unlike the organization tree.
    pub fn is_open(self, id: &str) -> bool {
        self.0.with(|open| open.iter().any(|held| held == id))
    }

    /// Open a closed branch, or close an open one.
    pub fn toggle(self, id: &str) {
        self.0.update(|open| {
            if let Some(at) = open.iter().position(|held| held == id) {
                open.remove(at);
            } else {
                open.push(id.to_string());
            }
        });
    }

    /// Make sure a branch is open, which is what happens when it is navigated
    /// into from the listing.
    pub fn open(self, id: &str) {
        self.0.update(|open| {
            if !open.iter().any(|held| held == id) {
                open.push(id.to_string());
            }
        });
    }
}

/// Make the storage screen's persistent state available.
pub fn provide_storage_state() {
    provide_context(ShowAllOrganizations(RwSignal::new(false)));
    provide_context(OpenBranches(RwSignal::new(Vec::new())));
}

/// The 「全組織を表示」 toggle.
pub fn use_show_all() -> ShowAllOrganizations {
    expect_context::<ShowAllOrganizations>()
}

/// The tree's open branches.
pub fn use_open_branches() -> OpenBranches {
    expect_context::<OpenBranches>()
}
