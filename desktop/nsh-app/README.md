# Anser on NSH

The native and web clients share Rust pages and `anser-core`. The desktop
app reads the local replica and syncs on startup when it is over an hour
old. While it stays open (in the browser, while the tab is visible) it pulls
such a copy by itself, waiting 15 minutes after a failure; the status pill's
age follows the clock. An automatic pull only shows on Overview, Investments,
Travel, Year in review, Banks, Crypto and Source tracking with no sheet or
palette open: drawing the other pages again would lose a table's scroll, a
picker or a form, so there it waits until you leave them. Ctrl+R or the status
pill requests a fresh copy. Ctrl+Shift+K (also in the search palette, and
Settings › Data sources › Fetch now) first has the server fetch from the
exchanges, the broker and the price feeds. The web client fetches the ledger and export from the server serving the page. A sync asked
for while one runs (Ctrl+R, an upload, a rule edit) is followed by exactly one
more, also when the first failed for another reason than being signed out; a
live refresh asked for meanwhile runs then too. When a new copy shows, an open
transaction, the palette's highlighted hit and an open trip are found again (a
bank or card row by its source and key; other rows by what they say) and stay
open, else they close; the row menu closes.

```sh
cd desktop/nsh-app
cargo run --release --locked -- --demo
cargo test --locked
```

## Pages and controls

- **The shell:** the sidebar (every page in navigation order,
  hidden when the server has nothing for it, key hints), the header (title,
  the local copy's age or the demo pill, privacy, dark / light), the keys
  (Ctrl+1…9, Ctrl+Y, Ctrl+U, Ctrl+, for pages; Ctrl+H privacy; Ctrl+T dark /
  light, Ctrl +/-/0 zoom, all saved to theme.toml), and the theme: every
  built-in palette in both modes, a hex accent, the desktop theme
  ("matugen" / "matugen-accent": Omarchy's colors.toml, else matugen's
  JSON), the zoom, and the terminal palette's look (the bundled JetBrains
  Mono, square corners, the `> page` prompt, ruled headings, bracketed
  chips).
- **Privacy (Ctrl+H):** every amount is masked, and so is what else says how
  much you have: quantities and prices in a trade's description (and what a
  coin buy paid and its fee; a bank's text stays), the bitcoin bought in Year
  in review, and the fields holding a saved amount (the Cash flow threshold,
  budgets, Settings › Home), which show dots. Percentages, counts, market
  prices and the amounts you type into a search or a filter stay.
- **The search palette (Ctrl+K):** one box over the window: arrows, Enter,
  Esc, a click outside closes. It finds pages, actions (sync, fetch, dark / light,
  hide amounts), themes (apply a palette or mode), trips (opens Travel on
  that trip) and transactions (the same searcher as the table; opens
  Transactions on the row's description, a trade's without its quantities,
  with its detail sheet). No live
  theme preview, no Ctrl+Enter plot yet.
- **Overview, complete:** the hero (net worth, its changes, the allocation, the
  3-year chart with its hover), the Cash / Investments / Crypto / Owed / Home
  tiles with sparklines and ⓘ explainers, Runway / Savings rate / Cash drag /
  Budgets / Next 30 days, the year in review card, the projection (its three
  growth choices, milestones and chart) and the latest activity with the
  bundled logos.
- **Amounts with no rate:** a row that couldn't be converted shows its own
  amount and currency code ("+1,000 USDC"), stays out of the totals and sorts
  after the converted ones.
