//! Upload: drop bank, card or crypto exports (anywhere in the window, or
//! "Choose files…"), see what each one is and how many of its rows are new,
//! then send the server only what it doesn't have and sync.
//!
//! * up to one file per core parses at once, off the UI thread; each row
//!   updates as its file finishes ([`model::parse_one`])
//! * a parsed file uploads at once, one request at a time, skipping any
//!   whose md5 the server already holds
//! * a drop that saved anything calls [`Hooks::saved`]: the app then syncs,
//!   so the new rows reach every page
//! * *Paste a message*: an HSBC FlexInvest text, wrapped as an SMS-backup
//!   file (`anser_core::paste`) and queued like any dropped file; shown
//!   only to a user with an HSBC source (`Capabilities::paste_sms`)
//!
//! The drop zone names only the formats of the user's own sources
//! (`Capabilities::upload_hint`).
//!
//! Changed from the GPUI page:
//! * a file uploads as soon as *it* has parsed, not once the whole drop has
//!   (a slow PDF no longer holds back the CSVs beside it); the sync still
//!   waits for the last one
//! * a drop on any page opens this one, and while files are dragged over the
//!   window it says so (the GPUI page lit up only its own dashed box)
//! * a failed or unreadable file has *Try again*; any finished row has a
//!   remove button
//! * the busy spinner is one shared tick, drawn only where a file is busy
//! * one place picks the replica and the server ([`model::replica`],
//!   [`model::server`]) so `--demo` never touches the real ones; there an
//!   upload is refused, as in the GPUI demo
//! * the page keeps its files across page switches
//!
//! * an unknown CSV or spreadsheet's row has *Map columns…*: [`mapper`], a
//!   sheet that writes a format file, sends it to the server and reads the
//!   file again as a known source (the GPUI page dropped its own "saved"
//!   note by clearing it; here it stays)
//! * *Review* on the Downloads banner ([`crate::pages::downloads`]) queues
//!   files *held*: parsed, with an *Upload N files* button and a *Skip* per
//!   file; *Import all* queues them like a drop
//! * *Which banks are supported?* opens Settings > Supported sources
//!   ([`Hooks::supported`])
//!
//! Dev aids: `ANSER_DESKTOP_UPLOAD=path1:path2` enqueues files at start,
//! `ANSER_DESKTOP_UPLOAD_STEP_MS` slows each stage down for a mid-flow
//! screenshot.

pub mod mapper;
pub mod model;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use anser_core::capabilities::Capabilities;
use anser_core::upload::Ingested;
use nsh_base::theme;
use nsh_core::element::{file_dialog, input, timer};
use nsh_core::prelude::*;

use crate::fmt;
use crate::logo;
use crate::store::{self, Store};
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use model::{FileRow, Preview, Queue, Scratch, Sent, Stage, plural};

const HISTORY: usize = 12;
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// What the page asks of the app.
#[derive(Clone)]
pub struct Hooks {
    /// a drop saved something on the server: sync, so every page sees it
    pub saved: Rc<dyn Fn()>,
    /// "Which banks are supported?": Settings, on its Supported sources tab
    pub supported: Rc<dyn Fn()>,
}

/// The queue (never equal: every change redraws).
#[derive(Clone, Default)]
struct Rows(Queue);

impl PartialEq for Rows {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// The drops that wait for the user's go (the Downloads banner's *Review*;
/// never equal: every change redraws).
#[derive(Clone, Default)]
struct Held(Vec<Rc<Flow>>);

impl PartialEq for Held {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Up {
    rows: Signal<Rows>,
    note: Signal<Option<String>>,
    /// *Paste a message*: the pasted text and its date
    paste: Signal<String>,
    paste_date: Signal<String>,
    /// files are being dragged over the window
    pub over: Signal<bool>,
    held: Signal<Held>,
    /// the column mapper's sheet
    map: mapper::Map,
    /// the spinner's frame
    spin: Signal<usize>,
    ticking: Signal<bool>,
}

/// One drop's work: what is left to parse, what waits to upload.
struct Flow {
    todo: RefCell<VecDeque<usize>>,
    /// files not through parsing yet
    pending: Cell<usize>,
    ready: RefCell<VecDeque<usize>>,
    sending: Cell<bool>,
    /// parsed files wait for [`Up::release`] instead of uploading
    hold: Cell<bool>,
    known: RefCell<Option<BTreeSet<String>>>,
    saved: Cell<usize>,
    scratch: Arc<Scratch>,
    demo: bool,
    hooks: Hooks,
}

impl Up {
    pub fn new() -> Self {
        let up = Up {
            rows: signal(Rows::default()),
            note: signal(None),
            paste: signal(String::new()),
            paste_date: signal(chrono::Local::now().format("%Y-%m-%d").to_string()),
            over: signal(false),
            held: signal(Held::default()),
            map: mapper::Map::new(),
            spin: signal(0),
            ticking: signal(false),
        };
        up
    }

