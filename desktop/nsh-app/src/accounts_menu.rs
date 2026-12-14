//! The avatar menu in the sidebar's header (the phone layout's header
//! avatar): whose data this is, and the way to another account. As the GPUI
//! app's (desktop/app/src/accounts_menu.rs), with what changed:
//!
//! * Every account on this computer (finance_core::profiles: one per server
//!   and user, each with its own local copy and token), a tick on the one in
//!   use; picking another switches to it and starts the app again on it
//!   (every page, cache and key starts clean, so nothing of one account's
//!   data stays on screen for the next).
//! * *Add an account…*: a server (this one by default), then the app starts
//!   again on the new account, which has nothing yet: it opens the setup
//!   wizard on its sign-in step (`ADDING_ENV` keeps the account through the
//!   start's pruning of unfinished ones, main.rs; the wizard's X cancels it).
//! * *Account and sign-out…* is that same tab (the sign-out with its code to
//!   jump back in lives there once; the GPUI menu repeated it in dialogs).
//! * The demo (`--demo`, a flag here, not a profile as in the GPUI app):
//!   what it is, and *Leave the demo*, which starts the app again without
//!   the flag. No accounts are listed or made from it.


use finance_core::profiles::{self, Profile};
use nsh_base::{menu, menu_item, sheet, theme};
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::filterbar::{POPUP, check_item, menu_line};
use crate::pages::account::{Restart, restart};
use crate::pages::settings::Tab;
use crate::pages::Page;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;
use crate::Ui;

/// Set for the next start only by *Add an account…*: the profile it made,
/// which the start's pruning of unfinished accounts keeps. Any later start
/// that has not signed in drops it. The GPUI app's name for it.
pub const ADDING_ENV: &str = "FINANCE_DESKTOP_ADDING";

/// Set for the next start only by the demo's "Set up for real": it opens the
/// setup wizard. The GPUI app's name for it.
pub const SETUP_ENV: &str = "FINANCE_DESKTOP_SETUP";

/// The add-an-account sheet's state.
#[derive(Clone, Copy)]
pub struct Add {
    open: Signal<bool>,
    url: Signal<String>,
    note: Signal<Option<String>>,
}

impl Add {
    pub fn new() -> Self {
        Add { open: signal(false), url: signal(finance_core::cache::server_url()), note: signal(None) }
    }
}

impl Default for Add {
    fn default() -> Self {
        Self::new()
    }
}

/// One line of "Accounts on this computer": its id, what it says, in use.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub label: String,
    pub on: bool,
}

pub fn entries(profiles: &[Profile], active: &str) -> Vec<Entry> {
    profiles.iter().map(|p| Entry { id: p.id.clone(), label: profiles::display(p), on: p.id == active }).collect()
}

/// Settings, Account.
fn open_account(ui: Ui) {
    ui.set.tab.set(Tab::Account);
    ui.go(Page::Settings);
}

fn row(label: &str, icon: &str, press: impl Fn() + 'static) -> impl IntoElement {
    menu_item().on_select(move || press()).child(
        view()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(30.0))
            .min_w(px(220.0))
            .pl(px(6.0))
            .pr(px(12.0))
            .rounded(crate::ui::r(6.0))
            .cursor(Cursor::Pointer)
            .hover(|s| s.bg(theme().accent))
            .child(view().w(px(16.0)).items_center().child(crate::icon::icon(icon, 13.0).text_color(theme().muted_foreground)))
            .child(text(label.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32)),
    )
}

/// Restart the app on the owner's own data.
pub(crate) fn leave_demo() {
    restart(&Restart { demo: Some(false), ..Default::default() })
}

/// Restart on the owner's own data, straight into the setup wizard.
pub(crate) fn set_up_for_real() {
    restart(&Restart { demo: Some(false), setup: true, ..Default::default() })
}

fn note(s: impl Into<SharedString>) -> View {
    view().px(px(8.0)).py(px(4.0)).max_w(px(300.0)).child(ui::caption_wrap(s))
}

