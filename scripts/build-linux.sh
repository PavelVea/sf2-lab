#!/usr/bin/env bash
set -euo pipefail
command -v cargo >/dev/null || { echo "Install Rust from https://rustup.rs/" >&2; exit 1; }
tar -xzf .github/ci/sources-0.4.3.tar.gz
cargo test --release
cargo build --release
echo "Built target/release/sf2lab-studio and sf2lab"