    /// Dev aid: ANSER_DESKTOP_UPLOAD queues files at start.
    pub fn from_env(self, hooks: &Hooks) {
        if let Some(v) = std::env::var_os("ANSER_DESKTOP_UPLOAD") {
            self.add(std::env::split_paths(&v).collect(), hooks.clone());
        }
    }

    /// Queue dropped or picked files (a folder stands for its files) and
    /// start on them.
    pub fn add(self, paths: Vec<PathBuf>, hooks: Hooks) {
        self.queue(paths, hooks, false);
    }

    /// Queue files that wait, parsed, for the user's *Upload* (the
    /// Downloads banner's *Review*).
    pub fn add_held(self, paths: Vec<PathBuf>, hooks: Hooks) {
        self.queue(paths, hooks, true);
    }

    fn queue(self, paths: Vec<PathBuf>, hooks: Hooks, hold: bool) {
        self.note.set(None);
        let mut ids = Vec::new();
        self.rows.update(|r| ids = r.0.enqueue(&paths));
        if ids.is_empty() {
            return;
        }
        let demo = store::demo();
        prepare_formats(demo);
        let flow = Rc::new(Flow {
            pending: Cell::new(ids.len()),
            todo: RefCell::new(ids.iter().copied().collect()),
            ready: RefCell::new(VecDeque::new()),
            sending: Cell::new(false),
            hold: Cell::new(hold),
            known: RefCell::new(None),
            saved: Cell::new(0),
            scratch: Arc::new(Mutex::new(None)),
            demo,
            hooks,
        });
        if hold {
            self.held.update(|h| h.0.push(flow.clone()));
        }
        for _ in 0..model::parallel().min(ids.len()) {
            let flow = flow.clone();
            ui::task(async move { self.worker(flow).await });
        }
        self.start_tick();
    }

    /// Parse files off the drop's list until it is empty.
    async fn worker(self, flow: Rc<Flow>) {
        let replica = model::replica(flow.demo);
        loop {
            let Some(id) = flow.todo.borrow_mut().pop_front() else { break };
            let Some(path) = self.rows.with_untracked(|r| r.0.get(id).map(|r| r.path.clone())) else {
                flow.pending.set(flow.pending.get() - 1);
                continue;
            };
            self.set(id, Stage::Parsing);
            let (p, rep, scratch) = (path, replica.clone(), flow.scratch.clone());
            let (md5, stage) = match blocking(move || model::parse_one(&p, &rep, &scratch)).await {
                Ok(r) => r,
                Err(e) => (None, Stage::Error(format!("{e:?}"))),
            };
            let parsed = matches!(stage, Stage::Parsed(_));
            // ready before the row shows as parsed: a held row must draw as held
            if parsed {
                flow.ready.borrow_mut().push_back(id);
            }
            self.rows.update(|r| {
                r.0.set_md5(id, md5);
                r.0.set(id, stage);
            });
            flow.pending.set(flow.pending.get() - 1);
            if parsed {
                if !flow.hold.get() {
                    self.kick_sender(flow.clone());
                }
            }
        }
        self.finish(&flow);
    }

