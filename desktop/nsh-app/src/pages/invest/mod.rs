//! Investments: everything invested in one page, the GPUI app's Broker and
//! Investments pages merged. An account picker (all, or one account) sits
//! over six tabs, and every tab reads the picked account:
//!
//! * **Overview**: all: the portfolio against the benchmarks, the accounts,
//!   the next milestones. One account: its value and result; the broker adds
//!   net deposits, the two return figures and the latest trades.
//! * **Holdings**: one table; a row opens the holding: its price with your
//!   buys, the regular-buying analysis, its risk and fees (`holdings`).
//! * **Contributions**, **Income & costs**, **Buying habits**,
//!   **Allocation**: see their modules.
//!
//! Every section opens with a one-line takeaway in plain words. Facts and
//! what-ifs, never advice. The numbers come from anser_core, computed
//! once per load ([`Model`], in the store).

mod allocation;
mod costs;
mod flows;
mod habits;
mod holdings;
mod model;
mod overview;

use std::collections::BTreeMap;
use std::rc::Rc;

use anser_core::portfolio::{Account, Holding};
use nsh_base::theme;
use nsh_core::prelude::*;

pub use model::{Config, Model, config_path, words};
pub use overview::Go;

use crate::store::Store;
use crate::ui::{self, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

/// The page's tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Overview,
    Holdings,
    Contributions,
    Income,
    Habits,
    Allocation,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Overview, Tab::Holdings, Tab::Contributions, Tab::Income, Tab::Habits, Tab::Allocation];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Holdings => "Holdings",
            Tab::Contributions => "Contributions",
            Tab::Income => "Income & costs",
            Tab::Habits => "Buying habits",
            Tab::Allocation => "Allocation",
        }
    }

    /// "holdings", "income" (and the GPUI app's older names).
    pub fn parse(s: &str) -> Option<Tab> {
        let s = s.trim().to_lowercase();
        Tab::ALL.into_iter().find(|t| t.label().to_lowercase() == s || t.label().to_lowercase().starts_with(&s))
            .or(match s.as_str() {
                "costs" => Some(Tab::Income),
                "jkb" | "habits" => Some(Tab::Habits),
                "exposure" | "mix" => Some(Tab::Allocation),
                _ => None,
            })
    }
}

/// Holdings sort.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    Name,
    #[default]
    Value,
    Gain,
    M1,
    Ytd,
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Inv {
    pub tab: Signal<Tab>,
    /// None: every account
    pub scope: Signal<Option<Account>>,
    /// the open holding ("IBKR:VWRA"), on Holdings
    pub holding: Signal<Option<String>>,
    /// the hero chart in % growth instead of money
    pub pct: Signal<bool>,
    /// holdings sort, descending
    pub sort: Signal<(Sort, bool)>,
    /// the assumed yearly return (milestones, simulations)
    pub return_pct: Signal<f64>,
    /// bank cash kept aside, in months of spending (buying habits)
    pub buffer: Signal<f64>,
    /// the target asset mix (class key -> weight) and the bank-cash switch
    pub mix_target: Signal<BTreeMap<String, f64>>,
    pub bank_cash: Signal<bool>,
    /// target weights inside the broker, and the contribution they split
    pub weights: Signal<BTreeMap<String, f64>>,
    pub contribution: Signal<Option<f64>>,
    /// BTC's buys: the current plan or every BTC buy
    pub btc_scope: Signal<anser_core::dca::Scope>,
    /// bumps on each save: the line about it draws again
    saves: Signal<u32>,
}

