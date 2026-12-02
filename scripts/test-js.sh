#!/bin/sh
# Builds the WebAssembly package for Node.js and tests it, including a run of
# every W3C validate case compared with the native engine.
#
# Needs: cargo, wasm-pack (cargo install wasm-pack), node 20 or later.
set -eu
cd "$(dirname "$0")/.."

cargo run -q -p shacler-testsuite -- --cases target/validate-cases.json >/dev/null
(cd crates/shacler-js && wasm-pack build --target nodejs --out-dir pkg-node --release)
node --test crates/shacler-js/test/test.mjs