    /// Upload what is ready, one file at a time, never a file whose
    /// content the server already holds. One sender per drop.
    fn kick_sender(self, flow: Rc<Flow>) {
        if flow.sending.replace(true) {
            return;
        }
        ui::task(async move {
            let (server, replica) = (model::server(flow.demo), model::replica(flow.demo));
            if flow.known.borrow().is_none() {
                let (s, r) = (server.clone(), replica.clone());
                let known = blocking(move || model::known_hashes(&s, &r)).await.unwrap_or_default();
                *flow.known.borrow_mut() = Some(known);
            }
            loop {
                let Some(id) = flow.ready.borrow_mut().pop_front() else { break };
                let Some((p, path, md5)) = self.rows.with_untracked(|r| match r.0.get(id) {
                    Some(FileRow { stage: Stage::Parsed(p), path, md5, .. }) => Some((p.clone(), path.clone(), md5.clone())),
                    _ => None,
                }) else {
                    continue;
                };
                let already = md5.as_ref().is_some_and(|m| flow.known.borrow().as_ref().is_some_and(|k| k.contains(m)));
                if already {
                    self.set(id, Stage::Done(p, Sent::AlreadyOnServer));
                    continue;
                }
                self.set(id, Stage::Uploading(p.clone()));
                let s = server.clone();
                let sent = match blocking(move || model::send_one(&s, &path)).await {
                    Ok(s) => s,
                    Err(e) => Sent::Failed(format!("{e:?}")),
                };
                if matches!(sent, Sent::Saved(_) | Sent::SameContent) {
                    if let (Some(m), Some(k)) = (md5, flow.known.borrow_mut().as_mut()) {
                        k.insert(m);
                    }
                }
                if matches!(sent, Sent::Saved(_)) {
                    flow.saved.set(flow.saved.get() + 1);
                }
                self.set(id, Stage::Done(p, sent));
            }
            flow.sending.set(false);
            self.finish(&flow);
        });
    }

    /// The drop is over once nothing is left to parse or send: a drop that
    /// saved anything asks the app to sync.
    fn finish(self, flow: &Flow) {
        if flow.pending.get() == 0 && flow.ready.borrow().is_empty() && !flow.sending.get() && flow.saved.replace(0) > 0 {
            (flow.hooks.saved)();
        }
    }

    fn set(self, id: usize, stage: Stage) {
        self.rows.update(|r| r.0.set(id, stage));
    }

    /// One tick for every spinner, while any file is busy.
    fn start_tick(self) {
        if self.ticking.get_untracked() {
            return;
        }
        self.ticking.set(true);
        ui::task(async move {
            // a held file waits for the user, not for a spinner
            while self.rows.with_untracked(|r| r.0.rows.iter().any(|f| matches!(f.stage, Stage::Queued | Stage::Parsing | Stage::Uploading(_)))) {
                timer(Duration::from_millis(90)).await;
                self.spin.update(|n| *n = (*n + 1) % SPINNER.len());
            }
            self.ticking.set(false);
        });
    }

    /// Pick files with the system's dialog.
    fn choose(self, hooks: Hooks) {
        ui::task(async move {
            match file_dialog().title("Upload exports").button_label("Upload").open_files().await {
                // none: cancelled
                Ok(paths) if paths.is_empty() => {}
                Ok(paths) => self.add(paths, hooks),
                Err(e) => self.note.set(Some(format!("The file picker didn't open ({e}). Drop the files on the window instead."))),
            }
        });
    }

    /// *Add* in the paste box: the confirmations in the text, as an SMS
    /// backup file in a scratch folder, queued like a dropped file.
    fn add_pasted(self, hooks: Hooks) {
        match paste_file(&self.paste.get_untracked(), &self.paste_date.get_untracked()) {
            Ok(path) => {
                self.paste.set(String::new());
                self.add(vec![path], hooks);
            }
            Err(note) => self.note.set(Some(note)),
        }
    }

    /// The held drops with files parsed and waiting: (drop, how many).
    fn held_ready(self) -> Vec<(Rc<Flow>, usize)> {
        let flows = self.held.with(|h| h.0.clone());
        self.rows.with(|r| {
            flows.into_iter().filter(|f| f.hold.get()).filter_map(|f| {
                let n = f.ready.borrow().iter().filter(|id| matches!(r.0.get(**id), Some(FileRow { stage: Stage::Parsed(_), .. }))).count();
                (n > 0).then_some((f, n))
            }).collect()
        })
    }

    /// Is row `id` parsed and held for the user's go?
    fn is_held(self, id: usize) -> bool {
        self.held.with(|h| h.0.iter().any(|f| f.hold.get() && f.ready.borrow().contains(&id)))
    }

    /// *Upload N files*: send a held drop.
    fn release(self, flow: Rc<Flow>) {
        flow.hold.set(false);
        self.held.update(|h| h.0.retain(|f| !Rc::ptr_eq(f, &flow)));
        self.kick_sender(flow);
    }

    /// *Map columns…* on an unknown file: open the sheet.
    fn open_map(self, id: usize) {
        if let Some((path, name)) = self.rows.with_untracked(|r| r.0.get(id).map(|r| (r.path.clone(), r.name.clone()))) {
            self.map.begin(id, path, name);
        }
    }