impl Inv {
    pub fn new() -> Self {
        let c = Config::load();
        // dev and screenshot aids: ANSER_DESKTOP_INV_TAB=holdings,
        // ANSER_DESKTOP_INV_SCOPE=ibkr, ANSER_DESKTOP_INV_HOLDING=IBKR:VWRA
        let env = |k: &str| std::env::var(k).ok();
        let tab = env("ANSER_DESKTOP_INV_TAB").and_then(|v| Tab::parse(&v)).unwrap_or_default();
        let scope = env("ANSER_DESKTOP_INV_SCOPE").and_then(|v| Account::ALL.into_iter().find(|a| a.label().eq_ignore_ascii_case(&v)));
        Inv {
            tab: signal(tab),
            scope: signal(scope),
            holding: signal(env("ANSER_DESKTOP_INV_HOLDING")),
            pct: signal(false),
            sort: signal((Sort::Value, true)),
            return_pct: signal(c.return_pct.unwrap_or(model::DEFAULT_RETURN_PCT)),
            buffer: signal(c.buffer_months.unwrap_or(model::DEFAULT_BUFFER_MONTHS)),
            btc_scope: signal(anser_core::dca::Scope::default()),
            mix_target: signal(c.mix.clone()),
            bank_cash: signal(c.include_bank_cash.unwrap_or(false)),
            weights: signal(c.weights.clone()),
            contribution: signal(c.contribution),
            saves: signal(0),
        }
    }

    /// Open the page on one account (the old Broker page's key lands here).
    pub fn show(self, a: Option<Account>) {
        self.scope.set(a);
        self.holding.set(None);
    }

    /// Open one holding on Holdings.
    pub fn open(self, key: &str) {
        self.tab.set(Tab::Holdings);
        self.holding.set(Some(key.to_string()));
    }

    /// A newly loaded copy: its settings. This computer's invest.toml is
    /// first sent to a server that has none yet.
    pub fn load(self, bundle: &anser_core::Bundle) {
        model::migrate(bundle);
        self.apply(&Config::load());
    }

    fn apply(self, c: &Config) {
        self.return_pct.set(c.return_pct.unwrap_or(model::DEFAULT_RETURN_PCT));
        self.buffer.set(c.buffer_months.unwrap_or(model::DEFAULT_BUFFER_MONTHS));
        self.mix_target.set(c.mix.clone());
        self.bank_cash.set(c.include_bank_cash.unwrap_or(false));
        self.weights.set(c.weights.clone());
        self.contribution.set(c.contribution);
    }

    /// Change the settings (and the signals they feed).
    pub fn edit(self, f: impl FnOnce(&mut Config)) {
        let mut c = Config::load();
        f(&mut c);
        c.save();
        self.apply(&c);
        self.saves.update(|n| *n += 1);
    }

    pub fn set_buffer(self, months: f64) {
        let v = months.clamp(0., 36.);
        self.buffer.set(v);
        let mut c = Config::load();
        c.buffer_months = Some(v);
        c.save();
        self.saves.update(|n| *n += 1);
    }

    pub fn set_return(self, r: f64) {
        let r = r.clamp(0., 15.);
        self.return_pct.set(r);
        let mut c = Config::load();
        c.return_pct = Some(r);
        c.save();
        self.saves.update(|n| *n += 1);
    }
}

impl Default for Inv {
    fn default() -> Self {
        Self::new()
    }
}

pub fn render(s: &Rc<Store>, inv: Inv, go: overview::Go) -> Vec<AnyElement> {
    let st = s.clone();
    vec![dynamic(move || {
        let (tab, scope) = (inv.tab.get(), inv.scope.get());
        let m = &st.invest;
        if m.p.holdings.is_empty() && m.p.accounts.is_empty() {
            return view().child(ui::card().gap(px(4.0)).child(ui::title("Nothing invested yet"))
                .child(ui::caption_wrap("The page fills once the server has a fund, broker or crypto source: sync first.")));
        }
        // an account the user no longer has falls back to all
        let scope = scope.filter(|a| m.has(*a));
        let body: Vec<AnyElement> = match tab {
            Tab::Overview => overview::render(&st, m, scope, inv, go.clone()),
            Tab::Holdings => holdings::render(&st, m, scope, inv),
            Tab::Contributions => flows::render(m, scope),
            Tab::Income => costs::render(&st, m, scope, inv),
            Tab::Habits => habits::render(&st, m, scope, inv),
            Tab::Allocation => allocation::render(&st, m, scope, inv),
        };
        view().gap(px(sp::SECTION))
            .child(view().flex_row().flex_wrap().items_center().gap(px(12.0))
                .child(scope_picker(m, scope, inv))
                .child(view().flex_1())
                .child(ui::segmented(&Tab::ALL.map(|t| (t.label(), t)), tab, move |t| inv.tab.set(t))))
            .child(dynamic(move || {
                let _ = inv.saves.get();
                vec![crate::saving::line("invest", Some(String::new()), None)]
            }))
            .children(body)
    }).into_element()]
}

