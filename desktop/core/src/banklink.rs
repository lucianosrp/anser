//! Connecting European banks through Enable Banking, a licensed service that
//! reads an account once its owner approved that at the bank. Read-only, free
//! for one's own accounts, and every user registers there: Anser ships no key.
//!
//! What the server says (`GET /api/bank`, [`Status`]; engine::bankfeed does
//! the work), the guide's stages, and the values the registration form asks
//! for. No UI: the setup wizard and Settings, Data sources both draw it.
//!
//! The calls, all for a signed-in device (JSON; an error is
//! `{"ok": false, "error": words}` with a 4xx):
//!
//! * `GET /api/bank` -> [`Status`]
//! * `PUT /api/bank/key {app_id, key}`: checked with Enable Banking, then
//!   kept in the server's encrypted store -> [`Status`]
//! * `DELETE /api/bank/key`: every connection ends, the key goes; the rows stay
//! * `GET /api/bank/banks?country=DE` -> `{"banks": [Bank]}`
//! * `POST /api/bank/connect {bank, country, redirect}` -> `{"url"}`: the page
//!   where the owner approves. [`Status::waiting`] is set until it comes back
//! * `POST /api/bank/finish {address}`: the address the browser ended on, for
//!   a server the bank's page can't return to -> [`Status`]
//! * `DELETE /api/bank/links/{id}`: ends one bank's access -> [`Status`]

use serde::{Deserialize, Serialize};

/// Where an account there is made and applications are registered.
pub const SITE: &str = "https://enablebanking.com/cp/applications";
/// The path the bank's page returns to.
pub const CALLBACK: &str = "/api/bank/callback";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// the registered application; None before its key was added
    pub key: Option<Key>,
    pub links: Vec<Link>,
    /// a bank whose approval page is open
    pub waiting: Option<Waiting>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    /// "…3164"
    pub hint: String,
    pub name: String,
    /// accounts were linked at Enable Banking: banks can be connected
    pub active: bool,
    /// the return addresses registered there
    pub redirects: Vec<String>,
    /// why Enable Banking doesn't take the key any more
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub id: String,
    /// "N26"
    pub bank: String,
    /// "DE"
    pub country: String,
    /// the ledger source its rows go under ("n26", "revolut_new", "bank_ing")
    pub source: String,
    /// unix ms: the bank's access ends then
    pub until_ms: i64,
    /// the bank or its owner ended it before that
    pub ended: bool,
    /// the first read of its history is still running
    pub importing: bool,
    pub last_ok_ms: Option<i64>,
    /// the last read's error, in words
    pub error: Option<String>,
    /// what the owner should know until they approve it again: days that are
    /// missing, an account that isn't read any more
    pub notice: Option<String>,
    pub accounts: Vec<Account>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub name: String,
    pub currency: String,
    /// what the bank says is in it
    pub balance: Option<f64>,
    /// its ledger rows, whether they came from the bank or a file
    pub rows: i64,
    /// YYYY-MM-DD of the first and the last of them
    pub first: Option<String>,
    pub last: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub bank: String,
    pub since_ms: i64,
    /// it came back refused, in words
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bank {
    pub name: String,
    pub country: String,
    /// how long one approval can last
    pub days: i64,
}

const DAY_MS: i64 = 86_400_000;
/// An approval is worth renewing from here on.
const SOON_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Good,
    /// ends in this many days (0: today)
    Soon(i64),
    Ended,
}

impl Link {
    pub fn access(&self, now_ms: i64) -> Access {
        let left = self.until_ms - now_ms;
        if self.ended || left <= 0 {
            Access::Ended
        } else if left < SOON_DAYS * DAY_MS {
            Access::Soon(left / DAY_MS)
        } else {
            Access::Good
        }
    }
}

/// Where the guide is. The first three are the reader's own to walk (Anser
/// can't see them); the key and what Enable Banking says of it decide the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// make an account at Enable Banking
    Join,
    /// register Anser there: a form to copy values into
    Register,
    /// give Anser the key file the form downloaded
    Key,
    /// link the accounts there, so the application works
    Activate,
    /// connect banks
    Banks,
}

impl Stage {
    pub const ALL: [Stage; 5] = [Stage::Join, Stage::Register, Stage::Key, Stage::Activate, Stage::Banks];

