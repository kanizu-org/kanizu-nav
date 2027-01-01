#!/usr/bin/env sh
# Exercise both actual Vite builds without a web server or a network.
# Run npm ci first. CHROMIUM may point at a local Chromium/Chrome binary.
set -eu
cd "$(dirname "$0")/.."
if [ -z "${CHROMIUM:-}" ] && command -v chromium >/dev/null; then
    CHROMIUM=$(command -v chromium)
    export CHROMIUM
fi
if [ "${1:-}" != --no-build ]; then
    npm run build
    npm run build:demo
fi
exec node scripts/browser-smoke.mjs