/// `trigger` (the brand) opens the menu.
pub(crate) fn menu_on(ui: Ui, trigger: View) -> AnyElement {
    let mut m = menu().popup_class(POPUP).trigger(trigger);
    if crate::store::demo() {
        return m
            .child(note(finance_core::demo::NOTE))
            .child(menu_line())
            .child(row("Set up for real", "arrow-right", set_up_for_real))
            .child(row("Leave the demo", "x", leave_demo))
            .into_element();
    }
    // never an unfinished account (pruned at start; menu_list hides one that slips through)
    let active = profiles::active().id;
    let list = entries(&profiles::menu_list(), &active);
    if list.len() > 1 {
        m = m.child(view().px(px(8.0)).pt(px(4.0)).child(ui::eyebrow("Accounts on this computer")));
        for e in list {
            let (id, on) = (e.id, e.on);
            m = m.child(check_item(&e.label, on, move || {
                if !on && profiles::set_active(&id).is_ok() {
                    restart(&Restart::default());
                }
            }));
        }
        m = m.child(menu_line());
    }
    let add = ui.shell.add;
    m.child(row("Add an account…", "plus", move || {
        add.note.set(None);
        add.open.set(true);
    }))
    // made-up data, nothing of yours: the app again with --demo
    .child(row("Just try it (made-up data)", "eye", || restart(&Restart { demo: Some(true), ..Default::default() })))
    .child(menu_line())
    .child(row("Account and sign out…", "users", move || open_account(ui)))
    .into_element()
}

/// The sheet *Add an account…* opens.
pub(crate) fn add_sheet(ui: Ui) -> impl IntoElement {
    let add = ui.shell.add;
    dynamic(move || {
        if !add.open.get() {
            return vec![];
        }
        let go = move || {
            let url = add.url.get_untracked().trim().to_owned();
            // a profile for the server, in use; the app starts again on it
            match profiles::add(&url, "").and_then(|p| profiles::set_active(&p.id).map(|()| p)) {
                Ok(p) => restart(&Restart { adding: Some(&p.id), ..Default::default() }),
                Err(e) => add.note.set(Some(format!("{e:#}"))),
            }
        };
        let side = if crate::shell::compact() { nsh_core::overlay::Placement::Bottom } else { nsh_core::overlay::Placement::Right };
        let width = if crate::shell::compact() { "w-full".to_owned() } else { format!("w-{}", crate::zoom::class_px(440.0)) };
        vec![sheet()
            .default_open(true)
            .side(side)
            .popup_class(format!("{width} bg-background border-l border-border"))
            .on_close(move || add.open.set(false))
            .child(
                view()
                    .p(px(20.0))
                    .gap(px(12.0))
                    .child(ui::title("Add an account"))
                    .child(ui::caption_wrap(
                        "Another person's account on this server, or an account on another server. It gets its own \
                         local copy and its own sign-in: the app starts again on it, in Settings, Account, where a \
                         pairing code goes.",
                    ))
                    .child(
                        input()
                            .h(px(34.0))
                            .px(px(10.0))
                            .rounded(crate::ui::r(6.0))
                            .border_1()
                            .border_color(theme().input)
                            .text_size(px(ts::BODY))
                            .placeholder("https://your-server.tail1234.ts.net")
                            .auto_focus(true)
                            .value(move || add.url.get())
                            .on_change(move |v: &str| add.url.set(v.to_owned()))
                            .on_submit(move |_: &str| go()),
                    )
                    .child(dynamic(move || match add.note.get() {
                        Some(e) => vec![ui::caption_wrap(e).text_color(ui::money_out()).into_element()],
                        None => vec![],
                    }))
                    .child(view().flex_row().child(ui::button("Add and sign in", None, Btn::Primary, go))),
            )
            .into_element()]
    })
}

/// What the start shows: an account *Add an account…* made opens the setup
/// wizard on its sign-in step (it has no token yet).
pub(crate) fn adding_at_start(ui: Ui) {
    if !crate::store::demo() && std::env::var_os(ADDING_ENV).is_some() {
        ui.wiz.open_sign_in();
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, label: &str, url: &str) -> Profile {
        Profile { id: id.into(), url: url.into(), label: label.into(), user_id: None, token_key: url.into() }
    }

    #[test]
    fn the_account_in_use_is_ticked_and_each_says_who_and_where() {
        let ps = [p("a", "Ana", "https://home.tail1.ts.net"), p("b", "", "http://10.0.0.2:8080")];
        let e = entries(&ps, "b");
        assert_eq!(e.iter().map(|e| e.on).collect::<Vec<_>>(), [false, true]);
        assert_eq!(e[0].label, "Ana · home");
        assert!(e[1].label.starts_with("Not signed in"));
    }
}