- **Transactions:** the search box (the whole query language, the same
  `anser_core::search`), the filter bar (chips that remove or flip, "Clear
  all", pickers for account, category, merchant, currency and trip with row
  counts, menus for date, amount and direction), the summary strip, the
  table (NSH's `DataTable`: logos, category icons, sorting by date, amount
  and native amount), the row menu (only / hide its merchant or category)
  and the detail sheet (the row, the same merchant over time, "Show all in
  table"). A bank or card payment's sheet can **split** it over several categories
  (`pages/split.rs`: "Split payment", a line per part with an amount and a
  category, the rest staying in the payment's own category with its share;
  "Change" and "Undo split" once split; saved by the server, which the sheet
  syncs from). A split payment is one row per piece in the table
  (`Entry.part`). Not yet: changing a row's category, the deep dives, the custom date and amount prompts, the plot, the phone list.
- **Spending:** the month (← → or [ ] and the arrows), its four numbers,
  the 12-month chart with the month highlighted, where the money went (NSH's
  `Sankey`), fixed against variable with the active and ended commitments
  (ended by the rule under Subscriptions; a payment reference that changes
  doesn't make a second commitment),
  where it went by category, the biggest outflows, and the month-by-month
  and averages tables. The filter bar (accounts and categories, kept or
  excluded) works every figure out from the ledger. The Home tab: the lease
  and deposit, or the mortgage, equity, balance, interest and principal and
  "pay a little more"; the cost of living, its breakdown, twelve stacked
  months and the bills. A category opens the table on it; a row its detail
  sheet. Not yet: the deep dives, "Categorize Other", the Settings button.
- **Budgets:** the month's four numbers and the bar of all budgets, each
  category's pace (spent, projected, the tick at today), the categories
  without a budget, a category's last 12 months against its budget (NSH's
  bars with the budget drawn across), and editing: every category spent on
  in the last year, "Suggest from history", Enter or Save keeps them (the
  server's settings, else budgets.toml; the demo only the file).
- **Subscriptions:** the four tiles, twelve months of recurring charges (the
  running month faded), "Worth a look" (price rises, charges easy to
  forget), the yearly cost by category, the active list sorted by yearly
  cost, next due or name, and the ended list. The account menu and the
  status switch narrow the lists; a row opens its latest charge's detail
  sheet. Ended means nothing for two months (1.5 periods for longer cadences)
  up to the newest row of the bank or card that pays it, so a statement not
  yet uploaded ends nothing; one quiet for more than 90 days counts as
  closed, and the ledger's newest row is used.
- **Cash flow:** this month or next as a calendar (paid, expected, on the
  card, the days under the threshold), the four tiles, the projected cash
  day by day (steps, the threshold across when it comes near), the next 30
  days and your own entries: add, remove, set the threshold. Kept with the
  server's settings, else calendar.toml; the demo writes only a file
  `ANSER_DESKTOP_CALENDAR` names (budgets likewise), never your own.
- **Banks:** the tiles, a banner when an export is stale, each bank's
  accounts and pockets, the currency mix, cash over time, net cashflow per
  month (in up, out down), and what you're owed (deposits, shared groups or
  else the partner, reimbursements; the same card Overview's tile opens). A
  shared group opens the Shared page. An account with no
  activity for a year can be marked closed: what its last export left in it
  then no longer counts (`user_settings.closed`; Undo brings it back).
- **Shared:** your [led](https://github.com/lucianosrp/led) groups, with a
  client's whole job. The page is in the sidebar only when a led link is set
  (Settings, Data sources, or the setup). The balance and who pays whom, what
  each month cost with your part of it, the balance over time, and every
  expense by month, searched as you type (every word has to match a title,
  person, amount or month). Add, change or delete an expense, a payment or
  money in: any currency, with what your bank charged when you know it; split
  the group's usual way, equally, by shares or by amounts; repeated by itself.
  It is read from the local copy, so it works offline; a change needs the
  server, which passes it on to led (`POST /api/shared`) and keeps the link to
  itself.
- **Investments, with Broker folded in**. An account picker (All, Broker, FlexInvest,
  Crypto, Revolut) over six tabs, every tab reading the picked account; the
  Broker key opens it on the broker. Overview: everything against the
  benchmarks, the accounts, the next milestones; one account its value and
  result (the broker adds net deposits, both return figures, the latest
  trades). Holdings: one sortable table and the movers (of what was held
  the whole week or month, bought before it began); a row opens the
  holding (a broker holding's cost is what the shares still held cost, at
  average cost and each buy's rate; what selling earned stays in the
  account's gain): its price with your buys, the regular-buying analysis
  (`dca_view.rs`, the same view for a broker holding's plan and BTC's), its
  costs and swings. BTC's view heads each block with what it covers: all the
  BTC you hold in your currency, then the current plan (or every buy) in
  USD. Contributions: money in per month against the plan with
  the streaks, where the value came from (money in, markets, currencies,
  fees; month-ends, or the broker daily) and each holding's share of the
  gain. Income & costs: rewards, interest, dividends per holding, what
  investing costs, and the broker's commissions (re-priced on IBKR Fixed and
  Tiered where its schedules cover the venue). Buying habits: Just Keep
  Buying's ideas on your own buys, with every plan on one table. Allocation:
  one target system, the asset mix first and optional weights inside the
  broker with the next contribution's split, then the look-through and how
  the holdings move together. Its targets and
  assumptions are the server's `invest` setting. invest.toml (and the legacy
  targets.toml while it has no weights) is read when the server keeps no
  settings, or has no `invest` yet on the computer's first account, which
  then sends it once (from a copy under an hour old) and keeps writing the
  file for older servers. Other accounts start empty. A `[plan]` has no
  form: once the server has `invest`, editing the file doesn't change it.
  The demo keeps them for the session and never reads yours.
- **Crypto:** holdings, the gain (one tile, or recurring buys and all coins
  apart when coins came in from elsewhere), BTC's average cost, the prices
  and their age, value against money in, the wallets and the last 30 days'
  moves. The BTC plan moved to Investments › Holdings › BTC; a card links
  there.
- **Travel:** a world map drawn on a canvas (Miller projection, countries
  tinted by days spent, bowed arcs from home, stops sized by spend, hover
  any stop for its visits), the totals, cost per trip, and the trips as
  cards. Open one for its route, the transport it used and every row; a row
  opens the transaction sheet, and a button shows the trip in Transactions.
  A year control narrows all of it.
- **Year in review:** one calendar year as a story: earned, spent, kept
  (against the year before; the running year compares complete months only,
  Jan–Nov against Jan–Nov, and nothing in January), net worth from January to December, money in
  and out per month in one chart, where it went and the favourite places
  (each opens its rows in Transactions), the biggest one-off purchases
  (merchants paid three times or more are left out, so it isn't the rent
  six times), travel, investing, bitcoin and a few fun facts. The Travel
  card opens that year's trips. The investment return is the year's gain
  alone, its % on the money at work on average (each month's deposit counts
  for the part of the year it was in), with the gain since the investing
  began on a line of its own.
- **Categories:** the three tabs. Categories: add, rename in place, reorder,
  kind and fixed menus, the flags (reimbursable, hidden, paid from anywhere,
  an obligation, how recurring), an icon grid under the row, merge into and
  delete into another category (a searchable list under the button). Rules:
  every rule in effective order with its origin and an on / off switch, edited
  in place, deleted, a filter, and Test (which rule wins a description and
  why); the starter set when there are few. Categorize Other: the
  uncategorized rows clustered by merchant with the proposed rule (accept,
  pick another category, or edit the rule in the card with a preview of the
  rows it would move). Writes go to the server and its reply shows at once;
  the copy syncs behind it. The demo household answers every write with its
  "sign in" refusal and has no suggestions.
- **Source tracking:** a bar per data source from its first row to its
  last, with its gaps, over 12 months or all time; a bank behind the broker
  or an exchange is called out (its transfers count twice until the
  statement is uploaded). A press opens a source's span, gaps and lag under
  its row.
- **Setup wizard** (`src/onboarding/`): the first-run wizard over the
  whole window (no sidebar, tab bar or banners). One centred card per step
  with the shared rules of `anser_core::onboarding`: welcome ("Get
  started" / "Just try it") → where (this machine's server, or another; on
  Android only the address) → sign in (pairing code, or a new account) →
  name → currency and home → picture (Settings, Account's editor) →
  European banks (below; "Not now" or Skip goes on, and a server without
  `/api/bank` has no such card) → your money (logo chips, without what a
  connected bank already fills) → one card per API key (Settings, Data sources' form)
  → "Do you have bank exports?" (CSV, Excel or PDF, a connected bank's too;
  *Yes* opens Upload once the setup is done, and what was picked without a
  connection says how to get its file) → protect this computer's copy
  (keyring or passphrase; on Android always a passphrase) → first sync → done. It opens by itself on an
  empty server and, with no local copy, when the sync fails; on the sign-in
  step when the server answers 401; from Settings, Account ("Run setup
  again", with an X); after "Add an account" (its X cancels the account);
  and `ANSER_DESKTOP_ONBOARDING=<step>` opens it at a step. Enter is the
  primary button, Esc is Back; progress resumes from `onboarding_step`.
  On the phone layout the card scrolls under a progress bar and the buttons
  stack full width in a bar at the bottom. Changes: "Just try it" relaunches
  on `--demo` (the demo here is a flag; the demo menu also has "Set up for
  real"), the dotted watermark is still, and a refused key just stays on
  its card with the server's words.
- **Doctor:** the server (reachable, version, pairing), the tailnet, the
  replica, the sources, phone access with its QR code, the web app, the
  theme, the logos and the config files, each filling in as it lands, with
  the same one-press fixes (sync, server setup, a local server, pairing,
  installing the web app) and system commands to copy.
- **Upload:** drop bank, card or crypto exports anywhere in the window (any
  page: the page opens and takes them, and the window says "Drop to upload"
  while you drag) or "Choose files…". Each file is read here first (one per
  core): its source, kind, rows, dates and how many rows the server doesn't
  have, then it uploads as soon as it has parsed (one request at a time,
  skipping what the server already holds) and a drop that saved anything
  syncs. A failed file has "Try again", any finished row a remove button;
  "Paste a message" (HSBC FlexInvest, only with an HSBC source) and the list
  of what the server ingested last. *Map columns…* on an unknown CSV or
  spreadsheet opens a sheet (columns, date pattern, numbers, sign, live
  preview) that saves a format file, sends it to the server and reads the
  file again; "Which banks are supported?" opens Settings > Supported
  sources. The Downloads banner (bottom right, any page) offers *Import
  all*, *Review* (files parsed and held on Upload: *Upload N files* or
  *Skip*) and *Dismiss*. The demo reads files but refuses to send them.
- **Settings:** General (mode, palette with a preview per palette, accent:
  the theme's, the desktop's or a hex, zoom, the desktop theme it follows,
  logos; applied live and saved to theme.toml) and the keys; Sync & storage
  (left: the server URL, saved and tested, and the local copy, with Sync now;
  right: encrypting this computer's copy with the OS keyring or a passphrase,
  Start over, and the backups: the backup key, Fetch latest, Export under a
  passphrase, Import with Verify and a dry run; the key and Fetch are for
  admins, and none of it runs in the demo);
  Data sources (European banks, below; each API key's state, an Add/Edit form with the steps,
  Test, Save and Remove, and each bank or card account's country; and
  the Downloads card: opt-in, folder, days, scan now); Supported sources (each source's steps, a
  tick for what you have, Set up opening its Data sources form; the same
  catalog fetch as Data sources); Home (rent, mortgage or none: lease,
  loan, overpayments, rate changes, one-off costs, suggestions from the
  ledger; Save writes the `home` setting and a landlord/lender rule);
  Assistants (the MCP switch, the key list
  with Revoke, Create key, the one-time key panel with a setup per client,
  Copy buttons and Test, and local mode for `anser mcp`; the secret is
  dropped on Done or when the tab or Settings is left; `ANSER_DESKTOP_MCP=stub`
  fills it with made-up keys for looking at it in `--demo`); Account (the
  picture: a file, a Gravatar or initials on a colour; name, base currency
  and home; this device's pairing with a one-time code (`src/code_cells.rs`:
  NSH's `otp_input`, also in the setup wizard); one list of your
  devices, this one first, each with Rename and Sign out; "Pair another
  device": a code with its QR code (a phone's camera opens the web app with
  the code filled in) and the time left, until a device used it; Sign out all
  others; signing this one out gives a code to jump back in, or none (the
  token and the local copy go as soon as the server confirms; the code stays
  on screen until Done, and quitting instead starts at this account's
  sign-in next time); Delete
  my account; confirmations are panels in the card,
  not dialogs; the demo has nobody to sign out; this tab is the only place
  that pairs, Doctor's "Pair this device…" opens it); Admin (admins only:
  Invite someone, the invites waiting (Cancel) and who used the last ones,
  Lock reads, Import keys from .env, the users and their devices with Make
  admin / Remove admin, Remove and Sign out, assistants' keys with Revoke,
  Delete all the server and/or this computer, behind a typed phrase).



## European banks

`src/banklink.rs` draws what `anser_core::banklink` describes (reading a bank
through Enable Banking, read-only, with the user's own key), once for the
wizard's card and for Settings › Data sources.

- **The guide:** five stages, one open at a time, the done ones ticked and
  pressable to go back: make an account there, register the application (the
  form's values with copy buttons), add the `.pem` key file, link the accounts
  there (read again every few seconds), connect banks (country, search,
  per-bank advice). The wizard asks "Do you use a European bank?" first.
- **Approval:** the desktop opens the bank's page; a browser only lets a press
  open one, so there it is a button. The app polls until the connection shows
  or the bank refuses. A server the page can't return to gets a field for the
  address.
- **Settings:** each connected bank with its accounts, last read and how long
  access lasts (amber in the last two weeks, red once over), Renew and
  Disconnect; Add a bank; the key and Remove the key. Confirmations are in
  the card.
- **The demo** walks it all on made-up state (`anser_core::demo`), sends
  nothing and opens no page; the key stage has "Use a made-up key".
  `ANSER_DESKTOP_BANKS=question|join|register|key|activate|banks|chosen|waiting|connected|none`
  starts it at a stage, with `ANSER_DESKTOP_ONBOARDING=banks` for the wizard
  (in a browser: `?demo=1&onboarding=banks&banks=register`).

## Shell

- **Collapsed sidebar** (`src/shell.rs`): Ctrl+B or the chevron at the foot
  of the sidebar; a 56 px rail of icons with tooltips, saved as
  `sidebar_collapsed` in theme.toml.
- **Compact (phone) layout**: under 600 px (times the zoom) the sidebar gives
  way to a bottom tab bar (Overview, Spending, Activity, Invest, More; More is
  a sheet with every page), the gutter shrinks, the header loses its
  subtitle and gets the avatar. Checked in `--demo` at 500 x 800
  (`ANSER_DESKTOP_WINDOW=500x800` sets the first size): Overview, Spending,
  Budgets, Travel, Transactions and Crypto fit. Investments fits at 390 x 844:
  a table wider than the phone draws each row as a title with its figures
  under their labels (`table_with`), and Holdings, "Where the value came from",
  Recent trades, Every buy and Allocation's two target editors have rows of
  their own for the phone. Banks (the account card and
  the stale-export notice) and Travel's header still run past the edge and need
  compact work; the other pages were not looked at. The phone's safe areas (notch, home indicator)
  are not handled.
- **Accounts menu** (`src/accounts_menu.rs`): the brand in the sidebar (the
  avatar in the phone header) lists the accounts on this computer (a press
  switches and starts the app again), adds one (a server, then the start
  opens Settings, Account, where the pairing code goes; with no copy yet
  that tab is shown in place of the empty page), tries the demo, and opens
  Account for the sign-out. In `--demo` it says what the demo is and offers
  "Leave the demo". Switching, adding and leaving are not exercised in the
  demo checks (they would touch real accounts); the list is unit-tested.
- **Settings on the server** (`anser_core::user_settings`, `src/saving.rs`):
  budgets, the calendar, saved filters, account countries, the home setup and
  `invest`. A page says "Saving…" until the server answers, then that it is
  saved, or "Not saved yet: why" with Retry. A change not yet confirmed stays
  over every synced copy and, after a network error or a 5xx, is sent again
  after the next load or by Retry; a 4xx is final and the next copy shows the
  server's value. One write per setting is in flight and the latest value
  goes last. Pending changes are kept in memory only: quitting drops them, and
  so does signing in, which may be as someone else.
- **Saved filters** (`src/saved.rs`, the filter bar's "Saved" popover on
  Transactions and Spending): save the bar's query under a name, apply or
  delete one.

## Not yet

Glass's transparent window. The web build
(`nsh run --target web`) needs an `nsh` CLI of the crates' version (0.11.0).

## How it is built

- `src/lib.rs`: the shell and its state (signals: the page, the loaded copy,
  privacy, dark, the projection's growth).
- `src/store.rs`: loading the copy off the UI thread, the budgets and the
  calendar.
- `src/theme.rs`: Anser's palettes as NSH theme tokens, both modes in
  each token, so dark / light is `set_color_scheme` with no rebuild.
- `src/zoom.rs`: the zoom. Its `px` shadows NSH's in every file, so every
  length follows it; rem lengths follow the theme's `font-size` token.
- `src/ui.rs`: shared components (cards, labels, chips, tiles,
  sparklines, the pace bar).
- `src/charts.rs`: the charts the pages share: stacked bars (negative parts
  go down), and lines over time (fills, sized dots, a log axis drawn as ln v
  since NSH has no log scale).
- `src/map.rs`: Travel's world map, one canvas: projection, land, tints,
  arcs, stops, labels that dodge each other, and the hover tip.
- `src/filterbar.rs`: the filter bar (chips, pickers, menus), shared by
  Transactions and Spending.
- `src/fmt.rs`, `src/logo.rs`, `src/category.rs`: shared formatting, logo matching and category icons.
- `src/pages/`: one file per page;
  Investments is a folder (`invest/`: the model computed once per load, a
  file per tab, the shared table and steppers), and so is Shared (`shared/`:
  the page, and the sheet an expense is written in; what they count is
  `anser_core::shared`).

NSH notes worth knowing:

- `set_tokens` lands after the first build. Colors read while building
  must be inside a `dynamic` (the shell is), or they keep NSH's defaults.
- Since 0.7 the root returns an `app_window()`; without it no window shows.
- `font_weight` isn't reactive; colors and sizes take closures.
- A `DataTable` cell drawn by `render_cell` is drawn again only when its
  value (row, column, text, selected) changes. Transactions makes every
  column's text the row's ledger index, so a new search redraws the cells.
- Menu items have no look of their own: the app draws the row inside
  `menu_item()`. The sort chevrons take `selected:` classes.
- Bars stack by `stack` name; a selected bar is a second series in the same
  stack (zero elsewhere), so it can take its own color. A band scale with
  `padding_outer` half of `padding_inner` lines the bands up with equal
  label cells under the plot.
- A `Sankey`'s labels sit outside its outer columns: give the plot room.
- A plot's tooltip *slot* is a JS-side name. From Rust, the hovered row goes
  to a readout above the chart (`on_hover_change`).

## In a browser

Run `desktop/scripts/build-web.sh` from the repository root. This packages
NSH and sets the asset base for both `/` and `/app/`. Use the
[deployment guide](../../DEPLOY.md#the-web-app) to install the result.
Open `/app/?demo=1` for the demo or sign in to see your own data.

Back and Forward (the browser's buttons and the phone's gesture) move between
the app's pages (`src/history.rs`). Back first closes what is open over the
page: a sheet or dialog (NSH's own doing), the palette, an open holding or
trip, or the set-up wizard when it has an X. From the first page Back leaves.
The address does not change, and the app's part of `history.state` is only the
page's name and a number. A filter's own menu is not closed first; it goes with its page. The
native app has none of this.

How the desktop-only parts are kept out (all `cfg(target_family = "wasm")`):

* `Cargo.toml`: `anser-core` without `native`, and rusqlite, anser-engine, keyring only off wasm.
* `src/web.rs`: `fetch()` hooks for `anser_core::client`, the resume key in localStorage, `?demo=1`.
  `store::load_web` fetches `/api/ledger.json` + `/api/export.json` into `anser_core::preload`.
* `upload_web.rs`: the browser's file dialog, the server's dry run (`POST /api/preview`), then
  `POST /upload`; a saved upload fetches the data again, as a sync does (no page reload, unless the
  server has a newer version of the app). *Paste a message* as on the desktop. No column
  mapper (that writes a format file on the desktop).
* the look: `theme.toml`'s text kept in localStorage (`anser-theme`), one per browser.
* `ui::WEB`: wording that says "this machine" or "the local copy" on the desktop; Settings hides
  Sync & storage and Assistants (the origin is the server, nothing is kept on disk).
* `accounts_menu_web.rs`: the avatar menu in a browser: who is signed in, Account and devices, the
  demo and Sign out (one server and one account per tab, so nothing to switch).
* `*_web.rs` stand-ins (same public surface, a "desktop app only" note): Doctor, Backups,
  Assistants, This computer's copy (vault), Downloads, the unlock screen.
* `account.rs` / `onboarding`: sign-in is `POST /api/login`, sign-up `/api/signup/session`, sign-out
  `/api/logout` then a reload. `ui::blocking` runs inline on wasm.
  A browser keeps nothing of the account after that: the session cookie is
  cleared, the data was only in memory (every `/api` reply is `no-store`), and
  localStorage holds just the look and the resume key the code needs.

Not done: Doctor (its checks need the machine), dropping files on the page (*Choose files…* only),
and mapping an unknown bank's columns.

### NSH 0.11.0

Keep the CLI, web runtime and crates on the same release. Check with
`nsh --version`, `cargo test --locked` and
`cargo check --locked --lib --target wasm32-unknown-unknown`. The binary
entry point is desktop-only. Use `nsh package --target web` to build the
browser host. The ledger and export load concurrently, and the page store
shares both parsed values with the preload cache. Account refresh loads
the picture independently.

The [0.11 release notes](https://github.com/longbridge/nsh/releases/tag/v0.11.0)
list what changed since 0.10. For this app that was the file dialogs
(`file_dialog().open_file()`, `.open_files()`, `.save_file()`). A press on a
button now keeps the text that is selected, and a menu's popup is as wide as
its widest item. Not used yet: `render_cell` for single columns of a
`DataTable`, so the others keep NSH's own faster text, and from 0.10 linked
signals, async computed values and loading boundaries. The Transactions table
uses numeric row IDs to avoid allocating an index string per cell.