    /// A format was saved for a row's file: send it to the server (its
    /// ingest needs it), and read the file again, now as a known source.
    fn mapped(self, saved: mapper::Saved, hooks: Hooks) {
        let mapper::Saved { id, path, def } = saved;
        self.rows.update(|r| r.0.remove(id));
        self.add(vec![path], hooks);
        let demo = store::demo();
        if demo {
            self.note.set(Some(format!("Saved the {} format here. The demo has no server to send it to.", def.label)));
            return;
        }
        self.note.set(Some(format!("Saved the {} format; sending it to the server…", def.label)));
        let server = model::server(false);
        ui::task(async move {
            let label = def.label.clone();
            let sent = blocking(move || crate::formats::push(&def.id, &server).map_err(|e| format!("{e:#}"))).await;
            let why = match sent {
                Ok(Ok(())) => {
                    self.note.set(Some(format!("The {label} format is on the server too: its ingest reads these files now.")));
                    return;
                }
                Ok(Err(e)) => e,
                Err(e) => format!("{e:?}"),
            };
            self.note.set(Some(format!(
                "The {label} format is saved here, but the server didn't take it ({why}). Its files upload, and are read once it has the format."
            )));
        });
    }

    /// Put a failed file back in line.
    fn retry(self, id: usize, hooks: Hooks) {
        let Some(path) = self.rows.with_untracked(|r| r.0.get(id).map(|r| r.path.clone())) else { return };
        self.rows.update(|r| r.0.remove(id));
        self.add(vec![path], hooks);
    }
}

impl Default for Up {
    fn default() -> Self {
        Self::new()
    }
}

/// Point the engine at the format definitions, and (once, in the
/// background) fetch the server's own, so files they read preview here.
pub fn prepare_formats(demo: bool) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        anser_engine::sources::format::set_dirs(if demo {
            vec![crate::formats::local_dir()]
        } else {
            vec![crate::formats::local_dir(), crate::formats::server_dir()]
        });
        if !demo {
            let server = model::server(false);
            drop(blocking(move || crate::formats::pull(&server)));
        }
    });
}

/// The pasted text as an SMS backup file ready to queue, or what to tell
/// the user.
fn paste_file(text: &str, date: &str) -> Result<PathBuf, String> {
    let msgs = anser_core::paste::confirmations_in(text);
    if msgs.is_empty() {
        return Err("No HSBC FlexInvest confirmation found in that text.".into());
    }
    let Ok(date) = chrono::NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d") else {
        return Err("The date should look like 2026-09-14.".into());
    };
    let dir = std::env::temp_dir().join("anser-paste");
    let path = dir.join(anser_core::paste::file_name());
    std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&path, anser_core::paste::sms_xml(&msgs, date)))
        .map_err(|e| format!("Couldn't prepare the message for upload ({e})."))?;
    Ok(path)
}

// ---------- rendering ----------

pub fn render(s: &Store, up: Up, hooks: Hooks) -> Vec<AnyElement> {
    let caps = Capabilities::of(&s.bundle);
    let demo = store::demo();
    up.from_env_once(&hooks);
    let mut out: Vec<AnyElement> = vec![drop_zone(up, &model::server(demo), caps.upload_hint(), hooks.clone()).into_element()];
    if caps.paste_sms() {
        out.push(paste_card(up, hooks.clone()).into_element());
    }
    out.push(dynamic(move || {
        up.note.get().map(|n| vec![text(n).text_size(px(ts::CAPTION)).text_color(ui::tok("warning")).into_element()]).unwrap_or_default()
    }).into_element());
    let files_hooks = hooks.clone();
    out.push(dynamic(move || {
        if up.rows.with(|r| r.0.rows.is_empty()) { vec![] } else { vec![files_card(up, files_hooks.clone()).into_element()] }
    }).into_element());
    out.push(mapper::render(up.map, {
        let hooks = hooks.clone();
        Rc::new(move |saved| up.mapped(saved, hooks.clone()))
    }).into_element());
    out.push(ui::section("Ingested on the server", "newest first, as of the last sync").into_element());
    out.push(history_card(&anser_core::upload::replica_history(&model::replica(demo), HISTORY)).into_element());
    out
}

impl Up {
    fn from_env_once(self, hooks: &Hooks) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| self.from_env(hooks));
    }
}

