//! The feature switcher, pane 1 of `design/screen_common.md` §1.1.
//!
//! The seven feature entries are fixed and always drawn; the three below them
//! appear only for the people entitled to them. An entry a viewer may not use
//! is **not rendered at all** — it is never shown disabled (§7).

/// Who may see an entry in the switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// Everyone signed in.
    Everyone,
    /// Anyone holding administrative authority anywhere (👥).
    AdminScope,
    /// Members of the 「管理者」 organization only (🛠).
    SystemAdmin,
}

/// One entry in the feature switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feature {
    /// Where it leads.
    pub path: &'static str,
    /// Its icon. `design/10_standard_ui.md` §8.1 leaves the icon set open, so
    /// the wireframe's glyphs stand in until one is chosen.
    pub icon: &'static str,
    /// Tooltip and alternative text — an icon-only button always carries one
    /// (`design/05_non_functional.md` §4).
    pub label: &'static str,
    pub audience: Audience,
}

/// The seven features, in the order of the wireframe, followed by the three
/// entries pinned to the bottom.
pub const FEATURES: [Feature; 14] = [
    Feature {
        path: "/",
        icon: "🏠",
        label: "ホーム",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/chat",
        icon: "💬",
        label: "Chat",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/storage",
        icon: "📁",
        label: "Webストレージ",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/mail",
        icon: "✉",
        label: "メール",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/schedule",
        icon: "📅",
        label: "スケジュール",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/meeting",
        icon: "🎥",
        label: "Web会議",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/wiki",
        icon: "📖",
        label: "Wiki",
        audience: Audience::Everyone,
    },
    Feature {
        // 参加しているプロジェクトが無くても出す。誰でも作れるため、
        // 入口を隠すと作りようがない（screen_common.md §1.1）。
        path: "/projects",
        icon: "📁",
        label: "プロジェクト",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/issues",
        icon: "🎫",
        label: "課題",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/attendance",
        icon: "⏱",
        label: "勤怠",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/requests",
        icon: "📋",
        label: "申請",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/admin",
        icon: "👥",
        label: "管理",
        audience: Audience::AdminScope,
    },
    Feature {
        path: "/account",
        icon: "⚙",
        label: "個人設定",
        audience: Audience::Everyone,
    },
    Feature {
        path: "/settings",
        icon: "🛠",
        label: "システム設定",
        audience: Audience::SystemAdmin,
    },
];

/// スマホの下部タブに並べる4つ。
///
/// **どれも `Audience::Everyone` である**——権限で出し入れするものを混ぜると、
/// 誰であるかを読まないと描けなくなる（`shell/layout.rs` の `MobileNav`）。
/// 残りは「その他」の引き出しから選ぶ。
///
/// 選び方は「外出先で開く頻度」。持ち歩いて見るのは連絡と予定で、
/// 参照や管理は机に着いてから行う。
pub const PRIMARY_FEATURES: [Feature; 4] = [FEATURES[0], FEATURES[1], FEATURES[3], FEATURES[4]];

impl Feature {
    /// Whether this entry is drawn for a viewer with these privileges.
    pub fn is_visible_to(&self, has_admin_scope: bool, is_system_admin: bool) -> bool {
        match self.audience {
            Audience::Everyone => true,
            Audience::AdminScope => has_admin_scope,
            Audience::SystemAdmin => is_system_admin,
        }
    }

    /// Whether `current_path` sits inside this feature, which is what
    /// highlights the entry.
    pub fn is_current(&self, current_path: &str) -> bool {
        if self.path == "/" {
            current_path == "/"
        } else {
            current_path == self.path || current_path.starts_with(&format!("{}/", self.path))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_general_user_sees_neither_admin_entry() {
        let visible: Vec<&str> = FEATURES
            .iter()
            .filter(|feature| feature.is_visible_to(false, false))
            .map(|feature| feature.label)
            .collect();
        assert!(!visible.contains(&"管理"));
        assert!(!visible.contains(&"システム設定"));
        assert!(visible.contains(&"ホーム"));
        // 見えないのはその2つだけ、という意味を式で書く。件数を直に書くと
        // 機能を足すたびに、関係のないところで落ちる。
        let gated = FEATURES
            .iter()
            .filter(|feature| !feature.is_visible_to(false, false))
            .count();
        assert_eq!(gated, 2);
        assert_eq!(visible.len(), FEATURES.len() - gated);
    }

    #[test]
    fn system_settings_needs_the_administrator_organization_not_merely_scope() {
        let settings = FEATURES
            .iter()
            .find(|feature| feature.label == "システム設定")
            .expect("entry");
        assert!(!settings.is_visible_to(true, false));
        assert!(settings.is_visible_to(true, true));
    }

    #[test]
    fn home_highlights_only_at_the_root() {
        let home = FEATURES[0];
        assert!(home.is_current("/"));
        assert!(!home.is_current("/chat"));

        let chat = FEATURES[1];
        assert!(chat.is_current("/chat"));
        assert!(chat.is_current("/chat/SPACE-4K7QX2M9"));
        assert!(!chat.is_current("/chatty"));
    }
}
