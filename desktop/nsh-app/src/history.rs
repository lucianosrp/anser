//! The browser's Back and Forward (a phone's gesture too): one history entry
//! per page, and per thing opened on it. What is open (a holding, a trip, the
//! palette, the setup wizard) closes first; from the first page Back leaves,
//! as on any site. No routes: the address stays, and an entry holds only its
//! number and its page's name, so nothing of the account stays in the
//! browser's session history.
//!
//! NSH does this itself for sheets and dialogs ("More", a transaction): an
//! entry each, above ours. Ours wait while one of those is current.
//!
//! [`Trail`] is the rule (pure, unit-tested); the rest is its browser side.
//! The native app has no history.

use crate::pages::Page;

/// What is on screen.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Nav {
    pub page: Page,
    /// Investments › Holdings, one holding
    pub holding: Option<String>,
    /// Travel's open trip
    pub trip: Option<usize>,
    pub palette: bool,
    /// the setup wizard, when it can be left
    pub setup: bool,
}

impl Nav {
    /// `self` is `from` with something closed and nothing else changed.
    fn closes(&self, from: &Nav) -> bool {
        fn kept<T: PartialEq>(now: &Option<T>, was: &Option<T>) -> bool {
            now.is_none() || now == was
        }
        self != from
            && self.page == from.page
            && kept(&self.holding, &from.holding)
            && kept(&self.trip, &from.trip)
            && self.palette <= from.palette
            && self.setup <= from.setup
    }

    /// The palette or the wizard over `self` is not over `next`: it
    /// was dismissed by going on, and is not a place to come back to.
    fn overlay_gone(&self, next: &Nav) -> bool {
        (self.palette && !next.palette)
            || (self.setup && !next.setup)
    }
}

/// What the browser's history has to do for a change on screen.
#[derive(PartialEq, Debug)]
pub enum Step {
    Stay,
    Push,
    Replace,
    Back,
}

/// The app's copy of the history: what each entry showed (None for one from
/// before a reload) and which one is current.
pub struct Trail {
    entries: Vec<Option<Nav>>,
    at: usize,
}

impl Trail {
    pub fn new(at: usize, now: Nav) -> Self {
        let mut entries = vec![None; at];
        entries.push(Some(now));
        Trail { entries, at }
    }

    pub fn at(&self) -> usize {
        self.at
    }

    /// Does the current entry show `now`?
    pub fn shows(&self, now: &Nav) -> bool {
        self.entries[self.at].as_ref() == Some(now)
    }

    /// The screen shows `next` now.
    pub fn change(&mut self, next: Nav) -> Step {
        let now = self.entries[self.at].clone().unwrap_or_default();
        if next == now {
            return Step::Stay;
        }
        let before = self.at.checked_sub(1).and_then(|i| self.entries[i].as_ref());
        let closed = next.closes(&now);
        if closed && before == Some(&next) {
            self.at -= 1;
            return Step::Back;
        }
        if closed || now.overlay_gone(&next) {
            self.entries[self.at] = Some(next);
            return Step::Replace;
        }
        self.entries.truncate(self.at + 1);
        self.entries.push(Some(next));
        self.at += 1;
        Step::Push
    }

    /// The browser went to entry `at`: what to show, if it is known.
    pub fn pop(&mut self, at: usize) -> Option<Nav> {
        if at >= self.entries.len() {
            self.entries.resize(at + 1, None);
        }
        self.at = at;
        self.entries[at].clone()
    }

    /// What the current entry shows after all (a restore may not bring back
    /// everything it had).
    pub fn set(&mut self, now: Nav) {
        self.entries[self.at] = Some(now);
    }
}

#[cfg(target_family = "wasm")]
pub(crate) use browser::install;

#[cfg(target_family = "wasm")]
mod browser {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use anser_core::client;
    use nsh_core::prelude::*;
    use wasm_bindgen::JsValue;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    use super::{Nav, Step, Trail};
    use crate::pages::{GROUPS, Page, invest};
    use crate::{Ui, ui};

    thread_local! {
        static TRAIL: RefCell<Option<Trail>> = const { RefCell::new(None) };
        /// our own `history.back()` is on its way: nothing until it lands
        static GOING: Cell<bool> = const { Cell::new(false) };
        static WAKE: RefCell<Option<client::Sender<()>>> = const { RefCell::new(None) };
    }

