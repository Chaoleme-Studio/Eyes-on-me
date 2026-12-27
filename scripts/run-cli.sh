#!/usr/bin/env bash
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec cargo run -p eyes-on-me-cli --manifest-path "$ROOT_DIR/Cargo.toml" -- "$@"
