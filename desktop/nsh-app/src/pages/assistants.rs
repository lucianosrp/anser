//! Settings › Assistants: switch MCP on, make and revoke keys, and the
//! ready-to-paste setup for each client. Assistants such as Claude or Codex
//! read the finances through the server's /mcp (read-only, tailnet only).
//! The logic (requests, snippets, the Test call) is `finance_core::mcp_setup`.
//!
//! * The switch and the key list come from GET /api/mcp; the switch updates
//!   at once and reverts, with a note, if the server says no.
//! * A new key's secret is shown once, in a panel with the snippets for the
//!   chosen client. It lives only in [`Fresh`] (memory): Done, leaving the
//!   tab or leaving Settings drops it. Nothing writes it anywhere.
//! * No server (the demo) or an unreachable one: local mode, the command
//!   that adds `anser mcp`, a stdio server over this device's copy.
//!
//! Changed from the GPUI page: the list is asked for again whenever the tab is
//! opened by one rule (`forget` clears `loaded`) instead of a `refresh` hook
//! per tab; the "Copied" state is one signal, not one field per panel; the
//! web build's branches are gone (this app has none); and the dev aid is
//! one variable, `FINANCE_DESKTOP_MCP=stub` (made-up keys, no server, a
//! fake key on Create), kept only so the tab can be looked at in `--demo`.

use finance_core::mcp_setup::{self as mcp, AssistantClient, McpKey, McpStatus};
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

/// The key shown in the one-time panel.
#[derive(Clone, PartialEq)]
struct Fresh {
    /// the client whose setup is shown (the panel's own picker)
    client: AssistantClient,
    name: String,
    token: String,
    /// the endpoint, as it was when the key was made
    url: String,
}

#[derive(Clone, PartialEq)]
enum Test {
    Idle,
    Running,
    Done(Result<String, String>),
}

/// The tab's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Mcp {
    /// None until the first answer
    status: Signal<Option<Result<McpStatus, String>>>,
    loaded: Signal<bool>,
    /// (ok, text) of the last switch / create / revoke
    note: Signal<Option<(bool, String)>>,
    confirm_revoke: Signal<Option<i64>>,
    client: Signal<AssistantClient>,
    name: Signal<String>,
    /// the name was typed by hand: a client change leaves it alone
    name_edited: Signal<bool>,
    creating: Signal<bool>,
    fresh: Signal<Option<Fresh>>,
    test: Signal<Test>,
    /// which Copy button was pressed last
    copied: Signal<Option<&'static str>>,
}

