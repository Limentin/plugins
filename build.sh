#!/bin/sh
# Builds every plugin into target/wasm32-wasip2/release/<name>.wasm.
set -e
cd "$(dirname "$0")"
cargo build --release --locked --target wasm32-wasip2
ls -l target/wasm32-wasip2/release/*.wasm
