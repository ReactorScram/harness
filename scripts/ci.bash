#!/usr/bin/env bash

set -euo pipefail

cargo install cargo-llvm-cov
cargo binstall cargo-crap

shellcheck scripts/*bash
cargo fmt
cargo clippy --all-targets
cargo test
mkdir -p untracked
cargo llvm-cov --lcov --output-path untracked/lcov.info
cargo crap --lcov untracked/lcov.info
