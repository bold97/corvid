#!/usr/bin/env bash
# The checks CI runs. Run before every push; the Stop hook also runs it.
set -euo pipefail

cd "$(dirname "$0")/../.."

cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

if command -v cargo-deny >/dev/null 2>&1; then
  cargo deny check
fi
if command -v cargo-audit >/dev/null 2>&1; then
  cargo audit
fi

bash tools/dev/guard.sh
