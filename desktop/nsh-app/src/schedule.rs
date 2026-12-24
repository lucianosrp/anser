//! When a sync runs: the plain decisions behind lib.rs.

use crate::pages::Page;

/// A copy older than this is pulled: at start, and by itself while the app is
/// open.
pub const STALE_MS: i64 = 60 * 60_000;
/// An automatic pull that failed is tried again after this.
const RETRY_MS: i64 = 15 * 60_000;

/// Whether the copy made at `copy` (ms; `None`: there is none) is old.
pub fn stale(copy: Option<i64>, now: i64) -> bool {
    copy.is_none_or(|t| now - t > STALE_MS)
}

/// What decides whether the app pulls by itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Auto {
    /// something was loaded (a copy, or that there is none)
    pub loaded: bool,
    pub demo: bool,
    pub busy: bool,
    pub locked: bool,
    pub signed_out: bool,
    /// the setup wizard is open
    pub setup: bool,
    /// the browser's tab isn't visible
    pub hidden: bool,
    /// when the shown copy was made, when a pull last worked and last failed
    pub copy: Option<i64>,
    pub pulled: Option<i64>,
    pub failed: Option<i64>,
}

impl Auto {
    /// The server's copy can itself be old (its export is), so one pull that
    /// worked is enough for an hour.
    pub fn due(&self, now: i64) -> bool {
        self.loaded
            && ![self.demo, self.busy, self.locked, self.signed_out, self.setup, self.hidden].contains(&true)
            && stale(self.copy, now)
            && stale(self.pulled, now)
            && self.failed.is_none_or(|t| now - t > RETRY_MS)
    }
}

/// Whether a copy nobody asked for may show now. It draws the page again,
/// which keeps what signals hold and where the page is scrolled, but not a
/// table's scroll, an open picker or menu, or what is typed into one. So only
/// on the pages that have none of those (no text input either), with no sheet
/// or palette open.
pub fn may_show(page: Page, open: bool) -> bool {
    use Page::*;
    !open && matches!(page, Overview | Investments | Travel | Review | Banks | Crypto | Coverage)
}

/// What was asked for while a sync ran.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Asked {
    pub sync: bool,
    pub live: bool,
}

/// What runs when a sync ends.
#[derive(Debug, PartialEq)]
pub enum Next {
    Nothing,
    Sync,
    Live,
}

/// One more run, however often it was asked for. A live refresh ends with a
/// sync of its own, so it answers both. Signed out, neither runs: signing in
/// syncs.
pub fn next(asked: Asked, signed_out: bool) -> Next {
    match asked {
        _ if signed_out => Next::Nothing,
        Asked { live: true, .. } => Next::Live,
        Asked { sync: true, .. } => Next::Sync,
        _ => Next::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    #[test]
    fn an_old_copy_is_pulled_by_itself() {
        let now = 1_000 * MIN;
        let old = Auto { loaded: true, copy: Some(now - 61 * MIN), ..Default::default() };
        assert!(old.due(now));
        assert!(Auto { copy: None, ..old }.due(now));
        assert!(!Auto { copy: Some(now - 59 * MIN), ..old }.due(now));
        for no in [
            Auto { loaded: false, ..old },
            Auto { demo: true, ..old },
            Auto { busy: true, ..old },
            Auto { locked: true, ..old },
            Auto { signed_out: true, ..old },
            Auto { setup: true, ..old },
            Auto { hidden: true, ..old },
        ] {
            assert!(!no.due(now), "{no:?}");
        }
    }

    #[test]
    fn a_pull_waits_after_a_failure_and_after_one_that_left_the_copy_old() {
        let now = 1_000 * MIN;
        let old = Auto { loaded: true, copy: Some(now - 600 * MIN), ..Default::default() };
        assert!(!Auto { failed: Some(now - 14 * MIN), ..old }.due(now));
        assert!(Auto { failed: Some(now - 16 * MIN), ..old }.due(now));
        assert!(!Auto { pulled: Some(now - 59 * MIN), ..old }.due(now));
        assert!(Auto { pulled: Some(now - 61 * MIN), ..old }.due(now));
    }

    #[test]
    fn a_copy_nobody_asked_for_shows_only_where_nothing_is_lost() {
        assert!(may_show(Page::Overview, false));
        assert!(!may_show(Page::Overview, true));
        for p in [Page::Transactions, Page::Spending, Page::Categories, Page::Upload, Page::Settings, Page::Doctor, Page::CashFlow, Page::Budgets, Page::Subscriptions] {
            assert!(!may_show(p, false), "{}", p.label());
        }
    }

    #[test]
    fn one_more_run_follows_what_was_asked_for() {
        let asked = |sync, live| Asked { sync, live };
        assert_eq!(next(asked(false, false), false), Next::Nothing);
        assert_eq!(next(asked(true, false), false), Next::Sync);
        assert_eq!(next(asked(false, true), false), Next::Live);
        assert_eq!(next(asked(true, true), false), Next::Live);
        assert_eq!(next(asked(true, true), true), Next::Nothing);
    }
}
