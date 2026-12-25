//! Settings › Data sources: every API source with its state (configured,
//! from where, the last 4 characters of each key, the last error), an
//! Add/Edit form with the catalog's fields and steps, Test, then Save (the
//! server tests again and refuses a key that can trade or withdraw), and
//! Remove. Below them, Account countries: where each bank or card account
//! is, so a trip is told from home (anser_core::base).
//!
//! Keys typed here go to the server and are never shown again; an empty
//! field on Edit keeps the stored value.

use std::rc::Rc;

use anser_core::client::{self, Request};
use nsh_base::{menu, theme};
use nsh_core::element::input;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use crate::filterbar::{POPUP, check_item, menu_line};
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

/// JSON that is never equal: every load or reply redraws.
#[derive(Clone, Default)]
pub(super) struct Json(pub(super) Option<Value>);

impl PartialEq for Json {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// The tab's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Src {
    catalog: Signal<Json>,
    status: Signal<Json>,
    load_error: Signal<Option<String>>,
    /// the source whose form is open
    editing: Signal<Option<String>>,
    /// the open form's fields: (key, typed)
    fields: Signal<Vec<(String, String)>>,
    busy: Signal<bool>,
    /// (ok, text) of the last test, save or remove
    note: Signal<Option<(bool, String)>>,
    loaded: Signal<bool>,
}

impl Src {
    pub fn new() -> Self {
        Src {
            catalog: signal(Json::default()),
            status: signal(Json::default()),
            load_error: signal(None),
            editing: signal(None),
            fields: signal(Vec::new()),
            busy: signal(false),
            note: signal(None),
            loaded: signal(false),
        }
    }

    pub fn refresh(self) {
        self.loaded.set(true);
        ui::task(self.refresh_async());
    }

    /// [`Src::refresh`] as a future (the setup wizard goes on once it's in).
    pub(crate) async fn refresh_async(self) {
        self.loaded.set(true);
        match json_of(client::send(Request::new("GET", "/api/sources/catalog")).await) {
            Ok(v) => {
                self.load_error.set(None);
                self.catalog.set(Json(Some(v)))
            }
            Err(e) => self.load_error.set(Some(e)),
        }
        if let Ok(v) = json_of(client::send(Request::new("GET", "/api/sources")).await) {
            self.status.set(Json(Some(v)));
        }
    }

    /// The raw catalog answer, without asking for it (None until it came).
    pub(crate) fn catalog_now(self) -> Option<Value> {
        self.catalog.with_untracked(|c| c.0.clone())
    }

    /// The open form is saving or testing.
    pub(crate) fn busy(self) -> bool {
        self.busy.get()
    }

    /// Something is typed in the open form.
    pub(crate) fn typed(self) -> bool {
        self.fields.with(|f| f.iter().any(|(_, v)| !v.trim().is_empty()))
    }

    /// The server holds a key for `key` already.
    pub(crate) fn configured(self, key: &str) -> bool {
        self.state(key)["configured"] == json!(true)
    }

    /// The form's note: the last test, save or refusal.
    pub(crate) fn note_now(self) -> Option<(bool, String)> {
        self.note.get()
    }

    /// The source whose form is open.
    pub(crate) fn editing_now(self) -> Option<String> {
        self.editing.get_untracked()
    }

    /// The catalog, loading it on first use (Supported sources shares it).
    pub fn catalog(self) -> Option<Value> {
        if !self.loaded.get_untracked() {
            self.refresh();
        }
        self.catalog.with(|c| c.0.clone())
    }

    pub fn load_error(self) -> Option<String> {
        self.load_error.get()
    }

    /// Open `key`'s form (Supported sources' Set up).
    pub fn set_up(self, key: &str) {
        if let Some(e) = self.entries().into_iter().find(|e| e["key"] == json!(key)) {
            self.edit(&e);
        }
    }

    fn entries(self) -> Vec<Value> {
        self.catalog.with(|c| c.0.as_ref().and_then(|c| c.get("api")).and_then(Value::as_array).cloned().unwrap_or_default())
    }

    fn state(self, key: &str) -> Value {
        self.status.with(|s| s.0.as_ref().and_then(|s| s.get("api")).and_then(Value::as_array)
            .and_then(|a| a.iter().find(|x| x["key"] == json!(key)).cloned())
            .unwrap_or(Value::Null))
    }

    fn edit(self, entry: &Value) {
        let key = entry["key"].as_str().unwrap_or("").to_string();
        let fields = entry["fields"].as_array().cloned().unwrap_or_default().iter()
            .map(|f| (f["key"].as_str().unwrap_or("").to_string(), String::new())).collect();
        self.fields.set(fields);
        self.editing.set(Some(key));
        self.note.set(None);
    }

