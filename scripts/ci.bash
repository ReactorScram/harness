#!/usr/bin/env bash

set -euo pipefail

cargo fmt
cargo clippy --all-targets
cargo test
mkdir -p untracked
cargo llvm-cov --lcov --output-path untracked/lcov.info
cargo crap --lcov untracked/lcov.info