fn stub() -> bool {
    std::env::var("FINANCE_DESKTOP_MCP").is_ok_and(|v| v.starts_with("stub"))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn key_name(c: AssistantClient) -> String {
    mcp::default_key_name(c, &finance_core::auth::default_device_name(), &today())
}

fn stub_status() -> McpStatus {
    let (now, day) = (now_ms(), 86_400_000);
    McpStatus {
        enabled: true,
        path: "/mcp".into(),
        keys: vec![
            McpKey { id: 1, name: "Claude Code on laptop".into(), created: now - 12 * day, last_used: Some(now - 2 * day) },
            McpKey { id: 2, name: "Codex on workstation".into(), created: now - 5 * day, last_used: Some(now - 3_600_000 * 3) },
            McpKey { id: 3, name: "Cursor 2026-09-30".into(), created: now - day, last_used: None },
        ],
    }
}

impl Mcp {
    pub fn new() -> Self {
        let client = AssistantClient::default();
        Mcp {
            status: signal(None),
            loaded: signal(false),
            note: signal(None),
            confirm_revoke: signal(None),
            client: signal(client),
            name: signal(key_name(client)),
            name_edited: signal(false),
            creating: signal(false),
            fresh: signal(None),
            test: signal(Test::Idle),
            copied: signal(None),
        }
    }

    /// The tab or the page was left: the secret goes, and the next visit asks
    /// the server again.
    pub fn forget(self) {
        self.fresh.set(None);
        self.test.set(Test::Idle);
        self.confirm_revoke.set(None);
        self.copied.set(None);
        self.loaded.set(false);
    }

    /// Done: only the secret goes.
    fn forget_secret(self) {
        self.fresh.set(None);
        self.test.set(Test::Idle);
        self.copied.set(None);
    }

    fn refresh(self) {
        self.loaded.set(true);
        if stub() {
            if self.status.get_untracked().is_none() {
                self.status.set(Some(Ok(stub_status())));
            }
            return;
        }
        ui::task(async move { self.status.set(Some(mcp::status().await)) });
    }

    fn set_enabled(self, on: bool) {
        let Some(Ok(mut s)) = self.status.get_untracked() else { return };
        s.enabled = on;
        self.status.set(Some(Ok(s)));
        self.note.set(None);
        if !on {
            self.fresh.set(None);
        }
        if stub() {
            return;
        }
        ui::task(async move {
            if let Err(e) = mcp::set_enabled(on).await {
                if let Some(Ok(mut s)) = self.status.get_untracked() {
                    s.enabled = !on;
                    self.status.set(Some(Ok(s)));
                }
                self.note.set(Some((false, format!("Couldn't switch it {}: {e}", if on { "on" } else { "off" }))));
            }
        });
    }

    fn pick_client(self, c: AssistantClient) {
        self.client.set(c);
        if !self.name_edited.get_untracked() && self.fresh.get_untracked().is_none() {
            self.name.set(key_name(c));
        }
    }

    fn create(self) {
        if self.creating.get_untracked() {
            return;
        }
        let name = self.name.get_untracked().trim().to_string();
        if name.is_empty() || name.chars().count() > 60 {
            self.note.set(Some((false, "Name the key, 1 to 60 characters.".into())));
            return;
        }
        let client = self.client.get_untracked();
        self.note.set(None);
        self.test.set(Test::Idle);
        self.copied.set(None);
        if stub() {
            self.fresh.set(Some(Fresh { client, name, token: "fin_mcp_3f9a1c7d52e84b06a1d9c0e7b25f8a34".into(),
                url: mcp::endpoint("https://finance.example.ts.net:8787") }));
            return;
        }
        let url = mcp::endpoint(&finance_core::cache::server_url());
        self.creating.set(true);
        ui::task(async move {
            let r = mcp::create_key(&name).await;
            let st = if r.is_ok() { mcp::status().await.ok() } else { None };
            self.creating.set(false);
            match r {
                Ok(k) => self.fresh.set(Some(Fresh { client, name: k.name, token: k.token, url })),
                Err(e) => self.note.set(Some((false, format!("Couldn't make the key: {e}")))),
            }
            if let Some(st) = st {
                self.status.set(Some(Ok(st)));
            }
        });
    }

    fn revoke(self, id: i64) {
        self.confirm_revoke.set(None);
        self.note.set(None);
        if stub() {
            if let Some(Ok(mut s)) = self.status.get_untracked() {
                s.keys.retain(|k| k.id != id);
                self.status.set(Some(Ok(s)));
            }
            return;
        }
        ui::task(async move {
            let r = mcp::revoke_key(id).await;
            let st = mcp::status().await.ok();
            if let Err(e) = r {
                self.note.set(Some((false, format!("Couldn't revoke it: {e}"))));
            }
            if let Some(st) = st {
                self.status.set(Some(Ok(st)));
            }
        });
    }

    fn copy(self, which: &'static str, text: String) {
        let _ = set_clipboard_text(text);
        self.copied.set(Some(which));
    }

    /// initialize + tools/list with the new key (off the UI thread).
    fn run_test(self) {
        let Some(f) = self.fresh.get_untracked() else { return };
        if stub() {
            self.test.set(Test::Done(Ok("Connected, 8 tools, 42 ms".into())));
            return;
        }
        if self.test.get_untracked() == Test::Running {
            return;
        }
        self.test.set(Test::Running);
        ui::task(async move {
            let r = blocking(move || mcp::test_connection(&f.url, &f.token)).await;
            self.test.set(Test::Done(r.unwrap_or_else(|e| Err(format!("{e:?}")))));
        });
    }
}

impl Default for Mcp {
    fn default() -> Self {
        Self::new()
    }
}

fn code_block(text: String) -> View {
    view().w_full().p(px(sp::M)).rounded(ui::r(6.0)).border_1().border_color(theme().border).bg(theme().muted)
        .child(text_of(text))
}

fn text_of(s: String) -> Text {
    text(s).text_size(px(ts::CAPTION)).font_family("monospace")
}

fn note(n: Option<(bool, String)>) -> Option<View> {
    n.map(|(ok, s)| view().child(ui::caption_wrap(s).text_color(if ok { theme().muted_foreground } else { ui::money_out() })))
}

fn copy_btn(m: Mcp, id: &'static str, label: &'static str, payload: String) -> View {
    let done = m.copied.get() == Some(id);
    ui::button(if done { "Copied" } else { label }, Some(if done { "check" } else { "copy" }), Btn::Outline, move || m.copy(id, payload.clone()))
}

fn choices(current: AssistantClient, press: impl Fn(AssistantClient) + Clone + 'static) -> View {
    view().flex_row().flex_wrap().gap(px(8.0)).children(AssistantClient::ALL.into_iter().map(move |c| {
        let press = press.clone();
        ui::button(c.label(), (current == c).then_some("check"), if current == c { Btn::Outline } else { Btn::Ghost }, move || press(c))
    }))
}

/// A switch with its label: `[on ]` / `[off]` under the terminal look.
fn switch(on: bool, label: &str, press: impl Fn() + 'static) -> View {
    let mark = if crate::theme::terminal() {
        text(if on { "[on ]" } else { "[off]" }).text_size(px(ts::BODY)).text_color(if on { theme().primary } else { theme().muted_foreground }).into_element()
    } else {
        let mut track = view().flex_row().items_center().w(px(34.0)).h(px(20.0)).px(px(2.0)).rounded_full()
            .bg(if on { theme().primary } else { theme().muted_foreground.opacity(0.4) });
        if on {
            track = track.justify_end();
        }
        track.child(view().w(px(16.0)).h(px(16.0)).rounded_full().bg(theme().background)).into_element()
    };
    view().flex_row().items_center().gap(px(10.0)).pt(px(4.0)).cursor(Cursor::Pointer).on_press(move |_: &PressEvent| press())
        .child(mark)
        .child(text(label.to_owned()).text_size(px(ts::BODY)))
}

/// Two columns that wrap: `left`, then `right`.
fn page(left: View, right: Option<View>) -> View {
    let col = || view().flex_1().min_w(crate::shell::fit(360.)).gap(px(sp::M));
    view().flex_row().flex_wrap().items_start().gap(px(sp::L)).max_w(px(1100.0))
        .child(col().child(left)).when_some(right, |d, r| d.child(col().child(r)))
}

const LEDE: &str = "Assistants such as Claude or Codex can read your finances through MCP: read-only (they cannot change anything or \
    move money), and only from devices on your tailnet. Each assistant gets its own key, which you can revoke any time.";

/// Local mode: the setup for `anser mcp`, which reads this device's copy.
/// The installed `anser` (scripts/install.sh) serves it, not this binary;
/// with no install there is no card.
fn local_card(m: Mcp) -> Option<View> {
    let bin = finance_core::doctor::DesktopPaths::user().bin;
    if !bin.exists() {
        return None;
    }
    let exe = bin.to_string_lossy().to_string();
    let (cmd, json) = (mcp::local_command(&exe), mcp::local_json(&exe));
    Some(view().gap(px(sp::M)).child(ui::section("Local mode", "this device's copy, no server")).child(ui::card().gap(px(8.0))
        .child(ui::caption_wrap("It reads this device's copy, as fresh as the last sync, and needs no key or network. \
            The assistant starts it itself. Claude Code:"))
        .child(code_block(cmd.clone()))
        .child(view().flex_row().child(copy_btn(m, "copy-local-cmd", "Copy command", cmd)))
        .child(ui::caption_wrap("Claude Desktop, Cursor and others (their MCP config file):"))
        .child(code_block(json.clone()))
        .child(view().flex_row().child(copy_btn(m, "copy-local-json", "Copy config block", json)))))
}

pub fn render(m: Mcp) -> View {
    let head = || view().gap(px(sp::M)).child(ui::section("AI assistants", "read-only, on your tailnet"));
    let intro = || ui::card().gap(px(8.0)).child(ui::caption_wrap(LEDE));

    // no server (the demo): nothing to switch on
    if crate::store::demo() && !stub() {
        return page(
            head().child(intro().child(ui::caption_wrap("The demo has no server. Sign in to your server to switch MCP on, or use local mode."))),
            local_card(m),
        );
    }
    if !m.loaded.get_untracked() {
        m.refresh();
    }
    let status = match m.status.get() {
        None => return page(head().child(intro()).child(ui::card().child(ui::caption("Loading…"))), None),
        Some(Err(e)) => {
            return page(head().child(intro()).child(ui::card().child(ui::caption_wrap(format!("Couldn't read the MCP settings: {e}")).text_color(ui::money_out()))), local_card(m));
        }
        Some(Ok(s)) => s,
    };

    let left = head().child(intro().child(switch(status.enabled, "Let assistants read my data", move || {
        let on = matches!(m.status.get_untracked(), Some(Ok(s)) if !s.enabled);
        m.set_enabled(on)
    })).when_some(note(m.note.get()), |d, n| d.child(n)));
    if !status.enabled {
        return page(left.child(ui::card().child(ui::caption_wrap("Off: the server answers /mcp with nothing, and every key is refused. Your keys are kept."))), None);
    }

    // ---- keys ----
    let now = now_ms();
    let confirming_id = m.confirm_revoke.get();
    let mut keys = ui::card().gap(px(4.0));
    if status.keys.is_empty() {
        keys = keys.child(ui::caption_wrap("No keys yet. Make one for each assistant."));
    }
    let n = status.keys.len();
    for (i, k) in status.keys.iter().enumerate() {
        let id = k.id;
        let confirming = confirming_id == Some(id);
        keys = keys.child(view().gap(px(4.0)).py(px(4.0))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
                    .child(text(k.name.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32))
                    .child(ui::caption(format!("made {} · used {}", mcp::relative(now, Some(k.created)), mcp::relative(now, k.last_used)))))
                .when(!confirming, |d| d.child(ui::button("Revoke", None, Btn::Ghost, move || m.confirm_revoke.set(Some(id))))))
            .when(confirming, |d| d.child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(ui::caption_wrap("Revoke it? The assistant using it loses access at once.").text_color(ui::tok("warning")))
                .child(ui::button("Revoke?", None, Btn::Primary, move || m.revoke(id)))
                .child(ui::button("Cancel", None, Btn::Ghost, move || m.confirm_revoke.set(None))))));
        if i + 1 < n {
            keys = keys.child(view().h(px(1.0)).bg(theme().border));
        }
    }
    let keys_part = view().gap(px(sp::M)).child(ui::section("Keys", "one per assistant")).child(keys);

    // ---- make a key ----
    let name_field = view().h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder("Key name")
            .value(move || m.name.get())
            .on_change(move |v: &str| {
                m.name.set(v.to_owned());
                m.name_edited.set(true);
            })
            .on_submit(move |_: &str| m.create()));
    let row = |label: &str, body: View| view().flex_row().flex_wrap().items_start().gap(px(12.0)).py(px(4.0))
        .child(ui::caption(label.to_owned()).w(px(100.0)).flex_shrink_0().pt(px(6.0)))
        .child(view().flex_1().min_w(px(200.0)).child(body));
    let creating = m.creating.get();
    let make = ui::card().gap(px(8.0))
        .child(row("Assistant", choices(m.client.get(), move |c| m.pick_client(c))))
        .child(row("Key name", name_field))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::button(if creating { "Creating…" } else { "Create key" }, Some("plus"), Btn::Outline, move || m.create()))
            .child(ui::caption("the key is shown once")));
    let right = view().gap(px(sp::M)).child(ui::section("New key", "the assistant sets the default name")).child(make);

    // ---- the one-time panel ----
    let panel = m.fresh.get().map(|f| {
        let c = f.client;
        let snip = mcp::snippet(c, &f.url, &f.token);
        let alt = mcp::alt_snippet(c, &f.url, &f.token);
        let prompt = mcp::agent_prompt(c, &f.url, &f.token);
        let test = match m.test.get() {
            Test::Idle => None,
            Test::Running => Some(ui::caption("testing…")),
            Test::Done(Ok(s)) => Some(ui::caption_wrap(s).text_color(ui::money_in())),
            Test::Done(Err(e)) => Some(ui::caption_wrap(e).text_color(ui::money_out())),
        };
        view().gap(px(sp::M)).child(ui::section("Your new key", &f.name)).child(ui::card().gap(px(8.0))
            .child(ui::caption_wrap("You won't see this key again. Copy it now; Done wipes it from this window.").text_color(ui::tok("warning")))
            .child(code_block(f.token.clone()))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(copy_btn(m, "copy-key", "Copy key", f.token.clone()))
                .child(ui::button(if m.test.get() == Test::Running { "Testing…" } else { "Test" }, Some("globe"), Btn::Outline, move || m.run_test()))
                .children(test))
            .child(view().h(px(1.0)).bg(theme().border))
            .child(choices(c, move |k| {
                m.fresh.update(|f| if let Some(f) = f { f.client = k });
                m.copied.set(None);
            }))
            .child(ui::caption_wrap(c.where_to()))
            .child(code_block(snip.clone()))
            .when_some(alt, |d, a| d
                .child(ui::caption_wrap("Or, in ~/.codex/config.toml:"))
                .child(code_block(a.clone()))
                .child(view().flex_row().child(copy_btn(m, "copy-alt", "Copy config block", a))))
            .child(view().flex_row().flex_wrap().gap(px(8.0))
                .child(copy_btn(m, "copy-snippet", "Copy setup", snip))
                .child(copy_btn(m, "copy-prompt", "Copy a prompt for the agent", prompt)))
            .child(ui::caption_wrap("The prompt tells an agent how to add this server itself: paste it into the assistant's chat. It contains the key."))
            .child(view().flex_row().child(ui::button("Done", None, Btn::Primary, move || m.forget_secret()))))
    });
    // the new key first: it is what the user just asked for
    page(left.when_some(panel, |d, p| d.child(p)).child(keys_part), Some(right))
}
