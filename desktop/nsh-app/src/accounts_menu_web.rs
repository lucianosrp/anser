//! The avatar menu in a browser. A tab is signed in to the one server that
//! served it, so there are no accounts to switch or add (accounts_menu.rs
//! has those): who is signed in, their account and devices, signing out, and
//! the demo. The demo's way out is `?demo=1` dropped.

use nsh_base::menu;
use nsh_core::prelude::*;

use crate::filterbar::{POPUP, menu_line, menu_note, menu_row};
use crate::pages::account::{Restart, restart};
use crate::Ui;

pub const ADDING_ENV: &str = "ANSER_DESKTOP_ADDING";
pub const SETUP_ENV: &str = "ANSER_DESKTOP_SETUP";

/// The add-an-account sheet's state (none here).
#[derive(Clone, Copy)]
pub struct Add;

impl Add {
    pub fn new() -> Self {
        Add
    }

    pub(crate) fn is_open(self) -> bool {
        false
    }
}

impl Default for Add {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn leave_demo() {
    restart(&Restart { demo: Some(false), ..Default::default() })
}

pub(crate) fn set_up_for_real() {
    restart(&Restart { demo: Some(false), setup: true, ..Default::default() })
}

/// `trigger` (the brand) opens the menu.
pub(crate) fn menu_on(ui: Ui, trigger: View) -> AnyElement {
    let m = menu().popup_class(POPUP).trigger(trigger);
    if crate::store::demo() {
        return m
            .child(menu_note(anser_core::demo::NOTE))
            .child(menu_line())
            .child(menu_row("Leave the demo", "x", leave_demo))
            .into_element();
    }
    let who = ui.set.acct.who().filter(|w| w.paired);
    let signed_in = who.is_some();
    let name = who.and_then(|w| w.user).map(|u| u.name).filter(|n| !n.is_empty());
    m.when_some(name, |m, n| m.child(menu_note(format!("Signed in as {n}"))).child(menu_line()))
        .child(menu_row("Account and devices…", "users", move || ui.open_account()))
        .child(menu_row("Just try it (made-up data)", "eye", || restart(&Restart { demo: Some(true), ..Default::default() })))
        .when(signed_in, |m| m.child(menu_line()).child(menu_row("Sign out…", "arrow-right", move || {
            ui.set.acct.ask_sign_out();
            ui.open_account();
        })))
        .into_element()
}

pub(crate) fn add_sheet(_ui: Ui) -> impl IntoElement {
    view()
}

pub(crate) fn adding_at_start(_ui: Ui) {}
