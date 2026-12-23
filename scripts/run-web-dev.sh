#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [ ! -d "$ROOT_DIR/src/web/node_modules" ]; then
  (
    cd "$ROOT_DIR/src/web"
    pnpm install
  )
fi

cd "$ROOT_DIR/src/web"
exec pnpm dev
