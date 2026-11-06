#!/bin/sh
# Everything the SDK's CI checks, as a contributor runs it: formatting, clippy natively and for
# wasm32-wasip1, the docs with warnings denied, the tests natively and in the sandbox, the example
# game's own tests, and the documentation's links. It takes `jamfox` from PATH, and builds with the
# Rust that jamfox ships, so it needs nothing else installed.
set -eu
cd "$(dirname "$0")"

env=$(jamfox toolchain env)
eval "$env"

cargo fmt --check
(cd example && cargo fmt --check)
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --lib --target wasm32-wasip1 --locked -- -D warnings
(cd example && cargo clippy --workspace --all-targets --locked -- -D warnings)
RUSTDOCFLAGS=-Dwarnings cargo doc --no-deps --locked

cargo test --locked
# The library's tests again, built for wasm32-wasip1 and run in the sandbox by `jamfox exec`,
# because the codec only ever runs there, where usize is 32 bits.
CARGO_TARGET_WASM32_WASIP1_RUNNER="jamfox exec" cargo test --locked --target wasm32-wasip1 --lib
jamfox test example

./check-links.sh