/// All, or one account: the picker over every tab.
fn scope_picker(m: &Model, scope: Option<Account>, inv: Inv) -> View {
    let mut opts: Vec<(&str, Option<Account>)> = vec![("All", None)];
    opts.extend(m.accounts().into_iter().map(|a| (account_name(a), Some(a))));
    ui::segmented(&opts, scope, move |a| inv.show(a))
}

/// The picker's and the headings' name for an account.
pub fn account_name(a: Account) -> &'static str {
    match a {
        Account::Ibkr => "Broker",
        a => a.label(),
    }
}

// ------------------------------------------------------------ shared bits

/// A section: its title, caption, ⓘ, then the takeaway line.
pub fn head(title: &str, caption: &str, explain: &str, line: impl Into<SharedString>) -> View {
    view().gap(px(6.0))
        .child(ui::section_info(title, caption, explain))
        .child(takeaway(line))
}

/// The one-line takeaway under a section's title.
pub fn takeaway(line: impl Into<SharedString>) -> Text {
    text(line.into()).text_size(px(ts::BODY)).line_height(px(20.0)).text_color(theme().foreground.opacity(0.85))
}

/// A small print note under a card.
pub fn note(s: impl Into<SharedString>) -> Text {
    ui::caption_wrap(s.into())
}

/// The account's color token, the same everywhere on the page.
pub fn account_token(a: Account) -> &'static str {
    match a {
        Account::FlexInvest => "chart-1",
        Account::Ibkr => "chart-2",
        Account::Crypto => "chart-3",
        Account::Revolut => "chart-4",
    }
}

/// "+2.3%" or "—"
pub fn pct_opt(v: Option<f64>) -> String {
    v.map(pct).unwrap_or("—".into())
}

pub fn pct(v: f64) -> String {
    format!("{v:+.1}%")
}

pub fn tone_opt(v: Option<f64>) -> AdaptiveColor {
    v.map(ui::signed_color).unwrap_or(theme().muted_foreground)
}

/// The holding's key in the open-holding signal.
pub fn key(h: &Holding) -> String {
    format!("{}:{}", h.account.map(|a| a.label()).unwrap_or("-"), h.symbol)
}

/// A short name: the ticker for broker and coin holdings.
pub fn short(h: &Holding) -> String {
    match h.account {
        Some(Account::Ibkr) | Some(Account::Crypto) => h.symbol.clone(),
        _ => h.name.clone(),
    }
}

/// The holding's mark: its own logo, its issuer's, or its class glyph (the
/// Revolut pot, whose contents aren't in the data, gets Revolut's).
pub fn mark(m: &Model, h: &Holding, size: f32) -> View {
    logo::tile(match h.account {
        Some(Account::FlexInvest) => logo::for_source("hsbc"),
        Some(Account::Revolut) => logo::for_source("revolut"),
        _ => logo::for_class(&h.symbol, &m.class_of(h)),
    }, size)
}

/// "IBKR · Vanguard · Equity ETF"
pub fn subtitle(m: &Model, h: &Holding) -> String {
    let c = m.class_of(h);
    let mut parts: Vec<String> = h.account.map(|a| a.label().to_string()).into_iter().collect();
    if let Some(i) = c.issuer.filter(|_| h.account != Some(Account::FlexInvest)) {
        parts.push(i.label().into());
    }
    if c.class != anser_core::exposure::class::AssetClass::Unclassified {
        parts.push(c.describe());
    }
    parts.join(" · ")
}