fn drop_zone(up: Up, server: &str, hint: String, hooks: Hooks) -> View {
    let over = up.over;
    let hooks2 = hooks.clone();
    view()
        .items_center()
        .gap(px(sp::M))
        .py(px(34.0))
        .px(px(sp::L))
        .rounded(ui::r(10.0))
        .border_2()
        .border_dashed()
        .border_color(move || if over.get() { theme().primary } else { theme().muted_foreground.opacity(0.35) })
        .bg(move || if over.get() { theme().primary.opacity(0.07) } else { theme().secondary })
        .child(view().w(px(44.0)).h(px(44.0)).rounded_full().bg(theme().primary.opacity(0.14)).items_center().justify_center()
            .child(crate::icon::icon("arrow-up", 20.0).text_color(theme().primary)))
        .child(text("Drop bank, card or crypto exports here").text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD))
        .child(view().max_w(px(520.0)).child(
            text(format!("{hint} Each file is read here first; only what the server doesn't have is sent."))
                .text_size(px(ts::CAPTION)).text_color(theme().muted_foreground).text_center()))
        .child(view().flex_row().flex_wrap().items_center().justify_center().gap(px(sp::M))
            .child(ui::button("Choose files…", Some("folder"), Btn::Primary, move || up.choose(hooks2.clone())))
            .child(ui::caption("or drop them anywhere in the window")))
        .child(ui::button("Which banks are supported?", None, Btn::Ghost, move || (hooks.supported)()))
        .child(view().max_w(px(520.0)).child(ui::caption(if store::demo() { "Demo: files are read here, nothing is sent".to_owned() } else { format!("Uploads to {server}") }).opacity(0.8)))
}

/// *Paste a message*: the SMS text instead of an SMS Backup XML.
fn paste_card(up: Up, hooks: Hooks) -> View {
    let add = {
        let hooks = hooks.clone();
        move || up.add_pasted(hooks.clone())
    };
    ui::card()
        .gap(px(sp::M))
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
                    .on_change(move |v: &str| up.paste_date.set(v.to_owned()))
                    .on_submit({ let add = add.clone(); move |_: &str| add() })))
            .child(ui::button("Add", Some("arrow-up"), Btn::Primary, add)))
}

/// The status chip at the end of a row.
fn status(row: &FileRow, up: Up) -> View {
    let label = row.stage.label();
    match &row.stage {
        Stage::Queued => ui::tag(label),
        Stage::Parsing | Stage::Uploading(_) if crate::theme::terminal() => ui::chip(label, theme().primary),
        Stage::Parsing | Stage::Uploading(_) => {
            let color = theme().primary;
            view().flex_row().flex_shrink_0().items_center().gap(px(5.0)).h(px(18.0)).px(px(6.0)).rounded(ui::r(5.0)).bg(color.opacity(0.12))
                .child(text(move || SPINNER[up.spin.get() % SPINNER.len()]).text_size(px(11.0)).text_color(color).w(px(10.0)))
                .child(text(label).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).text_color(color).number_of_lines(1u32))
        }
        Stage::Parsed(_) => ui::chip(label, theme().primary),
        Stage::Done(_, Sent::Saved(_)) => ui::chip(label, ui::money_in()),
        Stage::Done(_, Sent::SameContent | Sent::AlreadyOnServer) => ui::tag(label),
        Stage::Unsupported(_) | Stage::Unmatched(_) => ui::chip(label, ui::tok("warning")),
        Stage::Error(_) | Stage::Done(_, Sent::Failed(_)) => ui::chip(label, ui::money_out()),
    }
}