    fn close(self) {
        self.editing.set(None);
        self.fields.set(Vec::new());
        self.note.set(None);
    }

    fn body(self) -> Value {
        let m: serde_json::Map<String, Value> = self.fields.get_untracked().into_iter()
            .filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k, json!(v.trim()))).collect();
        json!({"fields": m})
    }

    fn test(self) {
        let Some(key) = self.editing.get_untracked() else { return };
        self.busy.set(true);
        self.note.set(Some((true, if key == "ibkr" { "Testing… (IBKR can take up to a minute)" } else { "Testing…" }.into())));
        let req = Request::new("POST", &format!("/api/sources/{key}/test")).json(&self.body());
        ui::task(async move {
            let r = json_of(client::send(req).await);
            self.busy.set(false);
            self.note.set(Some(match r {
                Ok(v) => (v["ok"] == json!(true), v["test"]["detail"].as_str().unwrap_or("").to_string()),
                Err(e) => (false, e),
            }));
        });
    }

    /// Test, then save (the server tests again); `changed` once it's saved.
    pub(crate) fn save(self, changed: Rc<dyn Fn()>) {
        let Some(key) = self.editing.get_untracked() else { return };
        self.busy.set(true);
        self.note.set(Some((true, "Testing, then saving…".into())));
        let req = Request::new("PUT", &format!("/api/sources/{key}/secret")).json(&self.body());
        ui::task(async move {
            let r = client::send(req).await;
            self.busy.set(false);
            match r {
                Ok(resp) if resp.ok() => {
                    let v = resp.json();
                    self.close();
                    self.note.set(Some((true, format!("Saved. {} The server is fetching its data now.", v["test"]["detail"].as_str().unwrap_or("")))));
                    self.refresh();
                    changed();
                }
                Ok(resp) if resp.status == 422 => {
                    let v = resp.json();
                    self.note.set(Some((false, format!("Not saved: {}", v["test"]["detail"].as_str().unwrap_or("the test failed")))));
                }
                other => self.note.set(Some((false, json_of(other).err().unwrap_or_default()))),
            }
        });
    }

    fn remove(self, key: String, changed: Rc<dyn Fn()>) {
        self.busy.set(true);
        ui::task(async move {
            let r = json_of(client::send(Request::new("DELETE", &format!("/api/sources/{key}/secret"))).await);
            self.busy.set(false);
            self.note.set(Some(match r {
                Ok(v) => {
                    let left = v["still_configured_elsewhere"].as_array().map(|a| a.len()).unwrap_or(0);
                    self.refresh();
                    changed();
                    (true, if left > 0 { "Removed from the store; some keys are still set in the server's .env or environment.".into() } else { "Removed.".into() })
                }
                Err(e) => (false, e),
            }));
        });
    }
}

impl Default for Src {
    fn default() -> Self {
        Self::new()
    }
}

/// The JSON of a 2xx reply, else its error in words.
pub(crate) fn json_of(r: client::Reply) -> Result<Value, String> {
    match r {
        Ok(resp) if resp.ok() => Ok(resp.json()),
        Ok(resp) if resp.status == 401 => Err("this device isn't signed in to the server: pair it in Settings, Account".into()),
        Ok(resp) => Err(resp.error()),
        Err(e) => Err(e),
    }
}

fn note(n: Option<(bool, String)>) -> Option<View> {
    n.map(|(ok, n)| view().child(ui::caption_wrap(n).text_color(if ok { theme().muted_foreground } else { ui::money_out() })))
}

fn status_line(st: &Value) -> Option<View> {
    if st.is_null() {
        return None;
    }
    let configured = st["configured"] == json!(true);
    let via = st["configured_via"].as_str().map(|v| match v {
        "store" => "the encrypted store",
        ".env" => "the server's .env",
        _ => "the server's environment",
    });
    let hints: Vec<String> = st["fields"].as_array().cloned().unwrap_or_default().iter()
        .filter_map(|f| Some(format!("{} {}", f["key"].as_str()?.to_lowercase().replace('_', " "), f["hint"].as_str()?)))
        .collect();
    let mut line = if configured { format!("Configured, from {}", via.unwrap_or("?")) } else { "Not configured".into() };
    if !hints.is_empty() {
        line.push_str(&format!(" · {}", hints.join(", ")));
    }
    Some(view().gap(px(2.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::dot(if configured { ui::money_in() } else { theme().muted_foreground }, 7.0))
            .child(ui::caption_wrap(line).flex_1().min_w(px(0.0))))
        .when_some(st["last_error"].as_str().map(String::from), |d, e| d.child(ui::caption_wrap(format!("Last fetch failed: {e}")).text_color(ui::money_out()))))
}

