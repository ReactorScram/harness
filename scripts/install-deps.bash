#!/usr/bin/env bash
# Humans can ignore this. CI calls it to install tools.

# Install cargo-binstall
curl -L --proto '=https' --tlsv1.2 -sSf https://raw.githubusercontent.com/cargo-bins/cargo-binstall/main/install-from-binstall-release.sh | bash

# Install pnpm / pnpx
curl -fsSL https://get.pnpm.io | sh -

# Install uv
curl -LsSf https://astral.sh/uv/install.sh | sh
