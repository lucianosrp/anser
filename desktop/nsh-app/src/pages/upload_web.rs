//! Upload, web build: the browser's file dialog, a dry run on the server
//! (POST /api/preview: which export each file is, how many of its rows are
//! new, nothing written), then *Upload* (POST /upload, multipart, with the
//! session cookie). The page has no files of its own to read, so the server
//! does the checking the desktop page does locally.
//!
//! Same surface as `upload/mod.rs` (the app wires both the same way): a
//! saved upload calls [`Hooks::saved`], which in a browser fetches the data
//! again so every page shows the new rows. *Paste a message* shows only to a user
//! with an HSBC source (`Capabilities::paste_sms`), as on the desktop.
//!
//! Drops carry no file contents into a canvas app: *Choose files…* only.
//! In the demo the check is made up from the names ([`demo_check`]) and
//! nothing is sent.

use std::path::PathBuf;
use std::rc::Rc;

use anser_core::capabilities::Capabilities;
use anser_core::client;
use nsh_base::theme;

use nsh_core::element::input;
use nsh_core::prelude::*;
use serde_json::Value;

use crate::store::{self, Store};
use crate::ui::{self, Btn, sp, ts};

#[derive(Clone)]
pub struct Hooks {
    pub saved: Rc<dyn Fn()>,
    pub supported: Rc<dyn Fn()>,
}

/// One checked file, as /api/preview tells it.
#[derive(Clone, PartialEq)]
struct Checked {
    name: String,
    ok: bool,
    /// "HSBC card: 120 rows, 14 new, 2026-01-02 to 2026-03-31", or why not
    detail: String,
}

#[derive(Clone, Copy)]
pub struct Up {
    pub over: Signal<bool>,
    /// what the picker chose
    names: Signal<Vec<String>>,
    /// the server's check of `names`
    checked: Signal<Option<Result<Vec<Checked>, String>>>,
    /// what the last upload did
    outcome: Signal<Option<Result<String, String>>>,
    busy: Signal<bool>,
    paste: Signal<String>,
    paste_date: Signal<String>,
    paste_note: Signal<Option<Result<String, String>>>,
}

fn json_of(r: client::Reply) -> Result<Value, String> {
    match r {
        Ok(resp) if resp.ok() => Ok(resp.json()),
        Ok(resp) if resp.status == 401 => Err("This browser isn't signed in any more: reload the page to sign in again.".into()),
        Ok(resp) => Err(resp.error()),
        Err(e) => Err(e),
    }
}

fn list(v: &Value, k: &str) -> String {
    v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default()
}

fn saved_any(v: &Value) -> bool {
    v["saved"].as_array().is_some_and(|a| !a.is_empty())
}

/// "Saved: a.csv. Already there: b.csv", what /upload answered.
fn summary(v: &Value) -> String {
    [("saved", "Saved"), ("skipped", "Already there"), ("errors", "Refused")]
        .iter()
        .filter_map(|(k, label)| Some(list(v, k)).filter(|l| !l.is_empty()).map(|l| format!("{label}: {l}")))
        .collect::<Vec<_>>()
        .join(". ")
}

fn checked(f: &Value) -> Checked {
    let ok = f["ok"].as_bool().unwrap_or(false);
    let detail = if ok {
        let range = f["range"].as_array().filter(|r| r.len() == 2).map(|r| format!(", {} to {}", r[0].as_str().unwrap_or(""), r[1].as_str().unwrap_or(""))).unwrap_or_default();
        if f["names"].as_bool().unwrap_or(false) {
            let (matched, waiting) = (f["matched"].as_u64().unwrap_or(0) as usize, f["waiting"].as_u64().unwrap_or(0) as usize);
            let waits = if waiting > 0 { format!(", {}", anser_core::sources::waiting_line(waiting)) } else { String::new() };
            return Checked { name: f["name"].as_str().unwrap_or("").to_owned(), ok, detail: format!("{}{waits}{range}", anser_core::sources::told(f["label"].as_str().unwrap_or(""), matched)) };
        }
        let new = f["new"].as_u64().unwrap_or(0);
        let new = if new == 0 { "nothing new".to_owned() } else { format!("{new} new") };
        format!("{}: {} rows, {new}{range}", f["label"].as_str().unwrap_or(""), f["rows"].as_u64().unwrap_or(0))
    } else {
        f["error"].as_str().unwrap_or("not a format the server reads").to_owned()
    };
    Checked { name: f["name"].as_str().unwrap_or("").to_owned(), ok, detail }
}

