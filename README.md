# Anser

![NSH desktop and phone layouts with the demo household](desktop/docs/screenshots/hero.png)

<p align="center"><sub>Rust · NSH · SQLite · coded primarily with <a href="https://www.anthropic.com/claude">Claude Opus 5.5</a> via <a href="https://claude.com/claude-code">Claude Code</a>, with <a href="https://x.ai/grok">Grok</a> and Astra via Codex</sub></p>

A private, local-first personal-finance app. It brings bank accounts and
cards (N26, HSBC, Revolut, Mox, plus any bank through a format definition;
European banks can also send their rows themselves),
brokers (Interactive Brokers, HSBC FlexInvest) and crypto (Binance, OKX, a
Trezor cold wallet) into one net-worth view in your base currency, with
spending, budgets, subscriptions, travel, cash flow and investment pages on
top.

It runs on a server you own (any Linux box: a Raspberry Pi, a home server, a
small VPS) and on your own devices:

- **`anser-server`**, the server: one SQLite database per user, ingest of
  exported statements, read-only API syncs, the valuation model, an HTTP API
  on `127.0.0.1:8787` published to the tailnet with `tailscale serve`. The
  small headless build, for a server like a Pi: no GUI libraries needed.
- **`anser`**, the native [NSH](https://github.com/longbridge/nsh) app: opens instantly from a
  local replica, works offline, syncs in the background. It includes the
  whole server: `anser server <cmd>` is `anser-server <cmd>`, so one binary
  is enough on a desktop.
- **The web app**: the same pages compiled to WebAssembly and served by
  `anser-server`, with a compact layout for phones.

The only outbound calls are read-only: exchange and broker APIs, IBKR's Flex
Web Service, Enable Banking for the banks you connect, frankfurter.dev for FX
and Yahoo Finance for closes. One thing is written, and only when you do it:
an expense you add, change or delete on the Shared page goes to your own
[led](https://github.com/lucianosrp/led) server. Nothing is uploaded anywhere
else.

## Install

The Linux desktop release requires GTK 4.14 or newer. Install the latest GitHub release with

```bash
curl -fsSL https://raw.githubusercontent.com/lucianosrp/anser/main/install.sh | sh
```

That puts `anser` in `~/.local/bin` (x86_64) and a launcher entry: one
binary, with the server built in. No sudo. Checksums are verified against
`SHA256SUMS`. The app can talk to a server elsewhere (your tailnet), or run
one itself on this machine (`anser server serve`, data in
`~/.local/share/anser-server`).

For a box without a screen (a Raspberry Pi, a home server, a VPS), `--server`
installs the small headless `anser-server` instead; it is the default on
aarch64. Same commands as `anser server`.

```bash
curl -fsSL https://raw.githubusercontent.com/lucianosrp/anser/main/install.sh | sh -s -- --server   # anser-server (x86_64 or aarch64)
ANSER_VERSION=v0.1.0 sh install.sh --server     # a specific tag
```

`INSTALL_DIR` overrides `~/.local/bin`. The server binary is not started for
you; next steps are in [DEPLOY.md](DEPLOY.md). To build from this checkout
instead, see [Getting started](#getting-started).

## Trademarks

The names and logos of banks, brokers, exchanges, coins, merchants and
products shown in the app belong to their owners. This project is not
affiliated with, endorsed or sponsored by any of them. A logo only identifies
where a user's own data comes from. The logos are SVG paths from
[Simple Icons](https://simpleicons.org) (CC0); that license covers the paths
only, not any trademark rights (see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). If you are a brand owner and
want a logo removed, open an issue and it goes. Logos can be switched off in
Settings (`logos = false` in `theme.toml`).

## Disclaimer

This is a personal record-keeping tool. It is not financial, tax, investment
or legal advice. Check its numbers against your statements. It is provided
"as is", without warranty of any kind (see [LICENSE](LICENSE)).

It is read-only with respect to money: it never places trades, moves funds or
pays anyone. API keys are tested by the server and a key that can trade,
withdraw or transfer is refused. You are responsible for your API keys and
your data.

## Architecture

The shared Rust workspace lives in `desktop/`. The NSH client has its own Cargo workspace and lockfile in `desktop/nsh-app/`.

| Crate | Package | What |
|---|---|---|
| `engine/` | `anser-engine` | The store (SQLite schema and migrations), file parsers and ingest, categorization, valuation views, the export bundle, fetchers, encrypted archives, the demo household. UI-free, HTTP-free |
| `server/` | `anser-server` (binary `anser-server`) | HTTP API, background sync, accounts and pairing, the secrets store, backups, push, hosting the web app, the CLI (`anser_server::cli`, also `anser server`), the `/mcp` endpoint and its keys |
| `core/` | `anser-core` | The client side, UI-free: replica cache and sync, ledger, search, budgets, recurring payments, travel, the encrypted local copy |
| [`nsh-app/`](desktop/nsh-app/README.md) | `anser-nsh` | NSH pages for native desktop and web. The Linux release installs the native binary as `anser`. |

```
anser-server (server)  ── ingest, rules, syncs, valuation; one anser.db per user
  ├─ GET /api/export.json   every view's computed numbers (the bundle)
  ├─ GET /api/ledger.json   every ledger row (the web app)
  └─ GET /api/db.sqlite     a consistent snapshot of the user's anser.db
        │  background sync over the tailnet
        ▼
anser  ── local replica (optionally encrypted), works offline
web app          ── the same pages in a browser tab, served at /
```

Raw rows (transactions, card purchases, crypto events, trades) come from the
database snapshot; anything that needs the valuation model (net worth,
investments, costs) comes from the bundle, so the clients never
reimplement it. Details: [desktop/README.md](desktop/README.md) (the app,
every page) and [desktop/server/README.md](desktop/server/README.md) (the
server, its API and CLI).

## Data sources and keys

<!-- sources:begin -->
| Source | Kind | What you give it |
|---|---|---|
| N26 | bank account | exported file: CSV |
| HSBC credit card | credit card | exported file: CSV or monthly PDF |
| HSBC | bank account | exported file: CSV |
| Mox | bank account | exported file: monthly PDF |
| HSBC unit trust (SMS) | fund orders | exported file: XML backup of text messages |
| Revolut (GBP, legacy) | bank account | exported file: CSV (old layout) |
| Revolut | bank account | exported file: CSV, Excel or PDF |
| Revolut (BTC ledger) | crypto wallet | exported file: CSV (old BTC ledger) |
| Trezor (cold wallet) | crypto wallet | exported file: CSV |
| Monzo | bank account | exported file: CSV |
| Barclays | bank account | exported file: CSV |
| Binance | exchange | signed read-only API: key + secret |
| OKX | exchange | signed read-only API: key + secret + passphrase |
| Interactive Brokers | broker | Flex Web Service (a reporting token, cannot trade): token + query id |
| Shared expenses (led) | shared expenses | your personal link; read, and written only by what you add on the Shared page |
<!-- sources:end -->

Anything else with a table-shaped export: a format definition (TOML), from
the Upload page's *Map columns…*, see [desktop/docs/formats.md](desktop/docs/formats.md).
Files need no setup: drop them on the Upload page or into `transactions/`.
Step by step, per source: [desktop/README.md](desktop/README.md#supported-sources).
(Generated from the catalog; `ANSER_BLESS_DOCS=1 cargo test -p anser-engine --test catalog_docs` rewrites it.)

European banks can be connected instead of exporting files: through
[Enable Banking](https://enablebanking.com), a licensed open-banking service,
free for your own accounts. You register there yourself (Anser ships no key),
approve each bank at the bank, and renew that every six months at most. Anser
asks it for balances and transactions only, never for a payment. The setup
wizard and Settings, Data sources walk through it. Rows you imported from a
file before stay, and none is counted twice.

Keys are entered in the app (Settings, Data sources), tested by the server
(a key that can trade, withdraw or transfer is refused) and stored in an
encrypted secrets store; `.env` (see `.env.example`) still works as a
fallback. Ingest is idempotent: files are recognized by their content, rows
deduped by a natural key, so re-exports and overlapping files add nothing.
Two identical payments in one file are two rows. When a fix makes a parser
find more in a file, the files it had read are read again, once.

## Valuation

- **History**: a monthly balance sheet from reported bank balances, crypto
  at month-end closes and investments at cost or marked to a proxy, all in
  the base currency at monthly FX.
- **Now**: live exchange balances and tickers, broker cash and positions;
  per holding the best mark wins: broker mark > index-proxy estimate > cost
  basis. Money owed to you (deposits held, a shared expense group's
  balance, a partner's share of bills) counts in net worth.
- **Offline**, everything falls back to the last snapshot with a stale
  badge. Pages never fail on a network error.

## Household, security, demo

- **Several users on one server.** Each account has its own data tree,
  database, sources and keys; nobody reads anyone else's data through the
  app or the API, admins included. Devices join with a one-time pairing
  code; invites make new accounts.
- **Encryption.** API keys in an encrypted store on the server; nightly
  backups as encrypted `.anser` archives (age, sealed to a key only your
  laptop holds); an optional encrypted local copy on the desktop.
- **Just try it.** A made-up household (generated, deterministic, no real
  data) that every page can show: *Just try it* in the app, or `?demo=1` in
  the browser. All screenshots come from it.

## Getting started

From a checkout (or skip this and [install a release](#install)):

You need a recent stable Rust (1.97 or newer) and, on Linux, the system
packages GTK 4 and the keyring build against (Debian/Ubuntu names):

```bash
sudo apt-get install -y --no-install-recommends \
  pkg-config libgtk-4-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libvulkan-dev libfontconfig-dev libfreetype-dev libx11-xcb-dev \
  libxcb1-dev libxcb-xkb-dev libasound2-dev libdbus-1-dev libssl-dev \
  libzstd-dev poppler-utils
```

`poppler-utils` is for reading PDF statements (it is also what the server
needs at run time). The GUI libraries matter only for `anser`.

```bash
cd desktop
cargo build --release -p anser-server            # the headless server
ANSER_HOME=~/.local/share/anser-server target/release/anser-server serve   # http://127.0.0.1:8787 (the default home outside a checkout)
cargo run --locked --release --manifest-path nsh-app/Cargo.toml -- --demo
scripts/install.sh                                  # or install it for this user (launcher + icon)
```

From a checkout, `ANSER_HOME` defaults to the repo root (`data/`,
`transactions/` and `.env` there, all gitignored). On first start the app
opens a setup wizard: where the data lives, your account, currency, sources.

The web app needs NSH 0.11.0 with the web component, `rustup target add wasm32-unknown-unknown`, the matching
`wasm-bindgen-cli`, then `desktop/scripts/build-web.sh --install URL` (or the
Doctor page's *Install web app on the server*).

## Commands (`anser-server`, or `anser server`)

The desktop app includes the server: every command below also runs as
`anser server <cmd>` (`anser server serve`, `anser server stats`, …).
`anser-server` is the same CLI without the GUI, for a headless server.

```bash
anser-server serve [--bind HOST:PORT]     # the API and the web app
anser-server --version                    # the build's version (anser --version too)
anser-server ingest | categorize [--reset --yes-replace-rules] | stats | report [--from --to] | txns | override
anser-server sync | fetch-crypto [--exchange binance|okx|ibkr|all] | fetch-fx | refresh-prices
anser-server backup [--keep N]            # online db copy -> data/backups/ (+ an encrypted archive)
anser-server export | import | verify     # encrypted .anser archives
anser-server pair | user … | auth … | secrets …   # devices, household, auth mode, keys
anser-server push [--remote URL] | install-webapp --dir DIR --server URL
```

The full table, with every flag and environment variable:
[desktop/server/README.md](desktop/server/README.md#commands).

## Tests

```bash
cd desktop
cargo test --workspace                                             # shared code and server
ANSER_PARITY_DIR=$PWD/../data/parity cargo test --workspace      # + the optional private golden tests
cargo test --locked --manifest-path nsh-app/Cargo.toml
cargo check --locked --manifest-path nsh-app/Cargo.toml --lib --target wasm32-unknown-unknown
```

Tests that need personal data read `$ANSER_PARITY_DIR` (a gitignored
snapshot: a production database, its exports, frozen goldens) and skip cleanly
without it. They pin one install's output byte for byte (the export bundle,
what the app computes from the replica) across every change. Everything
else runs on synthetic data. See
[desktop/server/README.md](desktop/server/README.md) for the list.

## Demo

Run `anser --demo` or open `/app/?demo=1` on your server. Use this synthetic
household for all screenshots. The [client guide](desktop/nsh-app/README.md)
covers the pages, keyboard shortcuts and differences between desktop and web.

## Deploy

`scripts/deploy.sh` ships committed `main` to your server (the ssh
target comes from `ANSER_HOST` or the gitignored `scripts/deploy.local`).
A `v*` tag on HEAD installs `anser-server` and the web app from the GitHub
Release; otherwise it builds on the server (`--build` forces that). Then it
backs the database up, restarts the systemd user unit and checks `/healthz`.
A `v*` tag attaches linux `anser-server` (x86_64 and aarch64), `anser`
and the web app to a GitHub Release ([DEPLOY.md](DEPLOY.md#releases)).
Units, household setup, backups and restores: [DEPLOY.md](DEPLOY.md).

## MCP

An AI assistant can read your finances through MCP: eight read-only tools
(`summary` to start, then `trend`, `breakdown`, `transactions`, `recurring`,
`holdings`, `performance`, `activity`), the same data and the same numbers as
the pages. Nothing in it writes, places a trade or moves money.

- **Over HTTP**, from Claude Code, Claude Desktop, Cursor or Codex: the
  server's `/mcp` endpoint, off until you switch it on, opened only by an
  MCP key (a token that works on `/mcp` and nowhere else), and published like
  everything else here: on your tailnet only. Setup:
  [DEPLOY.md](DEPLOY.md#mcp-for-an-assistant).
- **Over stdio**: `anser-server mcp [--user NAME|ID]`, for a client that
  starts it on the server's own shell. No key, no switch.

The tools, the key API and the checks are in
[desktop/server/README.md](desktop/server/README.md#mcp).

## Privacy

`transactions/` (statements), `data/` (databases, backups), `.env` (keys)
and `knowledge/*` (notes about your finances) are gitignored and
never committed. Every API credential is read-only; nothing in this app can
place a trade or move money. The sync endpoints serve the whole database, so
the server stays on the tailnet, never on the public internet.

## Built with

Written in Rust on [NSH](https://github.com/longbridge/nsh), with SQLite, age and XChaCha20-Poly1305.
The project has been coded primarily by
[Claude Opus 5.5](https://www.anthropic.com/claude) (Anthropic) through
[Claude Code](https://claude.com/claude-code), with
[Grok](https://x.ai/grok) (xAI) building parts of it (the first-load
warm-up, the Mox statement parser, the release workflow), directed and
reviewed by its owner. OpenAI’s Astra via Codex contributed to replica sync,
web startup, server caching and the NSH 0.10.1 upgrade.

## The name

*Anser* is Latin for goose. Rome kept sacred geese on the Capitol by the
temple of Juno Moneta, and by tradition their honking woke the city to a
night attack in 390 BC. Rome's mint later stood in that temple, which gave
us the words *money* and *mint*. The app does what the geese did: it watches
over the money and raises the alarm, and never touches it.

Before it had a name the app was plain "finance", and an install from then
moves over by itself on its first start under the new one: the
`FINANCE_*` variables still count (as `ANSER_*`), the folders and each
`finance.db` take their new names, a token saved in the keyring, a browser
signed in, an encrypted local copy and every `.finance` archive and backup
still work. [DEPLOY.md](DEPLOY.md#upgrading-from-before-the-rename) has the
list. The code keeps the old names in one place, `core/src/legacy.rs`.

## License

[MIT](LICENSE). Third-party components keep their own licenses:
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
