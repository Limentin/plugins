#!/bin/sh
# What must pass before a push. CI runs the same script. The last test needs the Python package
# grpcio, and the engine next to this folder, built with `cargo build --release`. PYTHON says which
# Python to use.
set -e
cd "$(dirname "$0")"
cmp kit/wit/plugin.wit ../engine/crates/plugin-host/wit/plugin.wit ||
  { echo "the kit and the engine have a different plugin.wit"; exit 1; }
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
./build.sh
"${PYTHON:-python3}" test/end_to_end.py
