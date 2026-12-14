//! Web build stand-in for accounts_menu.rs: a browser tab is signed in to
//! the one server that served it, so there are no accounts to switch or add
//! (Settings, Account signs out). The demo's way out is `?demo=1` dropped.

use nsh_core::prelude::*;

use crate::pages::account::{Restart, restart};
use crate::Ui;

pub const ADDING_ENV: &str = "FINANCE_DESKTOP_ADDING";
pub const SETUP_ENV: &str = "FINANCE_DESKTOP_SETUP";

/// The add-an-account sheet's state (none here).
#[derive(Clone, Copy)]
pub struct Add;

impl Add {
    pub fn new() -> Self {
        Add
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

/// No menu: the brand is just the brand.
pub(crate) fn menu_on(_ui: Ui, trigger: View) -> AnyElement {
    trigger.into_element()
}

pub(crate) fn add_sheet(_ui: Ui) -> impl IntoElement {
    view()
}

pub(crate) fn adding_at_start(_ui: Ui) {}
