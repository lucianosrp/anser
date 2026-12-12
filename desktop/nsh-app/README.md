# anser-nsh: Anser on NSH

The desktop app's pages, ported from the GPUI app (`desktop/app`) to
[NSH](https://nsh.dev) (Longbridge's native UI framework: GTK 4 on Linux,
AppKit on macOS, Win32 on Windows, real HTML on the web) one page at a time.
The GPUI app keeps shipping until this one has every page; then the `anser`
binary switches over.

It reads the same data as the GPUI app: the local replica that app syncs
(`finance_core::cache`), with the same `finance-core` logic, and the same
`theme.toml`, `budgets.toml` and `calendar.toml`.

```sh
cd desktop/nsh-app
cargo build --release                 # its own workspace: NSH stays out of desktop/'s lockfile
../target/release/anser-nsh           # your local copy (sync it in the GPUI app)
../target/release/anser-nsh --demo    # the demo household, made-up data
cargo test --release
```

Build under the shared lock like every build here:
`CARGO_TARGET_DIR=$PWD/../target flock -o -w 3600 ../target/.build.lock cargo build --release`.

## What's ported

- **The shell:** the sidebar (every page in the GPUI app's groups and order,
  hidden when the server has nothing for it, key hints), the header (title,
  the local copy's age or the demo pill, privacy, dark / light), the keys
  (Ctrl+1…9, Ctrl+Y, Ctrl+U, Ctrl+, for pages; Ctrl+H privacy; Ctrl+T dark /
  light, Ctrl +/-/0 zoom, all saved to theme.toml), and the theme: every
  built-in palette in both modes, a hex accent, the desktop theme
  ("matugen" / "matugen-accent": Omarchy's colors.toml, else matugen's
  JSON), the zoom, and the terminal palette's look (the bundled JetBrains
  Mono, square corners, the `> page` prompt, ruled headings, bracketed
  chips).
- **Overview, complete:** the hero (net worth, its changes, the allocation, the
  3-year chart with its hover), the Cash / Investments / Crypto / Owed / Home
  tiles with sparklines and ⓘ explainers, Runway / Savings rate / Cash drag /
  Budgets / Next 30 days, the year in review card, the projection (its three
  growth choices, milestones and chart) and the latest activity with the
  bundled logos.
- **Transactions:** the search box (the whole query language, the same
  `finance_core::search`), the filter bar (chips that remove or flip, "Clear
  all", pickers for account, category, merchant, currency and trip with row
  counts, menus for date, amount and direction), the summary strip, the
  table (NSH's `DataTable`: logos, category icons, sorting by date, amount
  and native amount), the row menu (only / hide its merchant or category)
  and the detail sheet (the row, the same merchant over time, "Show all in
  table"). Not yet: changing a row's category, the deep dives, saved
  filters, the custom date and amount prompts, the plot, the phone list.
- **Spending:** the month (← → or [ ] and the arrows), its four numbers,
  the 12-month chart with the month highlighted, where the money went (NSH's
  `Sankey`), fixed against variable with the active and ended commitments,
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
  sheet.
- **Cash flow:** this month or next as a calendar (paid, expected, on the
  card, the days under the threshold), the four tiles, the projected cash
  day by day (steps, the threshold across when it comes near), the next 30
  days and your own entries: add, remove, set the threshold. Kept with the
  server's settings, else calendar.toml; the demo writes only a file
  `FINANCE_DESKTOP_CALENDAR` names (budgets likewise), never your own.
- **Banks:** the tiles, a banner when an export is stale, each bank's
  accounts and pockets, the currency mix, cash over time, net cashflow per
  month (in up, out down), and what you're owed (deposits, the partner,
  reimbursements; the same card Overview's tile opens).
- **Crypto:** two tabs. Overview: holdings, the gain (one tile, or recurring
  buys and all coins apart when coins came in from elsewhere), BTC's average
  cost, the prices and their age, value against money in, the wallets and
  the last 30 days' moves. BTC DCA (the current plan or every BTC buy): the
  edge over the average price, the position, against a lump sum, the
  months kept up, the weekly close on a log scale with your average and
  every buy as a dot sized by its amount, value against money in, bought per
  month, every buy's return today, and where you bought.

Every other page says it isn't here yet.

## Not yet

Sync (this app reads the copy the GPUI app keeps current), the search
palette, the unlock screen for a passphrase-encrypted copy (set
`FINANCE_DESKTOP_PASSPHRASE` meanwhile), the compact phone layout, the
collapsed sidebar, the accounts menu, "Saved" filters and glass's
transparent window. The web build (`nsh run --target web`) needs an `nsh` CLI
of the crates' version (0.8.1).

## How it is built

- `src/lib.rs`: the shell and its state (signals: the page, the loaded copy,
  privacy, dark, the projection's growth).
- `src/store.rs`: loading the copy off the UI thread, the budgets and the
  calendar.
- `src/theme.rs`: the GPUI app's palettes as NSH theme tokens, both modes in
  each token, so dark / light is `set_color_scheme` with no rebuild.
- `src/zoom.rs`: the zoom. Its `px` shadows NSH's in every file, so every
  length follows it; rem lengths follow the theme's `font-size` token.
- `src/ui.rs`: the GPUI app's `ui.rs` pieces (cards, labels, chips, tiles,
  sparklines, the pace bar).
- `src/charts.rs`: the charts the pages share: stacked bars (negative parts
  go down), and lines over time (fills, sized dots, a log axis drawn as ln v
  since NSH has no log scale).
- `src/filterbar.rs`: the filter bar (chips, pickers, menus), shared by
  Transactions and Spending.
- `src/fmt.rs`, `src/logo.rs`, `src/category.rs`: the GPUI app's
  formatting, logo matching and category icons, copied (they leave with the
  GPUI app).
- `src/pages/`: one file per page, as in `desktop/app/src/pages`.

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
