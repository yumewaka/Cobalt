//! Building an approval route (`design/09_runtime_spec.md` §13.1).
//!
//! **Nobody picks the approvers.** They follow from the organization chart —
//! from administrative authority over departments, which cobalt already has
//! (`design/08_authz.md` §3.1). So an applicant never has to ask who to send
//! something to, and an administrator only ever configures a number of steps.
//!
//! Two consequences fall out of the rule rather than being written as special
//! cases:
//!
//! - **The applicant is never their own approver.** A department head taking
//!   leave rises naturally to the level above.
//! - **Nobody appears twice.** Somebody holding authority over a department
//!   and its parent occupies one step, not two.
//!
//! When no approver can be found the route is not built and the request is not
//! made. Sending it to an unrelated department's head would be worse: the
//! honest answer is that the organization's setup is incomplete.

/// Who may approve on behalf of one department, in the caller's terms.
///
/// The lookup is passed in rather than reached for, so this stays a pure
/// function that a test can drive.
pub trait Authority {
    /// The people holding administrative authority over `department`.
    fn holders_of(&self, department: &str) -> Vec<String>;
    /// The department above `department`, if there is one.
    fn parent_of(&self, department: &str) -> Option<String>;
}

/// Why a route could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteRefused {
    /// The applicant belongs to no department, so there is nowhere to start.
    NoDepartment,
    /// Nobody with authority was found, all the way up.
    NoApprover,
}

