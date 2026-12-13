#!/usr/bin/env bash
# Rebuild the browser playground artifact: compiles the Ferrobol library to
# wasm32-unknown-unknown and refreshes docs/ferrobol.wasm (used by
# docs/playground.html). CI warns when the committed artifact drifts from a
# fresh build; run this after touching wasm_api.rs, vm.rs, or the frontend.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --target wasm32-unknown-unknown --no-default-features
cp target/wasm32-unknown-unknown/release/ferrobol.wasm docs/ferrobol.wasm
ls -la docs/ferrobol.wasm
echo "docs/ferrobol.wasm rebuilt — commit it"
