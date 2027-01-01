#!/usr/bin/env bash

set -euo pipefail

# Check on all scripts

shellcheck scripts/*bash
jq < package.json > /dev/null
uv run yamllint .github/workflows/*.yml .github/*.yml
pnpx prettier --check .github/workflows/*.yml .github/*.yml

# Work on Rust code

cargo fmt --check
nice cargo clippy --all-targets
nice cargo test
mkdir -p untracked
nice cargo install cargo-llvm-cov
nice cargo llvm-cov --lcov --output-path untracked/lcov.info
cargo binstall cargo-crap
nice cargo crap --top 10 --lcov untracked/lcov.info --format markdown | tee untracked/crap.md
