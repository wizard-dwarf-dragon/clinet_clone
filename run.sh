#!/usr/bin/env bash
# Development only: build the client, then start it. Arguments pass through to the client.
#
# The game needs nothing from this script: target/release/modernclient finds the WoW data, the
# normal maps and its settings on its own, and writes logs/latest.log and logs/errors.log itself.
# Environment variables (WOW_DATA, WOW_NORMALS, WOW_HOST, WOW_USER, WOW_PASS, ...) pass through.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
cargo build --release -p launcher
exec target/release/modernclient "$@"