/// The holdings of the picked account (all when none).
pub fn holdings_in(m: &Model, scope: Option<Account>) -> Vec<&Holding> {
    m.p.holdings.iter().filter(|h| scope.is_none() || h.account == scope).collect()
}

/// "in 7 months (May 27)", "now"
pub fn months_from_now(m: usize, today: &str) -> String {
    if m == 0 {
        return "now".into();
    }
    let when = fmt::month_label(&anser_core::jkb::ym(anser_core::dca::month_index(today) + m as i64));
    let span = if m == 1 { "1 month".to_string() } else if m < 24 { format!("{m} months") } else { format!("{:.1} years", m as f64 / 12.) };
    format!("in {span} ({when})")
}

/// A table cell: its text, and a color (the ink when none).
pub type Cell = (String, Option<AdaptiveColor>);

pub fn cell(s: impl Into<String>) -> Cell {
    (s.into(), None)
}

pub fn toned(s: impl Into<String>, c: AdaptiveColor) -> Cell {
    (s.into(), Some(c))
}

/// A plain table: `cols` are (label, width), width 0 for the one that
/// takes the rest (left aligned; the others are figures, right aligned).
pub fn table(cols: &[(&str, f32)], rows: Vec<Vec<Cell>>) -> View {
    table_with(cols, rows, None)
}

/// [`table`] whose rows open something: `on(i)` for row i.
pub fn table_with(cols: &[(&str, f32)], rows: Vec<Vec<Cell>>, on: Option<Rc<dyn Fn(usize)>>) -> View {
    if crate::shell::compact() && !fits_phone(cols) {
        return stacked(cols, rows, on);
    }
    let col = |w: f32, t: Text| if w > 0. {
        view().w(px(w)).flex_shrink(1.0).min_w(px(w * 0.75)).items_end().child(t.text_right())
    } else {
        view().flex_1().min_w(px(110.0)).child(t)
    };
    let header = view().flex_row().gap(px(10.0)).pb(px(6.0)).border_b_1().border_color(theme().border)
        .children(cols.iter().map(|(l, w)| col(*w, text(l.to_uppercase()).text_size(px(11.0)).font_weight(FontWeight::MEDIUM)
            .text_color(theme().muted_foreground).number_of_lines(1u32))));
    view().child(header).children(rows.into_iter().enumerate().map(|(i, r)| {
        let on = on.clone();
        view().flex_row().gap(px(10.0)).py(px(6.0)).items_center()
            .when(i > 0, |v| v.border_t_1().border_color(theme().border.opacity(0.6)))
            .when_some(on, |v, f| v.cursor(Cursor::Pointer).rounded(ui::r(4.0)).hover(|s| s.bg(theme().muted.opacity(0.5)))
                .on_press(move |_: &PressEvent| f(i)))
            .children(r.into_iter().zip(cols).map(|((s, c), (_, w))| col(*w, text(s).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32)
                .text_color(c.unwrap_or(theme().foreground)))))
    }))
}

/// Room for a table inside a card on the narrowest common phone.
const PHONE_ROOM: f32 = 330.0;

/// Do these columns fit a phone, none narrower than it wants? (The one of
/// width 0 takes at least 110, and 10 goes between columns.)
fn fits_phone(cols: &[(&str, f32)]) -> bool {
    let wanted: f32 = cols.iter().map(|(_, w)| if *w > 0. { *w } else { 110. }).sum();
    wanted + 10. * cols.len().saturating_sub(1) as f32 <= PHONE_ROOM
}

