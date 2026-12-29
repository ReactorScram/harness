#!/usr/bin/env bash

set -euo pipefail

shellcheck scripts/*bash
cargo fmt
cargo clippy --all-targets
cargo test
mkdir -p untracked
cargo install cargo-llvm-cov
cargo llvm-cov --lcov --output-path untracked/lcov.info
cargo binstall cargo-crap
cargo crap --top 10 --lcov untracked/lcov.info --format markdown | tee untracked/crap.md