/// The open form's steps, what the server refuses and its fields, with no
/// buttons: [`form`] adds Test / Save / Cancel; the setup wizard has its own.
pub(crate) fn form_fields(src: Src, key: &str, input_h: f32) -> Option<View> {
    let entry = src.entries().into_iter().find(|e| e["key"] == json!(key))?;
    let st = src.state(key);
    let (steps, inputs) = steps_and_inputs(src, &entry, &st, input_h);
    Some(view().gap(px(8.0))
        .child(view().gap(px(3.0)).children(steps))
        .child(ui::caption_wrap(format!("Refused: {}.", entry["refuses"].as_str().unwrap_or(""))))
        .children(inputs))
}

fn steps_and_inputs(src: Src, entry: &Value, st: &Value, h: f32) -> (Vec<Text>, Vec<View>) {
    let steps = entry["instructions"].as_array().cloned().unwrap_or_default();
    let specs = entry["fields"].as_array().cloned().unwrap_or_default();
    let inputs = specs.iter().enumerate().map(|(i, f)| {
        let fk = f["key"].as_str().unwrap_or("").to_string();
        let set = st["fields"].as_array().is_some_and(|a| a.iter().any(|x| x["key"] == json!(fk) && x["set"] == json!(true)));
        let label = f["label"].as_str().unwrap_or(&fk).to_string();
        let ph = if set { "set: leave empty to keep".to_string() } else { label.clone() };
        let secret = f["secret"].as_bool().unwrap_or(false);
        view().gap(px(3.0))
            .child(text(label).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM))
            .child(view().h(px(h)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
                .child(input().w_full().text_size(px(ts::BODY)).placeholder(ph).masked(secret)
                    .value(move || src.fields.with(|v| v.get(i).map(|x| x.1.clone()).unwrap_or_default()))
                    .on_change(move |v: &str| src.fields.update(|f| if let Some(x) = f.get_mut(i) { x.1 = v.to_owned() }))))
            .when_some(f["help"].as_str().filter(|h| !h.is_empty()).map(String::from), |d, h| d.child(ui::caption_wrap(h)))
    }).collect::<Vec<_>>();
    let steps = steps.iter().enumerate().map(|(i, s)| ui::caption_wrap(format!("{}. {}", i + 1, s.as_str().unwrap_or(""))).text_color(theme().foreground)).collect();
    (steps, inputs)
}

fn form(src: Src, entry: &Value, st: &Value, changed: Rc<dyn Fn()>) -> View {
    let busy = src.busy.get();
    let (steps, inputs) = steps_and_inputs(src, entry, st, 30.0);
    view().gap(px(8.0)).mt(px(8.0)).p(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(theme().border)
        .child(view().gap(px(3.0)).children(steps))
        .child(ui::caption_wrap(format!("Refused: {}.", entry["refuses"].as_str().unwrap_or(""))))
        .children(inputs)
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(ui::button(if busy { "Working…" } else { "Test" }, None, Btn::Outline, move || src.test()))
            .child(ui::button("Save", None, Btn::Primary, move || src.save(changed.clone())))
            .child(ui::button("Cancel", None, Btn::Ghost, move || src.close())))
        .when_some(note(src.note.get()), |d, n| d.child(n))
}

