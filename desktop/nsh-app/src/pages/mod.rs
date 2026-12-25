//! The app's pages, as the GPUI app lists them (desktop/app/src/pages/mod.rs):
//! the same order, labels, keys and icons, and the same rule for hiding a
//! page the server has nothing for. Pages are ported one at a time; the rest
//! say so ([`Page::ported`]).

pub mod account;
pub mod admin;
#[cfg_attr(target_family = "wasm", path = "assistants_web.rs")]
pub mod assistants;
#[cfg_attr(target_family = "wasm", path = "backups_web.rs")]
pub mod backups;
pub mod banks;
pub mod budgets;
pub mod categories;
pub mod cashflow;
pub mod coverage;
pub mod crypto;
pub mod dca_view;
#[cfg_attr(target_family = "wasm", path = "doctor_web.rs")]
pub mod doctor;
#[cfg_attr(target_family = "wasm", path = "downloads_web.rs")]
pub mod downloads;
pub mod home_setup;
pub mod invest;
pub mod overview;
pub mod owed;
pub mod projection;
pub mod review;
pub mod settings;
pub mod shared;
pub mod sources;
pub mod spending;
pub mod spending_home;
pub mod split;
pub mod subscriptions;
pub mod transactions;
pub mod travel;
pub mod supported;
#[cfg_attr(target_family = "wasm", path = "upload_web.rs")]
pub mod upload;
#[cfg_attr(target_family = "wasm", path = "vault_web.rs")]
pub mod vault;

use anser_core::capabilities::Capabilities;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Page {
    #[default]
    Overview,
    Spending,
    Budgets,
    Shared,
    Travel,
    Transactions,
    Review,
    Subscriptions,
    CashFlow,
    Investments,
    Banks,
    Crypto,
    Broker,
    Upload,
    Categories,
    Coverage,
    Settings,
    Doctor,
}

/// The sidebar's groups, in order.
pub const GROUPS: [(&str, &[Page]); 3] = [
    ("Money", &[Page::Overview, Page::Spending, Page::Budgets, Page::Shared, Page::Travel, Page::Transactions, Page::Review, Page::Subscriptions, Page::CashFlow]),
    // Broker is the Investments page with the broker picked (its key, 9, opens that)
    ("Wealth", &[Page::Investments, Page::Banks, Page::Crypto]),
    ("App", &[Page::Upload, Page::Categories, Page::Coverage, Page::Settings, Page::Doctor]),
];

impl Page {
    /// Ctrl+1 … Ctrl+9.
    pub const NUMBERED: [Page; 9] = [
        Page::Overview, Page::Spending, Page::Budgets, Page::Travel, Page::Transactions,
        Page::Investments, Page::Banks, Page::Crypto, Page::Broker,
    ];

    /// The page at start: Overview, or `ANSER_DESKTOP_PAGE=banks` (dev and
    /// screenshots).
    pub fn first() -> Page {
        let named = std::env::var("ANSER_DESKTOP_PAGE").unwrap_or_default();
        GROUPS.iter().flat_map(|g| g.1).copied().find(|p| p.label().eq_ignore_ascii_case(&named)).unwrap_or_default()
    }

    /// The key the sidebar shows (with Ctrl).
    pub fn key(self) -> String {
        match self {
            Page::Review => "Y".into(),
            Page::Upload => "U".into(),
            Page::Settings => ",".into(),
            p => Page::NUMBERED.iter().position(|x| *x == p).map(|i| (i + 1).to_string()).unwrap_or_default(),
        }
    }

    /// Does the server have what this page shows?
    pub fn visible_with(self, caps: &Capabilities) -> bool {
        match self {
            Page::Broker => caps.has("broker"),
            Page::Crypto => caps.has("crypto"),
            Page::Investments => caps.investments(),
            Page::Travel => caps.has("travel"),
            Page::Banks => caps.has("banks"),
            Page::CashFlow => caps.has("cashflow"),
            // with a led link, and a server that knows the page
            Page::Shared => caps.says("shared"),
            _ => true,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Spending => "Spending",
            Page::Budgets => "Budgets",
            Page::Shared => "Shared",
            Page::Travel => "Travel",
            Page::Transactions => "Transactions",
            Page::Review => "Year in review",
            Page::Investments => "Investments",
            Page::Banks => "Banks",
            Page::Crypto => "Crypto",
            Page::Broker => "Broker",
            Page::Upload => "Upload",
            Page::Settings => "Settings",
            Page::Subscriptions => "Subscriptions",
            Page::CashFlow => "Cash flow",
            Page::Doctor => "Doctor",
            Page::Categories => "Categories",
            Page::Coverage => "Source tracking",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Overview => "Where everything stands",
            Page::Spending => "What came in, where it went",
            Page::Budgets => "This month against a budget per category",
            Page::Shared => "What you split with others, and who owes whom",
            Page::Review => "A calendar year, told from the ledger",
            Page::Travel => "Trips found in your spending, and what they cost",
            Page::Transactions => "Every entry, every account",
            Page::Investments => "Measured against your benchmark",
            Page::Banks => "Balances across banks and currencies",
            Page::Crypto => "Exchanges and cold storage",
            Page::Broker => "Interactive Brokers positions and trades",
            Page::Upload => "Send new exports to the server",
            Page::Settings if crate::ui::WEB => "Theme, account and sources",
            Page::Settings => "Theme, server and the local copy",
            Page::Subscriptions => "Every recurring charge, what it costs a year, what to look at",
            Page::CashFlow => "What's expected in and out, day by day",
            Page::Doctor => "Is everything healthy?",
            Page::Categories => "What each category means, and the rules that fill them",
            Page::Coverage => "What dates each source has data for",
        }
    }

    /// Its Lucide icon (icon.rs).
    pub fn icon(self) -> &'static str {
        match self {
            Page::Overview => "layout-dashboard",
            Page::Spending => "chart-pie",
            Page::Budgets => "target",
            Page::Shared => "users",
            Page::Travel => "map",
            Page::Transactions => "inbox",
            Page::Review => "calendar-range",
            Page::Subscriptions => "rotate-cw",
            Page::CashFlow => "calendar",
            Page::Investments => "building-2",
            Page::Banks => "folder",
            Page::Crypto => "globe",
            Page::Broker => "network",
            Page::Upload => "arrow-up",
            Page::Categories => "tags",
            Page::Coverage => "chart-gantt",
            Page::Settings => "settings",
            Page::Doctor => "stethoscope",
        }
    }
}
