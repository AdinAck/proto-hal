#!/bin/bash

set -euxo pipefail

cargo build --all-features
cargo clippy -- --deny warnings
cargo test
# RUSTDOCFLAGS='--deny warnings' cargo doc --no-deps
