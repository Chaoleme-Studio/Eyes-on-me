#!/usr/bin/env bash
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$ROOT_DIR/DB"
export EYES_ON_ME_HOST="${EYES_ON_ME_HOST:-127.0.0.1}"
export EYES_ON_ME_PORT="${EYES_ON_ME_PORT:-5010}"
export EYES_ON_ME_DATABASE_URL="${EYES_ON_ME_DATABASE_URL:-sqlite://$ROOT_DIR/DB/eyes-on-me.db}"
export EYES_ON_ME_MEDIA_DIR="${EYES_ON_ME_MEDIA_DIR:-$ROOT_DIR/DB/media}"
export EYES_ON_ME_WEB_DIST="${EYES_ON_ME_WEB_DIST:-$ROOT_DIR/src/web/dist}"
exec cargo run -p eyes-on-me-server --manifest-path "$ROOT_DIR/Cargo.toml"