    fn history() -> Option<web_sys::History> {
        web_sys::window()?.history().ok()
    }

    /// Our key on an entry's state; NSH's keys are left as they are.
    const KEY: &str = "anser";

    /// An entry's state: {anser: "3:Spending"}, over `kept`.
    fn entry(at: usize, p: Page, kept: JsValue) -> JsValue {
        let state = if kept.is_object() { kept } else { js_sys::Object::new().into() };
        let _ = js_sys::Reflect::set(&state, &KEY.into(), &format!("{at}:{}", p.label()).into());
        state
    }

    fn read(state: JsValue) -> Option<(usize, Page)> {
        let s = js_sys::Reflect::get(&state, &KEY.into()).ok()?.as_string()?;
        let (at, label) = s.split_once(':')?;
        let page = GROUPS.iter().flat_map(|(_, pages)| pages.iter()).find(|p| p.label() == label)?;
        Some((at.parse().ok()?, *page))
    }

    /// Is the current entry one NSH added for a sheet or a dialog?
    fn under_a_sheet(state: &JsValue) -> bool {
        js_sys::Reflect::get(state, &"nsh".into()).ok().and_then(|d| d.as_f64()).is_some_and(|depth| depth > 0.)
    }

    fn observe(ui: Ui) -> Nav {
        let page = ui.page.get();
        // each read, whatever the page: the effect follows them all
        let holding = ui.inv.holding.get();
        let tab = ui.inv.tab.get();
        let trip = ui.trav.open.get();
        Nav {
            page,
            holding: holding.filter(|_| page == Page::Investments && tab == invest::Tab::Holdings),
            trip: trip.filter(|_| page == Page::Travel),
            palette: ui.palette.is_open(),
            setup: ui.wiz.dismissable(),
        }
    }

    fn sync(ui: Ui) {
        if GOING.get() {
            return;
        }
        let next = untracked(|| observe(ui));
        let page = next.page;
        let Some(h) = history() else { return };
        let state = h.state().unwrap_or(JsValue::NULL);
        if under_a_sheet(&state) && TRAIL.with_borrow(|t| t.as_ref().is_some_and(|t| !t.shows(&next))) {
            // the sheet's entry goes first (NSH's own step back)
            set_timeout(Duration::from_millis(50), move || sync(ui));
            return;
        }
        let Some((step, at)) = TRAIL.with_borrow_mut(|t| t.as_mut().map(|t| (t.change(next), t.at()))) else { return };
        let _ = match step {
            Step::Stay => Ok(()),
            Step::Push => h.push_state_with_url(&entry(at, page, JsValue::NULL), "", None),
            Step::Replace => h.replace_state_with_url(&entry(at, page, state), "", None),
            Step::Back => {
                GOING.set(true);
                h.back()
            }
        };
    }

    /// Show what an entry had.
    fn restore(ui: Ui, nav: Nav) {
        if !nav.setup {
            ui.wiz.dismiss();
        }
        if ui.page.get_untracked() != nav.page {
            ui.go(nav.page);
        }
        if let Some(h) = nav.holding {
            ui.inv.tab.set(invest::Tab::Holdings);
            ui.inv.holding.set(Some(h));
        } else if nav.page == Page::Investments && ui.inv.tab.get_untracked() == invest::Tab::Holdings {
            ui.inv.holding.set(None);
        }
        if nav.page == Page::Travel {
            ui.trav.open.set(nav.trip);
        }
        ui.palette.set_open(nav.palette);
    }

    fn popped(ui: Ui) {
        let Some((at, page)) = history().and_then(|h| h.state().ok()).and_then(read) else { return };
        if GOING.replace(false) {
            // ours: catch up with anything that changed meanwhile
            return sync(ui);
        }
        // back down from a sheet's entry (NSH closed it): the same place
        if TRAIL.with_borrow(|t| t.as_ref().is_some_and(|t| t.at() == at)) {
            return sync(ui);
        }
        // an entry from before a reload has only its page
        let nav = TRAIL.with_borrow_mut(|t| t.as_mut().and_then(|t| t.pop(at))).unwrap_or(Nav { page, ..Nav::default() });
        untracked(|| restore(ui, nav));
        let now = untracked(|| observe(ui));
        TRAIL.with_borrow_mut(|t| if let Some(t) = t.as_mut() { t.set(now) });
    }

