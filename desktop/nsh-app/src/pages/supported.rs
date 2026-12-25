//! Settings › Supported sources: how to get each source's data in, from the
//! server's catalog (the one Data sources loads: one fetch for both tabs),
//! read by `anser_core::supported`. Banks, Investments, Crypto; one card
//! per source with its logo, format, a tick when the user already has it,
//! and the steps behind a disclosure. An API source's Set up opens its key
//! form on Data sources; a file source's Upload opens Upload.

use std::rc::Rc;

use anser_core::capabilities::Capabilities;
use anser_core::supported::{self, Source};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::sources::Src;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::{icon, logo};

/// What the tab asks of the page around it.
pub struct Go {
    /// an API source's Set up: its form on Data sources
    pub set_up: Rc<dyn Fn(String)>,
    pub upload: Rc<dyn Fn()>,
}

fn kind(k: &str) -> &'static str {
    match k {
        "bank" => "Bank account",
        "card" => "Credit card",
        "fund_units" => "Fund orders",
        "crypto_wallet" => "Crypto wallet",
        "exchange" => "Exchange",
        "broker" => "Broker",
        "shared" => "Shared expenses",
        _ => "",
    }
}

fn card(s: &Source, open: Signal<Vec<String>>, have: bool, go: &Rc<Go>) -> View {
    let key = s.key.clone();
    let is_open = open.with(|o| o.contains(&key));
    let k2 = key.clone();
    let head = view().flex_row().items_center().gap(px(10.0)).min_h(px(36.0)).cursor(Cursor::Pointer)
        .on_press(move |_: &PressEvent| open.update(|o| if let Some(i) = o.iter().position(|x| *x == k2) { o.remove(i); } else { o.push(k2.clone()) }))
        .child(logo::tile(logo::for_source(&s.key), 28.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(s.label.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD))
            .child(view().flex_row().flex_wrap().items_center().gap(px(6.0))
                .when(!s.format.is_empty(), |d| d.child(ui::tag(s.format.clone())))
                .when(!kind(&s.kind).is_empty(), |d| d.child(ui::caption(kind(&s.kind))))))
        .when(have, |d| d.child(view().flex_row().items_center().gap(px(4.0))
            .child(icon::icon("check", 13.0).text_color(ui::money_in()))
            .child(text("You have this").text_size(px(ts::CAPTION)).text_color(ui::money_in()))))
        .child(icon::icon(if is_open { "chevron-down" } else { "chevron-right" }, 14.0).text_color(theme().muted_foreground));
    let mut c = ui::card().gap(px(8.0)).child(head);
    if is_open {
        let action = if s.api {
            let (g, k) = (go.clone(), key.clone());
            ui::button("Set up", None, Btn::Primary, move || (g.set_up)(k.clone()))
        } else {
            let g = go.clone();
            ui::button("Upload", Some("arrow-up"), Btn::Outline, move || (g.upload)())
        };
        c = c.child(view().gap(px(3.0)).children(s.how.iter().enumerate()
                .map(|(i, step)| ui::caption_wrap(format!("{}. {step}", i + 1)).text_color(theme().foreground))))
            .when(!s.notes.is_empty(), |d| d.child(ui::caption_wrap(s.notes.clone())))
            .when_some(s.refuses.clone(), |d, r| d.child(ui::caption_wrap(format!("Refused: {r}."))))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).pt(px(4.0))
                .child(action)
                .when_some(s.docs_url.clone(), |d, u| d.child(ui::button("Official guide", Some("external-link"), Btn::Ghost, move || {
                    let _ = open_url(u.clone());
                }))));
    }
    c
}

pub fn render(src: Src, open: Signal<Vec<String>>, caps: &Capabilities, go: Go) -> View {
    let Some(catalog) = src.catalog() else {
        return ui::card().child(match src.load_error() {
            Some(e) => ui::caption_wrap(format!("Couldn't load the list of sources: {e}. An older server may not have it; update the server and try again."))
                .text_color(ui::money_out()),
            None => ui::caption("Loading the list…"),
        });
    };
    let list = supported::parse(&catalog);
    let go = Rc::new(go);
    let mut page = view().gap(px(sp::L))
        .child(ui::caption_wrap("How to get each source's data in. A tick marks the ones you already have."));
    for (group, sources) in supported::grouped(&list) {
        let n = sources.len();
        // two columns that fill on their own: an opened card pushes only its column down
        let (mut left, mut right) = (view().flex_1().min_w(px(0.0)).gap(px(8.0)), view().flex_1().min_w(px(0.0)).gap(px(8.0)));
        for (i, s) in sources.into_iter().enumerate() {
            let c = card(s, open, supported::have(caps, &s.key), &go);
            if i % 2 == 0 { left = left.child(c) } else { right = right.child(c) }
        }
        page = page.child(view().gap(px(8.0))
            .child(ui::section(group.title(), &format!("{n} source{}", if n == 1 { "" } else { "s" })))
            .child(view().flex_row().items_start().gap(px(8.0)).child(left).child(right)));
    }
    let g = go.clone();
    page.child(view().gap(px(8.0))
        .child(ui::section("Your bank isn't here?", "any table-shaped export works"))
        .child(ui::card().gap(px(8.0))
            .child(ui::caption_wrap("Any bank's CSV or Excel export is read once its columns are mapped (Upload's Map columns). \
                A format file (TOML) teaches the app a bank for good: it is a small text file that says which column is the date, the amount and so on."))
            .child(view().flex_row().child(ui::button("Open Upload", Some("arrow-up"), Btn::Outline, move || (g.upload)())))))
}