/// Account countries: one row per bank or card source with rows.
fn accounts(src: Src, changed: Rc<dyn Fn()>) -> Option<View> {
    let files = src.catalog.with(|c| c.0.as_ref()?.get("files")?.as_array().cloned())?;
    let with_rows: Vec<String> = src.status.with(|s| s.0.as_ref()?.get("files")?.as_array().map(|a| a.iter()
        .filter(|f| f["rows"].as_i64().unwrap_or(0) > 0)
        .filter_map(|f| f["source"].as_str().map(String::from)).collect()))?;
    let shown: Vec<Value> = files.into_iter()
        .filter(|f| matches!(f["kind"].as_str(), Some("bank" | "card")))
        .filter(|f| f["key"].as_str().is_some_and(|k| with_rows.iter().any(|s| s == k)))
        .collect();
    if shown.is_empty() {
        return None;
    }
    let home = anser_core::base::get();
    let label = |cc: Option<&str>| match cc {
        Some(c) => format!("{} ({c})", anser_core::travel::place_name(c)),
        None => "By currency".to_string(),
    };
    let mut card = ui::card().gap(px(6.0));
    for f in shown {
        let key = f["key"].as_str().unwrap_or("").to_string();
        let default = f["country"].as_str().map(String::from);
        let now = home.account_country(&key);
        let mut choices: Vec<Option<String>> = vec![None];
        for c in default.iter().cloned().chain(home.country.clone()).chain(anser_core::base::COUNTRY_CHOICES.iter().map(|c| c.to_string())) {
            if !choices.contains(&Some(c.clone())) {
                choices.push(Some(c));
            }
        }
        let mut m = menu().popup_class(POPUP).trigger(ui::button(&label(now.as_deref()), Some("chevron-down"), Btn::Outline, || {}));
        for (i, c) in choices.into_iter().enumerate() {
            let suffix = if c == default && default.is_some() { " · default" } else { "" };
            let (k, d, changed) = (key.clone(), default.clone(), changed.clone());
            let checked = c == now;
            if i == 1 {
                m = m.child(menu_line());
            }
            m = m.child(check_item(&format!("{}{suffix}", label(c.as_deref())), checked, move || {
                // the catalog's default goes back to "unset"
                let set = if c == d { None } else { Some(c.clone()) };
                if let Some(write) = anser_core::base::set_account_country(&k, set) {
                    // sync once the server has it (the trips follow at once meanwhile)
                    let changed = changed.clone();
                    ui::task(async move {
                        let _ = write.await;
                        changed();
                    });
                }
                src.status.update(|_| {});
            }));
        }
        card = card.child(view().flex_row().items_center().gap(px(8.0))
            .child(text(f["label"].as_str().unwrap_or(&key).to_string()).flex_1().text_size(px(ts::BODY)))
            .child(m));
    }
    card = card.child(crate::saving::line("accounts", Some(String::new()), None));
    Some(card.child(ui::caption_wrap("Where each account is: its rows place you there, so trips are told from home. By currency: a JPY account was spent in Japan.").pt(px(4.0))))
}

/// The tab: `changed` runs after a remove, a country or a new source's save
/// (the app syncs); `fetch` has the server ask the sources again, also after
/// a key was replaced. `fetching`: a sync or a fetch is under way.
pub fn render(src: Src, changed: Rc<dyn Fn()>, fetch: Rc<dyn Fn()>, fetching: bool) -> View {
    if !src.loaded.get_untracked() {
        src.refresh();
    }
    let loaded = src.catalog.with(|c| c.0.is_some());
    if !loaded {
        return ui::card().child(ui::caption(match src.load_error.get() {
            Some(e) => format!("Couldn't load the sources: {e}"),
            None => "Loading the sources…".into(),
        }));
    }
    let editing = src.editing.get();
    let mut list = ui::card().gap(px(12.0));
    for entry in src.entries() {
        let key = entry["key"].as_str().unwrap_or("").to_string();
        let st = src.state(&key);
        let configured = st["configured"] == json!(true);
        let in_store = st["configured_via"] == json!("store");
        let open = editing.as_deref() == Some(key.as_str());
        let e2 = entry.clone();
        let (k2, ch) = (key.clone(), changed.clone());
        list = list.child(view().gap(px(4.0))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(text(entry["label"].as_str().unwrap_or("").to_string()).flex_1().text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD))
                .when(!open, |d| d.child(ui::button(if configured { "Edit" } else { "Add" }, Some(if configured { "settings" } else { "plus" }), Btn::Outline,
                    move || src.edit(&e2))))
                .when(in_store && !open, |d| d.child(ui::button("Remove", None, Btn::Ghost, move || src.remove(k2.clone(), ch.clone())))))
            .when_some(status_line(&st), |d, l| d.child(l))
            .when(open, |d| d.child(form(src, &entry, &st, if configured { fetch.clone() } else { changed.clone() }))));
    }
    // a form's note sits under its buttons; with none open, under the list
    let list = list.when_some(note(src.note.get()).filter(|_| editing.is_none()), |d, n| d.child(n))
        .child(ui::caption_wrap("Read-only keys only. They are tested before they are saved, kept encrypted on the server, and never shown again."));
    let any = src.entries().iter().any(|e| src.state(e["key"].as_str().unwrap_or(""))["configured"] == json!(true));
    view().gap(px(sp::M)).max_w(px(820.0))
        .child(ui::section("API sources", "keys the server fetches with"))
        .when(any, |d| d.child(view().flex_row().flex_wrap().items_center().gap(px(10.0))
            .child(ui::button(if fetching { "Fetching…" } else { "Fetch now" }, Some("rotate-cw"), Btn::Outline, move || fetch()))
            .child(ui::caption_wrap("Asks every source for new data. The server also does it by itself: once a day, shared expenses every half hour.").flex_1().min_w(px(220.0)))))
        .child(list)
        .when_some(accounts(src, changed), |d, a| d.child(ui::section("Account countries", "where each account is, for trips")).child(a))
}
