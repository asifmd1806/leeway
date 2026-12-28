#!/usr/bin/env bash
# Release-only integrity manifest for final Linux desktop installers. Never rewrites an installer or Tauri signature.
set +x
set -euo pipefail
umask 077
export LC_ALL=C

die() { printf '::error::%s\n' "$*" >&2; exit 1; }
[[ $# -eq 2 ]] || die "Usage: sign-linux-release.sh DIST VERSION"
dist=$(realpath "$1")
version=$2
[[ -d "$dist" && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "Invalid release directory or version."
cd "$dist"

# Require the actual formats produced by the Linux matrix, and cover any additional RPM that is present.
for required in "Leeway_${version}_amd64.AppImage" "Leeway_${version}_amd64.deb"; do
  [[ -f "$required" && ! -L "$required" && -s "$required" ]] || die "Missing final Linux installer: $required"
done
shopt -s nullglob
assets=(*.AppImage *.deb *.rpm)
for asset in "${assets[@]}"; do
  [[ -f "$asset" && ! -L "$asset" && -s "$asset" && "$asset" =~ ^[A-Za-z0-9._+-]+$ ]] \
    || die "Invalid Linux installer asset."
done
manifest=SHA256SUMS-linux
public=leeway-linux-release-key.asc
for file in "$manifest" "$manifest.asc" "$public"; do
  [[ ! -e "$file" && ! -L "$file" ]] || die "Linux signing output already exists: $file"
done

# All three pieces are mandatory when signing is enabled. Never silently downgrade a partial configuration.
key=${LINUX_SIGNING_PRIVATE_KEY:-}
pass=${LINUX_SIGNING_KEY_PASSPHRASE:-}
expected=${LINUX_SIGNING_FINGERPRINT:-}
# Don't pass private key or passphrase environment variables to child processes.
unset LINUX_SIGNING_PRIVATE_KEY LINUX_SIGNING_KEY_PASSPHRASE
if [[ -z "$key" && -z "$pass" && -z "$expected" ]]; then
  signing=unsigned
else
  [[ -n "$key" && -n "$pass" && -n "$expected" ]] || die "Linux signing requires a private key, passphrase, and pinned fingerprint."
  expected=${expected^^}
  [[ "$expected" =~ ^[0-9A-F]{40}$ ]] || die "Linux signing fingerprint must be the full 40-character primary OpenPGP fingerprint."
  signing=openpgp
fi

tmp=$(mktemp -d)
export GNUPGHOME="$tmp/gnupg"
cleanup() {
  if [[ -d "$GNUPGHOME" ]]; then
    gpgconf --kill all >/dev/null 2>&1 || true
  fi
  rm -rf -- "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Hash stable basenames in byte order, not globs grouped by extension or paths to the CI runner.
mapfile -t ordered < <(printf '%s\n' "${assets[@]}" | sort)
sha256sum -- "${ordered[@]}" > "$tmp/$manifest"
sha256sum --check --strict "$tmp/$manifest" >/dev/null

if [[ "$signing" == openpgp ]]; then
  mkdir -m 700 "$GNUPGHOME"
  printf '%s\n' "$key" | gpg --batch --quiet --import >/dev/null 2>&1 || die "Linux signing key import failed."
  unset key

  # Exactly one primary secret key identity (a signing-subkey export with a stub primary is allowed).
  # Match a full fingerprint, never a key ID, UID, or an accidentally imported second identity.
  primary=$(gpg --batch --with-colons --with-fingerprint --list-secret-keys 2>/dev/null | \
    awk -F: '$1=="sec"{primary=1;next} primary && $1=="fpr"{print toupper($10);primary=0}')
  [[ "$primary" == "$expected" ]] || die "Linux signing key does not match the pinned primary fingerprint."

  printf '%s\n' "$pass" | gpg --batch --yes --pinentry-mode loopback --passphrase-fd 0 \
    --local-user "$expected" --digest-algo SHA256 --armor --detach-sign \
    --output "$tmp/$manifest.asc" "$tmp/$manifest" >/dev/null 2>&1 || die "Linux manifest signing failed."
  unset pass

  # Export only the public key. Verify the detached signature and explicitly match its primary identity.
  # VALIDSIG includes the signing-subkey fingerprint plus the primary fingerprint (or primary as signer).
  gpg --batch --armor --export "$expected" > "$tmp/$public"
  [[ -s "$tmp/$public" && -s "$tmp/$manifest.asc" ]] || die "Missing Linux signature or public key."
  status=$(gpg --batch --status-fd 1 --verify "$tmp/$manifest.asc" "$tmp/$manifest" 2>/dev/null) \
    || die "Linux manifest signature verification failed."
  printf '%s\n' "$status" | awk -v expected="$expected" \
    '$1=="[GNUPG:]" && $2=="VALIDSIG" && (toupper($3)==expected || toupper($12)==expected){n++} END{exit n!=1}' \
    || die "Linux manifest signature was not made by the pinned key."

  mv -- "$tmp/$manifest.asc" "$tmp/$public" .
else
  printf '::notice::Linux installers have unsigned SHA-256 checksums; no OpenPGP signing identity is configured.\n'
fi
mv -- "$tmp/$manifest" .
# Only public status/fingerprint leave this isolated script or enter release notes.
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  printf 'signing=%s\nfingerprint=%s\n' "$signing" "$expected" >> "$GITHUB_OUTPUT"
fi
printf 'Linux installer manifest: %s (%s files).\n' "$signing" "${#ordered[@]}"
