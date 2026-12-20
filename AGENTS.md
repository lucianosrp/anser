# Anser — notes for agents

Anser uses Rust. The server, core and engine share the `desktop/` workspace.
The native and browser UI share the separate `desktop/nsh-app/` workspace.

- **README.md**: what the app does, architecture, data sources, commands, tests.
- **desktop/README.md** (the app, page by page) and
  **desktop/server/README.md** (API, CLI, accounts, archives, tests).
- **DESIGN.md**: the UI's principles (tokens, sections, both layouts). Follow it for any page work.
- **desktop/nsh-app/README.md** covers NSH pages and platform differences.
- **DEPLOY.md**: production is your server (its ssh host is in the
  gitignored `scripts/deploy.local`). Ship with `scripts/deploy.sh`, and only
  committed `main`. Never hand-edit code on the server.
- **knowledge/**: long-term memory about the user's finances plus feature
  ideas (`knowledge/ideas/`). Read `knowledge/README.md` before analysis or
  feature work, and update the relevant file when you learn something durable.
  Everything in it except the README is gitignored. Keep it that way.

## Working

- Build and test from `desktop/`: `cargo test --workspace`; with
  `ANSER_PARITY_DIR=$PWD/../data/parity` the optional private golden tests run
  too and must stay green (they pin one install's output byte for byte).
- From `desktop/nsh-app/`, run `cargo test --locked` and
  `cargo check --lib --locked --target wasm32-unknown-unknown`.
- Build the server with `-p anser-server`. Package the web app with
  `desktop/scripts/build-web.sh`. Capture only the demo household.
- Use a pull request for main, and wait for required checks before merging.

## Rules

- Personal data (`transactions/`, `data/`, `.env`,
  `knowledge/*`) never goes into git, nor anything derived from it (goldens,
  fixtures, screenshots, docs with real amounts or names).
- The laptop `data/anser.db` is a dev copy and may lag prod. For analysis,
  pull a snapshot: run `cd ~/anser && ANSER_HOME=$PWD ~/.local/bin/anser-server backup` on the server, then scp it. Open it read-only.
- API keys are read-only. Nothing in this app may place trades or move money.
- Pages must never 500: fall back to cached data with a stale badge.