    pub fn title(self) -> &'static str {
        match self {
            Stage::Join => "Make a free account",
            Stage::Register => "Register Anser there",
            Stage::Key => "Add the key file",
            Stage::Activate => "Link your accounts there",
            Stage::Banks => "Connect your banks",
        }
    }

    /// The stage to show: `at` while there is no key.
    pub fn of(status: &Status, at: Stage) -> Stage {
        match &status.key {
            None => at.min(Stage::Key),
            Some(k) if !k.active => Stage::Activate,
            Some(_) => Stage::Banks,
        }
    }
}

/// The stage the guide draws: `peek` when the reader went back to an earlier
/// one, else as far as they are.
pub fn shown(status: &Status, at: Stage, peek: Option<Stage>) -> Stage {
    let reached = Stage::of(status, at);
    peek.filter(|p| *p < reached).unwrap_or(reached)
}

/// Did approving at `bank` come through? True once it has a connection that
/// wasn't among `before` (a renewed one ends later than the one it replaces).
pub fn arrived(before: &[Link], now: &Status, bank: &str) -> bool {
    now.links.iter().filter(|l| l.bank == bank).any(|l| !before.iter().any(|b| b.id == l.id && b.until_ms == l.until_ms && b.ended == l.ended))
}

/// How long a bank's access lasts, in words.
pub fn access_words(link: &Link, now_ms: i64) -> String {
    match link.access(now_ms) {
        Access::Ended => "Access has ended. Renew to keep it up to date.".into(),
        Access::Soon(0) => "Access ends today".into(),
        Access::Soon(1) => "Access ends tomorrow".into(),
        Access::Soon(n) => format!("Access ends in {n} days"),
        Access::Good => match chrono::DateTime::from_timestamp_millis(link.until_ms) {
            Some(d) => format!("Access until {}", d.format("%-d %b %Y")),
            None => "Connected".into(),
        },
    }
}

/// "912 rows since Feb 2023"
pub fn rows_words(a: &Account) -> String {
    let rows = match a.rows {
        0 => return "no rows yet".into(),
        1 => "1 row".to_string(),
        n => format!("{n} rows"),
    };
    let since = a.first.as_deref().and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    match since {
        Some(d) => format!("{rows} since {}", d.format("%b %Y")),
        None => rows,
    }
}

/// Where the bank's page returns to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub url: String,
    /// false: it opens nothing, and its address is pasted into Anser
    pub returns: bool,
}

/// The return address for a server at `server` (its URL, as this device
/// reaches it). Enable Banking takes https only, so a server without it gets
/// an address that opens nothing.
pub fn redirect(server: &str) -> Redirect {
    let s = server.trim().trim_end_matches('/');
    let host = s.strip_prefix("https://").map(|r| r.split('/').next().unwrap_or("")).filter(|h| !h.is_empty());
    match host {
        Some(h) => Redirect { url: format!("https://{h}{CALLBACK}"), returns: true },
        None => Redirect { url: format!("https://localhost{CALLBACK}"), returns: false },
    }
}

/// The address to send with a connect: this server's ([`redirect`]) when the
/// application has it (or lists none), else the first it was registered with
/// (the key was added from another address of the same server).
pub fn redirect_for(server: &str, registered: &[String]) -> Redirect {
    let own = redirect(server);
    match registered.first() {
        Some(first) if !registered.contains(&own.url) => Redirect { url: first.clone(), returns: !first.starts_with("https://localhost") },
        _ => own,
    }
}

/// The registration form, field by field: (its label, what to put, whether
/// that is a value to copy).
pub fn form(redirect: &Redirect) -> Vec<(&'static str, String, bool)> {
    let page = "https://github.com/lucianosrp/anser";
    vec![
        ("Environment", "Production".into(), false),
        ("Key", "Generate in the browser".into(), false),
        ("Application name", "Anser".into(), true),
        ("Redirect URL", redirect.url.clone(), true),
        ("Description", "Personal finance app for my own accounts".into(), true),
        ("Data protection email", "your own email".into(), false),
        ("Privacy policy URL", page.into(), true),
        ("Terms of service URL", page.into(), true),
    ]
}

/// The key file as Enable Banking names it, `<application id>.pem` (a browser
/// adds " (1)" to a second download): (application id, the key's text).
pub fn key_file(name: &str, bytes: &[u8]) -> Result<(String, String), &'static str> {
    let text = std::str::from_utf8(bytes).ok().filter(|t| t.contains("PRIVATE KEY-----"));
    let Some(text) = text else { return Err("That isn't the key file. Its name ends in .pem.") };
    let stem = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let id: String = stem.chars().take(36).collect();
    if !is_app_id(&id) {
        return Err("The file's name should be the application ID, as it was downloaded.");
    }
    Ok((id.to_ascii_lowercase(), text.to_string()))
}

