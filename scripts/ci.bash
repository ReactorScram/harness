#!/usr/bin/env bash

set -euo pipefail

shellcheck scripts/*bash
uvx yamllint .github/workflows/*.yml .github/*.yml
cargo fmt
nice cargo clippy --all-targets
nice cargo test
mkdir -p untracked
nice cargo install cargo-llvm-cov
nice cargo llvm-cov --lcov --output-path untracked/lcov.info
cargo binstall cargo-crap
nice cargo crap --top 10 --lcov untracked/lcov.info --format markdown | tee untracked/crap.md
