#!/usr/bin/env bash
# Builds web/index.html: the wasm core (crates/web) inlined into crates/web/page.html.
# Needs: rustup target add wasm32-unknown-unknown
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --target wasm32-unknown-unknown -p infinite-web
mkdir -p web
python3 - <<'EOF'
import base64
wasm = base64.b64encode(open("target/wasm32-unknown-unknown/release/infinite_web.wasm", "rb").read()).decode()
page = open("crates/web/page.html").read()
assert page.count("__WASM__") == 1
open("web/index.html", "w").write(page.replace("__WASM__", wasm))
EOF
ls -l web/index.html