/// 8-4-4-4-12 hex digits.
pub fn is_app_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The countries it covers: the European Economic Area.
pub const COUNTRIES: [(&str, &str); 30] = [
    ("AT", "Austria"), ("BE", "Belgium"), ("BG", "Bulgaria"), ("HR", "Croatia"), ("CY", "Cyprus"), ("CZ", "Czechia"),
    ("DK", "Denmark"), ("EE", "Estonia"), ("FI", "Finland"), ("FR", "France"), ("DE", "Germany"), ("GR", "Greece"),
    ("HU", "Hungary"), ("IS", "Iceland"), ("IE", "Ireland"), ("IT", "Italy"), ("LV", "Latvia"), ("LI", "Liechtenstein"),
    ("LT", "Lithuania"), ("LU", "Luxembourg"), ("MT", "Malta"), ("NL", "Netherlands"), ("NO", "Norway"), ("PL", "Poland"),
    ("PT", "Portugal"), ("RO", "Romania"), ("SK", "Slovakia"), ("SI", "Slovenia"), ("ES", "Spain"), ("SE", "Sweden"),
];

/// The country to start the bank list on: home when it is covered, else
/// Germany.
pub fn first_country(home: &str) -> &'static str {
    COUNTRIES.iter().map(|c| c.0).find(|c| c.eq_ignore_ascii_case(home.trim())).unwrap_or("DE")
}

/// What to know before approving at `bank`.
pub fn advice(bank: &str, country: &str) -> Option<&'static str> {
    match bank.trim().to_ascii_lowercase().as_str() {
        "n26" if country != "DE" => Some("Pick Germany for N26: only that entry includes your Spaces."),
        "n26" => Some("In the N26 app, tick every Space too, not only the main account."),
        "revolut" => Some("Tick every currency. Pockets don't come through."),
        _ => None,
    }
}

/// `banks` matching `query`, the ones starting with it first.
pub fn find<'a>(banks: &'a [Bank], query: &str) -> Vec<&'a Bank> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<&Bank> = banks.iter().filter(|b| b.name.to_lowercase().contains(&q)).collect();
    hits.sort_by_key(|b| (!b.name.to_lowercase().starts_with(&q), b.name.to_lowercase()));
    hits
}