/// Build the route for one request.
///
/// `steps` is what the form asks for. Each step is the set of people who may
/// decide it — **any one of them is enough**
/// (`design/07_data_model.md` §13.4).
///
/// # Errors
/// [`RouteRefused`] when the chart yields nobody. The request is then not made
/// at all, and the person is told to check the setup rather than being sent to
/// a stranger.
pub fn build_route(
    authority: &impl Authority,
    applicant: &str,
    department: Option<&str>,
    steps: u8,
) -> Result<Vec<Vec<String>>, RouteRefused> {
    let Some(start) = department else {
        return Err(RouteRefused::NoDepartment);
    };

    let mut route: Vec<Vec<String>> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut at = Some(start.to_string());

    while route.len() < steps as usize {
        let Some(current) = at.clone() else {
            // 上まで辿っても足りない。見つかった分で終える——1段でも
            // 通れるなら、通せないより良い。
            break;
        };
        let candidates: Vec<String> = authority
            .holders_of(&current)
            .into_iter()
            // 自分の申請を自分で承認しない。特別扱いの分岐は要らない。
            .filter(|holder| holder != applicant)
            // 同じ人が二度出てこない。1人で2段を占めても意味がない。
            .filter(|holder| !seen.contains(holder))
            .collect();

        at = authority.parent_of(&current);
        if candidates.is_empty() {
            // この部署には誰もいない。段は進めず、上へ探しに行く。
            continue;
        }
        seen.extend(candidates.iter().cloned());
        route.push(candidates);
    }

    if route.is_empty() {
        return Err(RouteRefused::NoApprover);
    }
    Ok(route)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A chart written out by hand.
    struct Chart {
        holders: HashMap<String, Vec<String>>,
        parents: HashMap<String, String>,
    }

    impl Chart {
        fn new() -> Self {
            Self {
                holders: HashMap::new(),
                parents: HashMap::new(),
            }
        }

        fn with(mut self, department: &str, holders: &[&str], parent: Option<&str>) -> Self {
            self.holders.insert(
                department.to_string(),
                holders.iter().map(|s| (*s).to_string()).collect(),
            );
            if let Some(parent) = parent {
                self.parents
                    .insert(department.to_string(), parent.to_string());
            }
            self
        }
    }

    impl Authority for Chart {
        fn holders_of(&self, department: &str) -> Vec<String> {
            self.holders.get(department).cloned().unwrap_or_default()
        }
        fn parent_of(&self, department: &str) -> Option<String> {
            self.parents.get(department).cloned()
        }
    }

    #[test]
    fn one_step_reaches_the_immediate_head() {
        let chart = Chart::new().with("開発部", &["山田"], Some("技術本部"));
        let route = build_route(&chart, "佐藤", Some("開発部"), 1).expect("経路ができる");
        assert_eq!(route, vec![vec!["山田".to_string()]]);
    }

    #[test]
    fn the_applicant_is_skipped_and_the_route_rises() {
        let chart = Chart::new()
            .with("開発部", &["山田"], Some("技術本部"))
            .with("技術本部", &["高橋"], None);
        // 山田自身の申請。自分は外れ、自然に上へ上がる。
        let route = build_route(&chart, "山田", Some("開発部"), 1).expect("経路ができる");
        assert_eq!(route, vec![vec!["高橋".to_string()]]);
    }

    #[test]
    fn several_holders_share_one_step() {
        let chart = Chart::new().with("開発部", &["山田", "鈴木"], None);
        let route = build_route(&chart, "佐藤", Some("開発部"), 1).expect("経路ができる");
        // どちらか1人が決めればよい。段は1つ。
        assert_eq!(route.len(), 1);
        assert_eq!(route[0].len(), 2);
    }

    #[test]
    fn three_steps_climb_the_chart() {
        let chart = Chart::new()
            .with("開発部", &["山田"], Some("技術本部"))
            .with("技術本部", &["高橋"], Some("本社"))
            .with("本社", &["伊藤"], None);
        let route = build_route(&chart, "佐藤", Some("開発部"), 3).expect("経路ができる");
        assert_eq!(
            route,
            vec![
                vec!["山田".to_string()],
                vec!["高橋".to_string()],
                vec!["伊藤".to_string()],
            ]
        );
    }

    #[test]
    fn a_department_without_a_head_is_passed_over() {
        let chart =
            Chart::new()
                .with("開発部", &[], Some("技術本部"))
                .with("技術本部", &["高橋"], None);
        // 直属に誰もいなければ、段は進めずに上へ探しに行く。
        let route = build_route(&chart, "佐藤", Some("開発部"), 1).expect("経路ができる");
        assert_eq!(route, vec![vec!["高橋".to_string()]]);
    }

    #[test]
    fn the_same_person_never_holds_two_steps() {
        let chart = Chart::new()
            .with("開発部", &["山田"], Some("技術本部"))
            .with("技術本部", &["山田", "高橋"], None);
        let route = build_route(&chart, "佐藤", Some("開発部"), 2).expect("経路ができる");
        assert_eq!(route[0], vec!["山田".to_string()]);
        // 山田は1段目で使った。2段目には残りだけ。
        assert_eq!(route[1], vec!["高橋".to_string()]);
    }

    #[test]
    fn a_route_shorter_than_asked_for_is_still_a_route() {
        let chart = Chart::new().with("開発部", &["山田"], None);
        // 3段を求めても、上が無ければ1段で成立させる。
        // 通せないより、通れる方がよい。
        let route = build_route(&chart, "佐藤", Some("開発部"), 3).expect("経路ができる");
        assert_eq!(route.len(), 1);
    }

    #[test]
    fn nobody_at_all_means_no_request() {
        let chart = Chart::new().with("開発部", &[], None);
        assert_eq!(
            build_route(&chart, "佐藤", Some("開発部"), 1),
            Err(RouteRefused::NoApprover)
        );
    }

    #[test]
    fn only_the_applicant_holding_authority_means_no_request() {
        let chart = Chart::new().with("開発部", &["佐藤"], None);
        // 自分しかいない。自分では承認できないので、経路が作れない。
        assert_eq!(
            build_route(&chart, "佐藤", Some("開発部"), 1),
            Err(RouteRefused::NoApprover)
        );
    }

    #[test]
    fn belonging_to_no_department_means_no_request() {
        let chart = Chart::new();
        assert_eq!(
            build_route(&chart, "佐藤", None, 1),
            Err(RouteRefused::NoDepartment)
        );
    }
}