/// The demo's made-up check of one picked file: an export by its
/// extension, with row counts from the name (stable across picks), else
/// refused as the server would.
fn demo_check(name: &str) -> Checked {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let label = match ext.as_str() {
        "csv" => "Bank export (CSV)",
        "xlsx" | "xls" => "Bank export (Excel)",
        "pdf" => "Card statement (PDF)",
        "xml" => "SMS backup",
        _ => {
            let why = if ext.is_empty() { "no extension".to_owned() } else { format!(".{ext} isn't read") };
            return Checked { name: name.to_owned(), ok: false, detail: format!("{why}: only .csv, .xlsx, .xls, .xml and .pdf exports are") };
        }
    };
    let seed = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let rows = 20 + seed % 180;
    let new = rows * (seed % 4) / 4;
    let new = if new == 0 { "nothing new".to_owned() } else { format!("{new} new") };
    Checked { name: name.to_owned(), ok: true, detail: format!("{label}, made up: {rows} rows, {new}") }
}

impl Up {
    pub fn new() -> Self {
        Up {
            over: signal(false),
            names: signal(vec![]),
            checked: signal(None),
            outcome: signal(None),
            busy: signal(false),
            paste: signal(String::new()),
            paste_date: signal(chrono::Local::now().format("%Y-%m-%d").to_string()),
            paste_note: signal(None),
        }
    }

    /// Drops and the Downloads banner hand paths, which a browser has none of.
    pub fn add(self, _paths: Vec<PathBuf>, _hooks: Hooks) {}

    pub fn add_held(self, _paths: Vec<PathBuf>, _hooks: Hooks) {}

    /// *Choose files…*: the browser's dialog, then the server's dry run.
    fn choose(self) {
        if self.busy.get_untracked() {
            return;
        }
        let pick = client::pick_files();
        ui::task(async move {
            let names = match pick.await {
                Ok(n) if !n.is_empty() => n,
                Ok(_) => return,
                Err(e) => {
                    self.checked.set(Some(Err(e)));
                    return;
                }
            };
            self.names.set(names);
            self.outcome.set(None);
            self.checked.set(None);
            if store::demo() {
                self.checked.set(Some(Ok(self.names.get_untracked().iter().map(|n| demo_check(n)).collect())));
                return;
            }
            self.busy.set(true);
            let r = client::send_picked("/api/preview").await;
            self.checked.set(Some(json_of(r).map(|v| v["files"].as_array().map(|a| a.iter().map(checked).collect()).unwrap_or_default())));
            self.busy.set(false);
        });
    }

    fn upload(self, hooks: Hooks) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        let fut = client::send_picked("/upload");
        ui::task(async move {
            let r = json_of(fut.await);
            self.busy.set(false);
            self.names.set(vec![]);
            self.checked.set(None);
            let saved = r.as_ref().is_ok_and(saved_any);
            self.outcome.set(Some(r.map(|v| summary(&v))));
            if saved {
                (hooks.saved)();
            }
        });
    }

    /// *Add* in the paste box: the confirmations, wrapped as an SMS backup
    /// file and sent through /upload like a chosen one.
    fn add_pasted(self, hooks: Hooks) {
        let msgs = anser_core::paste::confirmations_in(&self.paste.get_untracked());
        if msgs.is_empty() {
            self.paste_note.set(Some(Err("No HSBC FlexInvest confirmation found in that text.".into())));
            return;
        }
        let Ok(date) = chrono::NaiveDate::parse_from_str(self.paste_date.get_untracked().trim(), "%Y-%m-%d") else {
            self.paste_note.set(Some(Err("The date should look like 2026-09-14.".into())));
            return;
        };
        if store::demo() {
            self.paste_note.set(Some(Err("Demo: nothing is sent.".into())));
            return;
        }
        let name = anser_core::paste::file_name();
        let fut = client::send(anser_core::paste::upload_request(&name, &anser_core::paste::sms_xml(&msgs, date)));
        self.busy.set(true);
        self.paste_note.set(None);
        ui::task(async move {
            let r = json_of(fut.await);
            self.busy.set(false);
            let saved = r.as_ref().is_ok_and(saved_any);
            self.paste_note.set(Some(r.map(|v| {
                if saved_any(&v) {
                    format!("Saved: {}", list(&v, "saved"))
                } else if !list(&v, "skipped").is_empty() {
                    format!("Already there: {}", list(&v, "skipped"))
                } else {
                    format!("Refused: {}", list(&v, "errors"))
                }
            })));
            if saved {
                self.paste.set(String::new());
                (hooks.saved)();
            }
        });
    }
}

impl Default for Up {
    fn default() -> Self {
        Self::new()
    }
}

pub mod model {
    use std::path::PathBuf;

    pub fn path_of_uri(_uri: &str) -> Option<PathBuf> {
        None
    }
}