/// Made-up connections, for the demo.
pub fn demo(now_ms: i64) -> Status {
    let account = |name: &str, currency: &str, balance: f64, rows: i64| Account {
        name: name.into(), currency: currency.into(), balance: Some(balance), rows, first: Some("2023-02-01".into()), last: None,
    };
    let link = |id: &str, bank: &str, source: &str, days: i64, accounts: Vec<Account>| Link {
        id: id.into(), bank: bank.into(), country: "DE".into(), source: source.into(), until_ms: now_ms + days * DAY_MS,
        last_ok_ms: Some(now_ms - 2 * 3_600_000), accounts, ..Default::default()
    };
    Status {
        key: Some(Key { hint: "…4d1e".into(), name: "Anser".into(), active: true, ..Default::default() }),
        links: vec![
            link("demo-1", "N26", "n26", 163, vec![account("Main Account", "EUR", 1840.22, 912), account("Garden", "EUR", 650.0, 24)]),
            link("demo-2", "Revolut", "revolut_new", 9, vec![account("EUR", "EUR", 212.4, 301)]),
        ],
        waiting: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_follows_the_key() {
        let mut s = Status::default();
        assert_eq!(Stage::of(&s, Stage::Register), Stage::Register);
        assert_eq!(Stage::of(&s, Stage::Banks), Stage::Key, "nothing past the key without one");
        s.key = Some(Key::default());
        assert_eq!(Stage::of(&s, Stage::Join), Stage::Activate);
        s.key = Some(Key { active: true, ..Default::default() });
        assert_eq!(Stage::of(&s, Stage::Join), Stage::Banks);
    }

    #[test]
    fn a_server_without_https_gets_an_address_to_paste_back() {
        let r = redirect("https://pi.tail1234.ts.net:8787/app/");
        assert_eq!((r.url.as_str(), r.returns), ("https://pi.tail1234.ts.net:8787/api/bank/callback", true));
        let r = redirect("http://127.0.0.1:8787");
        assert_eq!((r.url.as_str(), r.returns), ("https://localhost/api/bank/callback", false));
        assert!(!redirect("https://").returns);
        assert!(form(&r).iter().any(|(_, v, copy)| *copy && v == &r.url));
    }

    #[test]
    fn the_key_file_names_its_application() {
        let pem = b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
        let id = "0a1b2c3d-1111-2222-3333-444455556666";
        for name in [format!("{id}.pem"), format!("/home/me/Downloads/{id} (1).pem"), format!("C:\\d\\{}.pem", id.to_uppercase())] {
            assert_eq!(key_file(&name, pem).unwrap().0, id, "{name}");
        }
        assert!(key_file("key.pem", pem).is_err());
        assert!(key_file(&format!("{id}.pem"), b"hello").is_err());
        assert!(key_file(&format!("{id}.pem"), b"-----BEGIN PUBLIC KEY-----").is_err());
    }

    #[test]
    fn access_runs_out() {
        let l = Link { until_ms: 100 * DAY_MS, ..Default::default() };
        assert_eq!(l.access(80 * DAY_MS), Access::Good);
        assert_eq!(l.access(90 * DAY_MS), Access::Soon(10));
        assert_eq!(l.access(100 * DAY_MS), Access::Ended);
        assert_eq!(Link { ended: true, ..l }.access(0), Access::Ended);
    }

    #[test]
    fn going_back_only_goes_back() {
        let s = Status::default();
        assert_eq!(shown(&s, Stage::Register, Some(Stage::Join)), Stage::Join);
        assert_eq!(shown(&s, Stage::Register, Some(Stage::Banks)), Stage::Register);
        let s = Status { key: Some(Key { active: true, ..Default::default() }), ..Default::default() };
        assert_eq!(shown(&s, Stage::Join, Some(Stage::Register)), Stage::Register);
        assert_eq!(shown(&s, Stage::Join, None), Stage::Banks);
    }

    #[test]
    fn an_approval_is_a_new_or_longer_connection() {
        let l = |id: &str, bank: &str, until_ms: i64| Link { id: id.into(), bank: bank.into(), until_ms, ..Default::default() };
        let status = |links| Status { links, ..Default::default() };
        let before = vec![l("1", "N26", 5)];
        assert!(!arrived(&before, &status(vec![l("1", "N26", 5), l("2", "ING", 9)]), "N26"));
        assert!(arrived(&before, &status(vec![l("1", "N26", 9)]), "N26"), "renewed");
        assert!(arrived(&[], &status(vec![l("1", "N26", 5)]), "N26"));
    }

    #[test]
    fn access_and_rows_in_words() {
        let day = |d: i64| d * DAY_MS;
        let l = Link { until_ms: day(20_000), ..Default::default() };
        assert_eq!(access_words(&l, day(19_000)), "Access until 4 Oct 2024");
        assert_eq!(access_words(&l, day(19_991)), "Access ends in 9 days");
        assert!(access_words(&l, day(20_001)).starts_with("Access has ended"));
        let a = Account { rows: 912, first: Some("2023-02-01".into()), ..Default::default() };
        assert_eq!(rows_words(&a), "912 rows since Feb 2023");
        assert_eq!(rows_words(&Account::default()), "no rows yet");
    }

    #[test]
    fn the_registered_address_wins() {
        let server = "https://pi.example.ts.net";
        assert_eq!(redirect_for(server, &[]), redirect(server));
        let other = vec!["https://localhost/api/bank/callback".to_string()];
        let r = redirect_for(server, &other);
        assert_eq!((r.url.as_str(), r.returns), (other[0].as_str(), false));
        assert!(redirect_for(server, &[other[0].clone(), redirect(server).url]).returns);
    }

    #[test]
    fn banks_are_found_by_name() {
        let b = |n: &str| Bank { name: n.into(), ..Default::default() };
        let all = [b("Deutsche Bank"), b("ING"), b("Triodos Banking"), b("Ingenico")];
        assert_eq!(find(&all, "ing").iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["ING", "Ingenico", "Triodos Banking"]);
        assert_eq!(find(&all, "").len(), 4);
        assert_eq!((first_country("it"), first_country("HK"), first_country("")), ("IT", "DE", "DE"));
    }
}