    /// Once, when the app is up.
    pub(crate) fn install(ui: Ui) {
        let Some(window) = web_sys::window() else { return };
        let Some(h) = history() else { return };
        let now = untracked(|| observe(ui));
        let state = h.state().unwrap_or(JsValue::NULL);
        let at = read(state.clone()).map(|(at, _)| at).unwrap_or(0);
        let _ = h.replace_state_with_url(&entry(at, now.page, state), "", None);
        TRAIL.set(Some(Trail::new(at, now)));

        // the browser calls outside the app: wake a task of the app's
        let listener = Closure::<dyn FnMut()>::new(|| {
            if let Some(wake) = WAKE.take() {
                wake.send(());
            }
        });
        let _ = window.add_event_listener_with_callback("popstate", listener.as_ref().unchecked_ref());
        listener.forget();
        ui::task(async move {
            loop {
                let (tx, rx) = client::oneshot::<()>();
                WAKE.set(Some(tx));
                rx.await;
                popped(ui);
            }
        });

        // after the changes of one press have all landed (More closes, then the page changes)
        let waiting = Rc::new(Cell::new(false));
        effect(move || {
            let _ = observe(ui);
            if !waiting.replace(true) {
                let waiting = waiting.clone();
                set_timeout(Duration::ZERO, move || {
                    waiting.set(false);
                    sync(ui);
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(page: Page) -> Nav {
        Nav { page, ..Nav::default() }
    }

    fn held(k: &str) -> Nav {
        Nav { holding: Some(k.into()), ..on(Page::Investments) }
    }

    #[test]
    fn pages_push_and_back_and_forward_bring_them_back() {
        let mut t = Trail::new(0, on(Page::Overview));
        assert_eq!(t.change(on(Page::Overview)), Step::Stay);
        assert_eq!(t.change(on(Page::Spending)), Step::Push);
        // a tap on the page before is a new step, as on a site
        assert_eq!(t.change(on(Page::Overview)), Step::Push);
        assert_eq!(t.pop(1), Some(on(Page::Spending)));
        assert_eq!(t.pop(2), Some(on(Page::Overview)));
        assert_eq!(t.pop(0), Some(on(Page::Overview)));
        assert_eq!(t.change(on(Page::Travel)), Step::Push);
        assert_eq!(t.pop(2), None, "the old forward entries are gone");
    }

    #[test]
    fn what_is_open_closes_first_and_is_not_left_behind() {
        let mut t = Trail::new(0, on(Page::Investments));
        assert_eq!(t.change(held("IBKR:VWRA")), Step::Push);
        // the page's own "All holdings": the browser goes back, not on
        assert_eq!(t.change(on(Page::Investments)), Step::Back);
        assert_eq!(t.at(), 0);
        // a sheet closed with its X over a holding opened from elsewhere
        let mut t = Trail::new(0, on(Page::Crypto));
        assert_eq!(t.change(held("Crypto:BTC")), Step::Push);
        assert_eq!(t.change(on(Page::Investments)), Step::Replace);
        assert_eq!(t.pop(0), Some(on(Page::Crypto)));
    }

    #[test]
    fn an_overlay_left_by_going_on_is_replaced() {
        let mut t = Trail::new(0, on(Page::Overview));
        t.change(on(Page::Spending));
        let palette = Nav { palette: true, ..on(Page::Spending) };
        assert_eq!(t.change(palette.clone()), Step::Push);
        assert!(t.shows(&palette));
        // what was picked in it takes its place
        assert_eq!(t.change(on(Page::Banks)), Step::Replace);
        assert_eq!(t.pop(1), Some(on(Page::Spending)), "not the palette again");
        // closing it without going anywhere
        assert_eq!(t.change(palette), Step::Push);
        assert_eq!(t.change(on(Page::Spending)), Step::Back);
    }

    #[test]
    fn a_reload_keeps_its_place() {
        let mut t = Trail::new(3, on(Page::Overview));
        assert_eq!(t.pop(2), None);
        t.set(on(Page::Banks));
        assert_eq!(t.change(on(Page::Travel)), Step::Push);
        assert_eq!(t.at(), 3);
    }
}