fn note(n: &Result<String, String>) -> AnyElement {
    match n {
        Ok(s) => ui::caption_wrap(s.clone()).into_element(),
        Err(e) => ui::caption_wrap(e.clone()).text_color(ui::money_out()).into_element(),
    }
}

pub fn render(s: &Store, up: Up, hooks: Hooks) -> Vec<AnyElement> {
    let caps = Capabilities::of(&s.bundle);
    let mut out = vec![pick_card(up, caps.upload_hint(), hooks.clone()).into_element()];
    if caps.paste_sms() {
        out.push(paste_card(up, hooks).into_element());
    }
    out
}

fn pick_card(up: Up, hint: String, hooks: Hooks) -> View {
    let supported = hooks.supported.clone();
    let rows = dynamic(move || {
        let busy = up.busy.get();
        let mut v: Vec<AnyElement> = vec![];
        match up.checked.get() {
            None if busy && !up.names.with(|n| n.is_empty()) => v.push(ui::caption("Checking the files on the server…").into_element()),
            None => {}
            Some(Err(e)) => v.push(note(&Err(e))),
            Some(Ok(files)) => {
                for f in &files {
                    let color = if f.ok { ui::money_in() } else { ui::money_out() };
                    v.push(view().flex_row().items_start().gap(px(8.0))
                        .child(view().pt(px(6.0)).child(ui::dot(color, 7.0)))
                        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
                            .child(text(f.name.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32))
                            .child(ui::caption_wrap(f.detail.clone())))
                        .into_element());
                }
                let good = files.iter().filter(|f| f.ok).count();
                if good > 0 {
                    let hooks = hooks.clone();
                    let label = if good == 1 { "Upload 1 file".to_owned() } else { format!("Upload {good} files") };
                    v.push(view().flex_row().child(if store::demo() {
                        ui::caption("Demo: files are checked, nothing is sent").into_element()
                    } else {
                        ui::button(&label, Some("arrow-up"), Btn::Primary, move || up.upload(hooks.clone())).into_element()
                    }).into_element());
                }
            }
        }
        if let Some(o) = up.outcome.get() {
            v.push(note(&o));
        }
        v
    });
    ui::card()
        .gap(px(sp::M))
        .max_w(px(760.0))
        .child(ui::title("Send exports to the server"))
        .child(ui::caption_wrap(format!("{} Each file is checked by the server first: what it is and how many of its rows are new. Nothing is written until you upload.", hint.replace("once its columns are mapped", "once its columns are mapped in the desktop app"))))
        .child(view().flex_row().flex_wrap().items_center().gap(px(sp::M))
            .child(ui::button("Choose files…", Some("folder"), Btn::Primary, move || up.choose()))
            .child(ui::button("Which banks are supported?", None, Btn::Ghost, move || supported())))
        .child(view().gap(px(sp::M)).child(rows))
}

/// *Paste a message*: the SMS text instead of an SMS Backup XML.
fn paste_card(up: Up, hooks: Hooks) -> View {
    let add = move || up.add_pasted(hooks.clone());
    ui::card()
        .gap(px(sp::M))
        .max_w(px(760.0))
        .child(ui::title("Paste a message"))
        .child(ui::caption_wrap("An HSBC FlexInvest confirmation SMS, copied as text (one or several). It goes through the same check and upload as an SMS backup."))
        .child(view().p(px(8.0)).rounded(ui::r(6.0)).border_1().border_color(theme().input)
            .child(input().multiline(true).w_full().min_h(px(60.0)).text_size(px(ts::BODY))
                .placeholder("Paste the HSBC FlexInvest SMS here, or several")
                .value(move || up.paste.get())
                .on_change(move |v: &str| up.paste.set(v.to_owned()))))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::caption("SMS date"))
            .child(view().w(px(130.0)).h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
                .child(input().w_full().text_size(px(ts::BODY)).placeholder("YYYY-MM-DD")
                    .value(move || up.paste_date.get())
                    .on_change(move |v: &str| up.paste_date.set(v.to_owned()))))
            .child(ui::button("Add", Some("arrow-up"), Btn::Primary, add)))
        .child(dynamic(move || up.paste_note.get().map(|n| vec![note(&n)]).unwrap_or_default()))
}

pub fn drag_overlay(_over: Signal<bool>) -> View {
    view()
}

#[cfg(test)]
mod tests {
    use super::demo_check;

    #[test]
    fn the_demo_reads_exports_and_refuses_the_rest() {
        let a = demo_check("statement.CSV");
        assert!(a.ok && a.detail.starts_with("Bank export (CSV), made up:"));
        assert_eq!(a, demo_check("statement.CSV"), "the same name, the same made-up counts");
        assert!(!demo_check("notes.txt").ok);
        assert!(!demo_check("README").ok);
    }
}