/// What the file is (line 1) and what happened to it (line 2, colored).
fn lines(row: &FileRow, held: bool) -> (String, Option<(String, AdaptiveColor)>) {
    let muted = theme().muted_foreground;
    let what = match row.stage.preview() {
        // a list of names books nothing: say what it does
        Some(Preview { label, names: Some((matched, _)), .. }) => anser_core::sources::told(label, *matched),
        Some(p) => {
            let mut parts = vec![p.label.clone(), p.kind.to_string(), plural(p.rows, "row")];
            parts.extend(model::range_label(&p.range));
            parts.join(" · ")
        }
        None => model::size(row.bytes),
    };
    let result = match &row.stage {
        Stage::Queued => Some(("waiting for a free core".into(), muted)),
        Stage::Parsing => Some(("reading and checking against the local replica…".into(), muted)),
        Stage::Parsed(Preview { names: Some((_, waiting)), .. }) | Stage::Uploading(Preview { names: Some((_, waiting)), .. })
            if *waiting > 0 && !held => Some((anser_core::sources::waiting_line(*waiting), muted)),
        Stage::Parsed(p) if p.names.is_none() && p.new == 0 => Some(("nothing new: every row is already known".into(), muted)),
        Stage::Parsed(_) if held => Some(("held for you: press Upload to send it, or Skip".into(), muted)),
        Stage::Parsed(_) => Some(("waiting to upload".into(), muted)),
        Stage::Uploading(_) => Some(("sending to the server…".into(), muted)),
        Stage::Unsupported(why) => Some((why.clone(), ui::tok("warning"))),
        Stage::Unmatched(why) => Some((format!("{why}. Once mapped and saved, it reads like any other."), ui::tok("warning"))),
        Stage::Error(e) => Some((e.clone(), ui::money_out())),
        Stage::Done(_, Sent::Saved(name)) if *name == anser_core::upload::upload_name(&row.name) => {
            Some(("saved on the server; the sync brings its rows here".into(), ui::money_in()))
        }
        Stage::Done(_, Sent::Saved(name)) => Some((format!("saved on the server as {name}"), ui::money_in())),
        Stage::Done(_, Sent::SameContent) => Some(("the server had this exact file already".into(), muted)),
        Stage::Done(_, Sent::AlreadyOnServer) => Some(("the server has ingested this content: not sent".into(), muted)),
        Stage::Done(_, Sent::Failed(e)) => Some((e.clone(), ui::money_out())),
    };
    (what, result)
}

fn file_row(row: &FileRow, up: Up, hooks: Hooks, last: bool) -> View {
    let id = row.id;
    let retry = !store::demo() && matches!(row.stage, Stage::Error(_) | Stage::Done(_, Sent::Failed(_)));
    let held = up.is_held(id);
    let removable = !row.stage.busy();
    let unmatched = matches!(row.stage, Stage::Unmatched(_));
    let mark = match row.stage.preview() {
        Some(p) => logo::tile(logo::for_source(&p.source), 30.0),
        None => view().w(px(30.0)).h(px(30.0)).flex_shrink_0().rounded(ui::r(8.0)).bg(theme().muted).items_center().justify_center()
            .child(crate::icon::icon("scroll-text", 16.0).text_color(theme().muted_foreground)),
    };
    let (what, result) = lines(row, held);
    let counts = row.stage.preview().map(|p| {
        view().flex_row().items_center().gap(px(6.0))
            .when(p.rows == 0, |d| d.child(ui::tag("no rows")))
            .when(p.names.is_none() && p.new > 0, |d| d.child(ui::chip(format!("{} new", fmt::count(p.new as f64)), ui::money_in())))
            .when(p.names.is_none() && p.known() > 0, |d| d.child(ui::tag(format!("{} known", fmt::count(p.known() as f64)))))
    });
    let mut r = view()
        .flex_row()
        .items_start()
        .gap(px(sp::M))
        .py(px(10.0))
        .child(mark)
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(row.name.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(what).tabular_nums())
            .when_some(result, |d, (t, c)| d.child(text(t).text_size(px(ts::CAPTION)).text_color(c))))
        .child(view().flex_row().flex_shrink_0().items_center().gap(px(6.0))
            .children(counts)
            .when(unmatched, |d| d.child(ui::button("Map columns…", None, Btn::Primary, move || up.open_map(id))))
            .when(held, |d| d.child(ui::button("Skip", None, Btn::Ghost, move || up.rows.update(|r| r.0.remove(id)))))
            .when(retry, |d| d.child(ui::button("Try again", Some("rotate-cw"), Btn::Outline, move || up.retry(id, hooks.clone()))))
            .child(status(row, up))
            .when(removable, |d| d.child(
                view().w(px(24.0)).h(px(24.0)).rounded(ui::r(6.0)).items_center().justify_center().cursor(Cursor::Pointer)
                    .hover(|s| s.bg(theme().accent))
                    .on_press(move |_: &PressEvent| up.rows.update(|r| r.0.remove(id)))
                    .child(crate::icon::icon("x", 14.0).text_color(theme().muted_foreground)))));
    if !last {
        r = r.border_b_1().border_color(theme().border);
    }
    r
}