/// A table too wide for the phone: each row is its first cell as a title,
/// then the figures under their labels, three a line (four when that is all
/// of them, two if one is long).
fn stacked(cols: &[(&str, f32)], rows: Vec<Vec<Cell>>, on: Option<Rc<dyn Fn(usize)>>) -> View {
    let labels: Vec<String> = cols.iter().map(|c| c.0.to_string()).collect();
    let long = rows.iter().any(|r| r.iter().skip(1).any(|c| c.0.chars().count() > 14));
    let share = if long { 0.5 } else if cols.len() == 5 { 0.25 } else { 1. / 3. };
    view().children(rows.into_iter().enumerate().map(|(i, r)| {
        let on = on.clone();
        let mut cells = r.into_iter();
        let title = cells.next().map(|c| c.0).unwrap_or_default();
        view().py(px(8.0)).gap(px(4.0))
            .when(i > 0, |v| v.border_t_1().border_color(theme().border.opacity(0.6)))
            .when_some(on, |v, f| v.cursor(Cursor::Pointer).rounded(ui::r(4.0)).hover(|s| s.bg(theme().muted.opacity(0.5)))
                .on_press(move |_: &PressEvent| f(i)))
            .child(text(title).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM))
            .child(view().flex_row().flex_wrap().gap_y(px(4.0)).children(cells.zip(labels.iter().skip(1)).map(|((s, c), l)| {
                view().w(relative(share)).pr(px(6.0))
                    .child(ui::caption(l.clone()).number_of_lines(1u32))
                    .child(text(s).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32).text_color(c.unwrap_or(theme().foreground)))
            })))
    }))
}

/// "− 6% +": a small stepper for a setting.
pub fn stepper(value: impl Fn() -> String + 'static, minus: impl Fn() + 'static, plus: impl Fn() + 'static) -> View {
    let btn = |label: &'static str, f: Box<dyn Fn()>| view().w(px(24.0)).h(px(22.0)).rounded(ui::r(5.0)).items_center().justify_center()
        .cursor(Cursor::Pointer).hover(|s| s.bg(theme().muted)).on_press(move |_: &PressEvent| f())
        .child(text(label).text_size(px(ts::BODY)).text_color(theme().muted_foreground));
    view().flex_row().items_center().gap(px(2.0)).p(px(2.0)).rounded(ui::r(7.0)).border_1().border_color(theme().border)
        .child(btn("−", Box::new(minus)))
        .child(text(move || -> SharedString { value().into() }).min_w(px(48.0)).text_center().text_size(px(ts::CAPTION)).tabular_nums())
        .child(btn("+", Box::new(plus)))
}

/// The assumed-return stepper (milestones, buying habits).
pub fn return_stepper(inv: Inv) -> View {
    view().flex_row().items_center().gap(px(6.0))
        .child(ui::caption("assumed return"))
        .child(stepper(move || format!("{:.0}%/yr", inv.return_pct.get()),
            move || inv.set_return(inv.return_pct.get_untracked() - 1.),
            move || inv.set_return(inv.return_pct.get_untracked() + 1.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_from_words() {
        for t in Tab::ALL {
            assert_eq!(Tab::parse(t.label()), Some(t));
        }
        assert_eq!(Tab::parse("holdings"), Some(Tab::Holdings));
        assert_eq!(Tab::parse("Exposure"), Some(Tab::Allocation));
        assert_eq!(Tab::parse("jkb"), Some(Tab::Habits));
        assert_eq!(Tab::parse("nope"), None);
    }

    #[test]
    fn narrow_tables_stay_tables_on_a_phone() {
        assert!(fits_phone(&[("Holding", 0.), ("Value", 90.), ("Weight", 64.)]));
        assert!(!fits_phone(&[("Holding", 0.), ("Vol 1y", 56.), ("Since buy", 72.), ("Worst", 64.), ("vs high", 60.)]));
    }

    #[test]
    fn month_phrases() {
        assert_eq!(months_from_now(0, "2026-10-03"), "now");
        assert_eq!(months_from_now(3, "2026-10-03"), "in 3 months (Jan 27)");
        assert_eq!(months_from_now(30, "2026-10-03"), "in 2.5 years (Apr 29)");
    }
}
