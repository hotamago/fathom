#!/usr/bin/env bash
# Everything CI runs. Stops at the first error.
set -euo pipefail
cd "$(dirname "$0")/.."
step() { printf '\n== %s\n' "$*"; }

step "cargo fmt";    cargo fmt --all --check
step "cargo clippy"; cargo clippy --workspace --all-targets --locked -- -D warnings
step "cargo test";   cargo test --workspace --locked --quiet
step "extension";    cd extension; [ -d node_modules ] || npm ci --no-audit --no-fund; npm run --silent ci; cd ..
step "generated files"
node extension/tools/gen-schema.mjs >/dev/null
git diff --exit-code -- extension/data/schemas docs/SETTINGS.md
if command -v xgettext >/dev/null; then step "translations"; scripts/update-po.sh --check; fi
if command -v shellcheck >/dev/null; then step "shellcheck"; shellcheck -S warning scripts/*.sh extension/tools/headless/*.sh; fi
echo; echo "all checks passed"
