#!/usr/bin/env bash
# Package NSH for anser-server. Usage: build-web.sh [OUT] [--install URL]
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
out="$here/target/webapp"
install_url=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --install) install_url="${2:?--install needs the server URL}"; shift 2 ;;
    -h|--help) sed -n '2p' "$0"; exit 0 ;;
    *) out="$1"; shift ;;
  esac
done

want=$(grep -A1 '^name = "wasm-bindgen"$' "$here/nsh-app/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)
if [[ -z "$have" ]]; then
  echo "wasm-bindgen not found: cargo install wasm-bindgen-cli --version $want" >&2; exit 1
fi
if [[ "$have" != "$want" ]]; then
  echo "wasm-bindgen $have, but Cargo.lock has $want: cargo install wasm-bindgen-cli --version $want" >&2; exit 1
fi
rustup target list --installed 2>/dev/null | grep -qx wasm32-unknown-unknown \
  || { echo "missing target: rustup target add wasm32-unknown-unknown" >&2; exit 1; }

[[ $(nsh --version | awk '{print $2}') == 0.11.0 ]] || { echo "NSH 0.11.0 required" >&2; exit 1; }
mkdir -p "$(dirname "$out")"
stage=$(mktemp -d "$(dirname "$out")/.nsh-build.XXXXXX")
stage=$(realpath "$stage")
trap 'rm -rf "$stage"' EXIT
(cd "$here/nsh-app" && nsh package --target web -o "$stage")
site="$stage/Anser"
# The same document serves / and /app/. All assets live under /app/.
sed -i 's|<head>|<head><base href="/app/">|' "$site/index.html"
rm -f "$site/index.html.br"
gzip -9 -c "$site/index.html" > "$site/index.html.gz"
cp "$here/nsh-app/retire-sw.js" "$site/sw.js"
test -s "$site/index.html"
if [[ -e "$out" ]]; then
  [[ -f "$out/index.html" || -z $(ls -A "$out") ]] || { echo "Unexpected output directory" >&2; exit 1; }
  mv "$out" "$stage/previous"
fi
mv "$site" "$out" || { mv "$stage/previous" "$out"; exit 1; }

if [[ -n "$install_url" ]]; then
  # anser-server, not curl: it resolves *.ts.net through MagicDNS when a VPN
  # (NordVPN) answers the system DNS with tailscale's public addresses
  ( cd "$here" && cargo run -q --release -p anser-server --bin anser-server -- \
      install-webapp --dir "$out" --server "${install_url%/}" )
fi
