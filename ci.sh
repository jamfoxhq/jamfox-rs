#!/bin/sh
# Everything the SDK's CI checks, as a contributor runs it: formatting, clippy natively and for
# wasm32-wasip1, the docs with warnings denied, the tests natively and in the sandbox, the example
# game's own tests, the test games' (tests/answers, tests/timers, tests/chunks and tests/players), the reference in docs/ built as a release builds it, and the documentation's
# links. It takes `jamfox` from PATH, and builds with the Rust that jamfox ships; the reference
# needs Node 24 and npm on PATH too.
set -eu
cd "$(dirname "$0")"

env=$(jamfox toolchain env)
eval "$env"

cargo fmt --check
(cd example && cargo fmt --check)
(cd tests/answers && cargo fmt --check)
(cd tests/timers && cargo fmt --check)
(cd tests/chunks && cargo fmt --check)
(cd tests/players && cargo fmt --check)
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --lib --target wasm32-wasip1 --locked -- -D warnings
(cd example && cargo clippy --workspace --all-targets --locked -- -D warnings)
(cd tests/answers && cargo clippy --workspace --all-targets --locked -- -D warnings)
(cd tests/timers && cargo clippy --workspace --all-targets --locked -- -D warnings)
(cd tests/chunks && cargo clippy --workspace --all-targets --locked -- -D warnings)
(cd tests/players && cargo clippy --workspace --all-targets --locked -- -D warnings)
RUSTDOCFLAGS=-Dwarnings cargo doc --no-deps --locked

cargo test --locked
# The library's tests again, built for wasm32-wasip1 and run in the sandbox by `jamfox exec`,
# because the codec only ever runs there, where usize is 32 bits.
CARGO_TARGET_WASM32_WASIP1_RUNNER="jamfox exec" cargo test --locked --target wasm32-wasip1 --lib
jamfox test example
# What a page and a sending actor hear of a command, which only the runtime's worlds can show.
jamfox test tests/answers
# How a repeating timer keeps its rhythm across evictions and crashes, which only the runtime's
# worlds can show.
jamfox test tests/timers
# The recipe of a large value in chunked rows: a restart restores the value, and a change to one
# byte writes one row.
jamfox test tests/chunks
# Who a player is: the profile they connect with, which a connection keeps for every actor it
# reaches, and which a new instance's start lists with them, which only the runtime's worlds can
# show.
jamfox test tests/players

# The reference's samples are compiled by `cargo test` above, as doctests (src/reference.rs). Its
# build fails on a page that breaks the docs kit's rules, and is made at the base a release's is.
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
(
  cd docs
  npm ci --no-audit --no-fund
  ASTRO_TELEMETRY_DISABLED=1 npx astro build --base "/rust/v$version"
)

./check-links.sh
