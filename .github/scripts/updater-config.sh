#!/usr/bin/env bash
# The runtime updater public key is embedded in the binary at compile time.
# All desktop compilation/bundling stages must use the same key decision.
set -euo pipefail

base=${1:?base Tauri config JSON required}
mode=${2:?compile or bundle required}
case "$mode" in
  compile|bundle) ;;
  *) echo "Expected compile or bundle." >&2; exit 1 ;;
esac

case "${UPDATER_ENABLED:-false}" in
  false)
    jq -c '.' <<<"$base"
    ;;
  true)
    if [ -z "${UPDATER_PUBKEY:-}" ]; then
      echo "Updater signing is enabled but the updater public key is unavailable." >&2
      exit 1
    fi
    if [ "$mode" = bundle ]; then
      jq -c --arg key "$UPDATER_PUBKEY" \
        '. * {bundle: {createUpdaterArtifacts: true}, plugins: {updater: {pubkey: $key}}}' <<<"$base"
    else
      jq -c --arg key "$UPDATER_PUBKEY" \
        '. * {plugins: {updater: {pubkey: $key}}}' <<<"$base"
    fi
    ;;
  *) echo "Invalid updater signing decision." >&2; exit 1 ;;
esac
