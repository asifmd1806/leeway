#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
base='{"version":"0.1.999","bundle":{"macOS":{"signingIdentity":"test identity"}}}'
# This is a public-key-shaped fixture, not a real credential.
export UPDATER_PUBKEY='test public key'
export UPDATER_ENABLED=true
compile=$(bash updater-config.sh "$base" compile)
bundle=$(bash updater-config.sh "$base" bundle)
jq -e --arg key "$UPDATER_PUBKEY" '.version == "0.1.999" and .plugins.updater.pubkey == $key and .bundle.macOS.signingIdentity == "test identity" and (.bundle.createUpdaterArtifacts == null)' <<<"$compile" >/dev/null
jq -e --arg key "$UPDATER_PUBKEY" '.version == "0.1.999" and .plugins.updater.pubkey == $key and .bundle.macOS.signingIdentity == "test identity" and .bundle.createUpdaterArtifacts == true' <<<"$bundle" >/dev/null

# The macOS compile and bundle see an identical runtime updater configuration. The
# Linux/Windows single build path also gets the embedded public key and artifacts.
diff <(jq -S '.plugins.updater' <<<"$compile") <(jq -S '.plugins.updater' <<<"$bundle")
jq -e '.plugins.updater.pubkey == "test public key" and .bundle.createUpdaterArtifacts == true' \
  <<<"$(bash updater-config.sh '{"version":"0.1.999"}' bundle)" >/dev/null

# Unconfigured/source-style builds must not offer unsigned updates.
export UPDATER_ENABLED=false
jq -e '.plugins.updater == null and .bundle.createUpdaterArtifacts == null' \
  <<<"$(bash updater-config.sh "$base" compile)" >/dev/null
jq -e '.plugins.updater == null and .bundle.createUpdaterArtifacts == null' \
  <<<"$(bash updater-config.sh "$base" bundle)" >/dev/null

export UPDATER_ENABLED=true
unset UPDATER_PUBKEY
if bash updater-config.sh "$base" compile >/dev/null 2>&1; then
  echo "Missing public key was accepted at compile time" >&2
  exit 1
fi
if bash updater-config.sh "$base" bundle >/dev/null 2>&1; then
  echo "Missing public key was accepted at bundle time" >&2
  exit 1
fi
echo "Updater configuration tests passed (signed compile/bundle parity, unsigned behavior, missing key)."
