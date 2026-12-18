#!/usr/bin/env bash
# Local CI: format, lint with warnings as errors, test. The one check every change must pass.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
