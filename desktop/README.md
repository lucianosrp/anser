# Anser desktop and web

[Anser on NSH](nsh-app/README.md) covers the pages, shortcuts, settings and
browser limitations. The native app uses GTK 4 on Linux, AppKit on macOS and
Win32 on Windows. The browser build loads its data from the same origin.

From `desktop/` with stable Rust and the [system libraries](../README.md#getting-started) installed, run

```sh
cargo run --manifest-path nsh-app/Cargo.toml --locked -- --demo
cargo test --manifest-path nsh-app/Cargo.toml --locked
cargo test --workspace --locked
```

Omit `--demo` to open your own profile. The release executable is `anser`.
Use `scripts/install.sh` for a local Linux install. See the [server guide](server/README.md)
for accounts, backups and the API. See [deployment](../DEPLOY.md#the-web-app)
for the browser build. The [v0.1.5 guide](https://github.com/lucianosrp/anser/blob/v0.1.5/desktop/README.md) documents the final legacy GPUI release.

## Replica sync

The desktop client checks download limits and runs SQLite `quick_check`
on new snapshots before replacing the local copy. Unchanged databases skip
the transfer. The export still refreshes so live values and settings stay
current. Sync stages the files in the profile directory, encrypted when
the vault is enabled. If the process stops after publishing the staged
directory, the next read finishes the pending replacements.

## Measuring startup with the demo household

From `desktop/`, run `cargo run -p anser-server --example demo_startup`.
The first pass and five repeats load the replica and compute trips and
recurring payments. The OS may already have the files in memory. Rendering
and network time are excluded. On Linux the example also reports peak
resident memory including demo generation. Compare the same build profile
on the same machine.

## Hero banner

Capture the demo at `/?demo=1` and `/app/?demo=1` in dark mode. Save the
1440 × 940 and 390 × 844 views at twice the pixel density in
`target/shots/raw/` as `overview-dark.png` and `overview-phone.png`.
Open `shots/hero.html` at 1280 × 360 with the same pixel density and save
the rendered page as `docs/screenshots/hero.png`.

## Importing statements and connecting sources

<!-- sources-howto:begin -->
### N26

Format: CSV.

1. Sign in to N26 on the web (app.n26.com). The CSV export is not in the phone app.
2. Open Home, then your account (or a Space), then Downloads.
3. Choose Account Activity (CSV) and pick the start and end dates.
4. Download the file and upload it here.

One file per account or Space. Overlapping exports are de-duplicated.

Official guide: <https://support.n26.com/en-eu/fixing-an-issue/payments-and-transfers/how-to-export-a-list-of-my-transactions>

### HSBC credit card

Format: CSV or monthly PDF.

1. Sign in to HSBC Hong Kong online banking and open the credit card.
2. For a CSV: open the transaction history, then Download, and pick CSV.
3. For a PDF: open the e-Statements, then download each month's statement.
4. Upload the files here. Both kinds can be mixed.

A card is kept out of balances and net worth. A purchase in both a CSV and a statement is counted once.

### HSBC

Format: CSV.

1. Sign in to HSBC Hong Kong online banking.
2. Open the account, then its transaction history.
3. Choose Download, pick the period and the CSV format.
4. Keep the file name HSBC gives it (TransactionHistory...) and upload it here.

The current account, in HKD, with its balance column. Overlapping exports are de-duplicated. HSBC's separate list of FPS transfers (Transaction date, Description, Billing amount, Billing currency) is read too, for the full names of those payments only: it books nothing.

### Mox

Format: monthly PDF.

1. Open the Mox app and go to your account.
2. Open Statements (or Documents).
3. Download each month's statement PDF.
4. Upload the PDFs here.

One statement covers every pocket (HKD, USD, ...). Overlapping months are de-duplicated. Mox has no CSV export.

### HSBC unit trust (SMS)

Format: XML backup of text messages.

1. HSBC has no export for FlexInvest orders. The text messages it sends for each one are the record.
2. On an Android phone, install SMS Backup & Restore.
3. In it, choose Set up a backup, keep Messages ticked, and run Back up now to the phone's storage.
4. Copy the XML file it makes (sms-YYYYMMDD....xml) to this computer and upload it here.

Reads the messages that read like 12.345 UNITS U50004 SUBSCRIBED AT HKD 20.1234 PER UNIT. P123456 (also REDEEMED, SWITCHED IN and OUT). Other messages are ignored; overlapping backups add nothing.

Official guide: <https://play.google.com/store/apps/details?id=com.riteshsahu.SMSBackupRestore>

### Revolut (GBP, legacy)

Format: CSV (old layout).

1. This is the older Revolut statement layout (columns Paid Out and Paid In, dates like 3 Jan 2021), from the app's old statement export.
2. Revolut no longer offers it: use it only for a file you already have.
3. Put revolut and gbp in the file name (revolut-gbp-2021.csv): the file is recognised by its name.

The GBP account only. Newer statements use the Revolut source.

### Revolut

Format: CSV, Excel or PDF.

1. Open the Revolut app and the account (the currency) you want from Home.
2. Tap More, then Statement.
3. Choose Excel, CSV or PDF, pick the period, and tap Get statement.
4. Upload the file here (a CSV, an Excel workbook or a PDF; Revolut names it account-statement...).

One file per currency account. Pending and reverted rows are skipped; overlapping exports (CSV, Excel or PDF) are de-duplicated (a PDF's rows match the CSV's by amount and balance, not by description), a vault statement's rows go to a separate Savings account, and rows the legacy GBP statement already holds are skipped.

### Revolut (BTC ledger)

Format: CSV (old BTC ledger).

1. This is Revolut's old Bitcoin ledger export (columns Paid Out (BTC), Paid In (BTC), Balance (BTC)).
2. Revolut no longer offers it: use it only for a file you already have.
3. Upload the file as it is, or put revolut and btc in its name.

Bitcoin bought and sold in Revolut, as crypto events rather than bank rows.

### Trezor (cold wallet)

Format: CSV.

1. Open Trezor Suite and pick the Bitcoin account.
2. On its Transactions section, open the three dots menu.
3. Choose Export as CSV and save the file.
4. Repeat for each account, then upload the files here.

One file per account. Overlapping exports are de-duplicated.

### Monzo

Format: CSV.

1. Open the Monzo app and go to the Account tab.
2. Tap Statements and documents (on some versions: the three dots under your card, then Bank statements).
3. Pick the date range and the CSV format.
4. Save the file and upload it here.

Monzo's own export has no balance column; the balance is worked out from the amounts. Overlapping exports are de-duplicated by transaction ID.

### Barclays

Format: CSV.

1. Sign in to Barclays online banking.
2. Open the account and choose Export (or Download transactions).
3. Pick the date range and the CSV format.
4. Save the file and upload it here.

One file per account. The balance is worked out from the amounts. Overlapping exports are de-duplicated.

### Binance

1. Binance: Account, then API Management, then Create API (system generated).
2. Leave only Enable Reading ticked. Spot trading, margin, futures, withdrawals and transfers must all be off.
3. Restricting the key to your server's IP address is recommended.

Refused: any trading, withdrawal, internal or universal transfer, margin, futures or options permission.

Official guide: <https://www.binance.com/en/support/faq/360002502072>

### OKX

1. OKX: Profile, then API keys, then Create API key (for the API trading purpose).
2. Permissions: Read only. Do not tick Trade or Withdraw.
3. Set a passphrase; you'll need it here.

Refused: a key whose permissions are anything but read_only.

Official guide: <https://www.okx.com/help/how-can-i-do-api-trading>

### Interactive Brokers

1. Client Portal: Performance & Reports, then Flex Queries.
2. Create an Activity Flex Query in XML with: Trades, Open Positions, Cash Report, Net Asset Value (NAV) in Base, Cash Transactions (dividends, withholding tax). Period: last 365 days.
3. Flex Web Service Configuration: enable it and generate a token.
4. Paste the token and the query's ID here.

Refused: nothing: a Flex token is reporting-only by design; the test checks the statement and the sections in it.

Official guide: <https://www.ibkrguides.com/clientportal/performanceandstatements/flex.htm>

### Shared expenses (led)

1. led is a small app for expenses shared with others, on your own server. A Tricount can be brought into it and is followed from then on.
2. Open led's settings and copy your personal link (or use the one your invitation printed).
3. Paste it here. Your groups then have a page of their own, Shared, and what they owe you shows in Owed to you. Both are read again every half hour.

Refused: nothing: the link is you in led. Anser reads with it, and changes only the expenses you add, change or delete on the Shared page.

Official guide: <https://github.com/lucianosrp/led/tree/main/server>
<!-- sources-howto:end -->