fn files_card(up: Up, hooks: Hooks) -> View {
    let (s, rows) = up.rows.with(|r| (r.0.summary(), r.0.rows.clone()));
    let mut bits = vec![plural(s.files, "file")];
    if s.rows > 0 {
        bits.push(plural(s.rows, "row"));
        bits.push(format!("{} new", fmt::count(s.new as f64)));
    }
    if s.uploaded > 0 {
        bits.push(format!("{} uploaded", s.uploaded));
    }
    if s.failed > 0 {
        bits.push(format!("{} not taken", s.failed));
    }
    let n = rows.len();
    ui::card()
        .gap(px(0.0))
        .child(view().flex_row().flex_wrap().items_center().justify_between().gap(px(sp::M)).pb(px(4.0))
            .child(view().flex_row().items_center().gap(px(8.0)).min_w(px(0.0))
                .when(s.busy > 0, |d| d.child(ui::dot(theme().primary, 7.0)))
                .child(ui::title("This session"))
                .child(ui::caption(bits.join(" · ")).tabular_nums()))
            .children(up.held_ready().into_iter().map(|(flow, n)| {
                ui::button(&format!("Upload {}", plural(n, "file")), Some("arrow-up"), Btn::Primary, move || up.release(flow.clone()))
            }))
            .when(s.busy < s.files, |d| d.child(ui::button("Clear finished", None, Btn::Ghost, move || up.rows.update(|r| r.0.clear_finished())))))
        .children(rows.iter().enumerate().map(|(i, r)| file_row(r, up, hooks.clone(), i + 1 == n)))
}

fn history_card(history: &[Ingested]) -> View {
    if history.is_empty() {
        return ui::card().p(px(28.0)).items_center().gap(px(8.0))
            .child(crate::icon::icon("inbox", 22.0).text_color(theme().muted_foreground))
            .child(ui::title("Nothing ingested yet"))
            .child(ui::caption_wrap("Files the server has ingested show up here after a sync."));
    }
    let n = history.len();
    ui::card().gap(px(0.0)).py(px(6.0)).children(history.iter().enumerate().map(|(i, f)| {
        let added = match f.added {
            Some(0) => "nothing new".to_string(),
            Some(a) => format!("{} new", fmt::count(a as f64)),
            None => "—".into(),
        };
        let label = anser_engine::sources::spec(&f.source).map(|s| s.label.to_string()).unwrap_or_else(|| f.source.clone());
        view().flex_row().items_center().gap(px(sp::M)).py(px(8.0))
            .when(i + 1 < n, |d| d.border_b_1().border_color(theme().border))
            .child(logo::tile(logo::for_source(&f.source), 24.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(f.name.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(format!("{label} · {} · {added}", plural(f.rows as usize, "row"))).tabular_nums()))
            .child(ui::caption(if f.at_ms > 0 { crate::ago(f.at_ms) } else { "—".into() }).flex_shrink(0.0))
    }))
}

/// The overlay shown over any page while files are dragged over the window.
pub fn drag_overlay(over: Signal<bool>) -> View {
    view().absolute().top(px(0.0)).left(px(0.0)).right(px(0.0)).bottom(px(0.0))
        .pointer_events(PointerEvents::None)
        .child(dynamic(move || {
            if !over.get() {
                return vec![];
            }
            vec![view().absolute().top(px(8.0)).left(px(8.0)).right(px(8.0)).bottom(px(8.0)).rounded(ui::r(12.0)).border_2().border_dashed()
                .border_color(theme().primary).bg(theme().primary.opacity(0.08)).items_center().justify_center().gap(px(10.0))
                .child(crate::icon::icon("arrow-up", 28.0).text_color(theme().primary))
                .child(text("Drop to upload").text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme().primary))
                .child(ui::caption("Each file is read here first; only what the server doesn't have is sent."))
                .into_element()]
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_needs_a_confirmation_and_a_date() {
        assert!(paste_file("hello", "2026-09-14").unwrap_err().contains("No HSBC FlexInvest"));
        let sms = "Dear Customer, 12.345 UNITS U50004 SUBSCRIBED AT HKD 20.1234 PER UNIT. P123456";
        assert!(paste_file(sms, "yesterday").unwrap_err().contains("date"));
        let path = paste_file(sms, " 2026-09-14 ").unwrap();
        let xml = std::fs::read_to_string(&path).unwrap();
        assert!(xml.contains("P123456"));
        let _ = std::fs::remove_file(path);
    }
}
