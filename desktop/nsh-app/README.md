# anser-nsh: Anser on NSH

The desktop app's pages, ported from the GPUI app (`desktop/app`) to
[NSH](https://nsh.dev) (Longbridge's native UI framework: GTK 4 on Linux,
AppKit on macOS, Win32 on Windows, real HTML on the web) one page at a time.
The GPUI app keeps shipping until this one has every page; then the `anser`
binary switches over.

It reads the same data as the GPUI app: the local replica that app syncs
(`anser_core::cache`), with the same `anser-core` logic, and the same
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
  light, both saved to theme.toml), and the theme: every built-in palette in
  both modes and a hex accent.
- **Overview, complete:** the hero (net worth, its changes, the allocation, the
  3-year chart with its hover), the Cash / Investments / Crypto / Owed / Home
  tiles with sparklines and ⓘ explainers, Runway / Savings rate / Cash drag /
  Budgets / Next 30 days, the year in review card, the projection (its three
  growth choices, milestones and chart) and the latest activity with the
  bundled logos.

Every other page says it isn't here yet.

## Not yet

Sync (this app reads the copy the GPUI app keeps current), the search
palette, the unlock screen for a passphrase-encrypted copy (set
`ANSER_DESKTOP_PASSPHRASE` meanwhile), the compact phone layout, the
collapsed sidebar, the accounts menu, matugen / Omarchy accents and glass's
transparent window. The web build (`nsh run --target web`) needs an `nsh` CLI
of the crates' version (0.10.1).

## How it is built

- `src/lib.rs`: the shell and its state (signals: the page, the loaded copy,
  privacy, dark, the projection's growth).
- `src/store.rs`: loading the copy off the UI thread, the budgets and the
  calendar.
- `src/theme.rs`: the GPUI app's palettes as NSH theme tokens, both modes in
  each token, so dark / light is `set_color_scheme` with no rebuild.
- `src/ui.rs`: the GPUI app's `ui.rs` pieces (cards, labels, chips, tiles,
  sparklines, the pace bar).
- `src/fmt.rs`, `src/logo.rs`: the GPUI app's formatting and logo matching,
  copied (they leave with the GPUI app).
- `src/pages/`: one file per page, as in `desktop/app/src/pages`.

NSH notes worth knowing:

- `set_tokens` lands after the first build. Colors read while building
  must be inside a `dynamic` (the shell is), or they keep NSH's defaults.
- Since 0.7 the root returns an `app_window()`; without it no window shows.
- `font_weight` isn't reactive; colors and sizes take closures.
- A plot's tooltip *slot* is a JS-side name. From Rust, the hovered row goes
  to a readout above the chart (`on_hover_change`).

### NSH 0.10.1

Keep the CLI and crates on the same release. Check with `nsh --version`
and `cargo test --locked`. The [0.10 release notes](https://github.com/longbridge/nsh/releases/tag/v0.10.0)
cover linked signals, async computed values and loading boundaries. These
are worth evaluating for dependent filters and slow page loads. The
[0.10.1 patch](https://github.com/longbridge/nsh/releases/tag/v0.10.1)
keeps the 0.10 API.
