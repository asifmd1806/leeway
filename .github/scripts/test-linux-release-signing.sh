#!/usr/bin/env bash
# Do not use developer or release keys, even when run from a configured environment.
set +x
set -euo pipefail
umask 077
export LC_ALL=C
unset LINUX_SIGNING_PRIVATE_KEY LINUX_SIGNING_KEY_PASSPHRASE LINUX_SIGNING_FINGERPRINT GITHUB_OUTPUT
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
testdir=$(mktemp -d)
export GNUPGHOME="$testdir/keys"
cleanup() {
  for dir in "$testdir/keys" "$testdir/verify"; do
    if [[ -d "$dir" ]]; then GNUPGHOME="$dir" gpgconf --kill all >/dev/null 2>&1 || true; fi
  done
  rm -rf -- "$testdir"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

version=0.1.234
app="Leeway_${version}_amd64.AppImage"
deb="Leeway_${version}_amd64.deb"
rpm="Leeway-${version}-1.x86_64.rpm"
manifest=SHA256SUMS-linux
public=leeway-linux-release-key.asc
mkdir -p "$testdir/assets"
printf 'appimage fixture\n' > "$testdir/assets/$app"
printf 'deb fixture\n' > "$testdir/assets/$deb"
printf 'rpm fixture\n' > "$testdir/assets/$rpm"
printf 'tauri signature fixture\n' > "$testdir/assets/$app.sig"
printf '{"version":"%s"}\n' "$version" > "$testdir/assets/latest.json"
printf 'windows installer fixture\n' > "$testdir/assets/Leeway_${version}_x64_en-US.msi"
printf 'cli fixture\n' > "$testdir/assets/leeway-${version}-x86_64-unknown-linux-musl.tar.gz"
cp -r "$testdir/assets" "$testdir/unsigned"
GITHUB_OUTPUT="$testdir/unsigned-output" bash "$here/sign-linux-release.sh" "$testdir/unsigned" "$version"
grep -qx 'signing=unsigned' "$testdir/unsigned-output"
[[ ! -e "$testdir/unsigned/$manifest.asc" && ! -e "$testdir/unsigned/$public" ]]
(cd "$testdir/unsigned" && sha256sum --check --strict "$manifest")
[[ $(wc -l < "$testdir/unsigned/$manifest") == 3 ]]
for ext in sig json msi tar.gz; do ! grep -q "\.${ext}$" "$testdir/unsigned/$manifest"; done

# Generate a throwaway offline certification key and a protected signing subkey. Export only the signing
# subkey (primary stub), exactly the recommended production credential layout, into the test environment.
mkdir -m 700 "$GNUPGHOME"
passphrase=disposable-release-test-secret
printf '%s\n' "$passphrase" | gpg --batch --quiet --pinentry-mode loopback --passphrase-fd 0 \
  --quick-generate-key "Disposable Leeway Test <test@example.invalid>" rsa2048 cert 1d
fingerprint=$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1=="fpr"{print $10;exit}')
printf '%s\n' "$passphrase" | gpg --batch --quiet --pinentry-mode loopback --passphrase-fd 0 \
  --quick-add-key "$fingerprint" rsa2048 sign 1d
key=$(printf '%s\n' "$passphrase" | gpg --batch --quiet --pinentry-mode loopback --passphrase-fd 0 \
  --armor --export-secret-subkeys "$fingerprint")
[[ -n "$key" ]]
signed() {
  LINUX_SIGNING_PRIVATE_KEY="$key" LINUX_SIGNING_KEY_PASSPHRASE="$passphrase" \
    LINUX_SIGNING_FINGERPRINT="$fingerprint" GITHUB_OUTPUT="$testdir/signed-output" \
    bash "$here/sign-linux-release.sh" "$1" "$version"
}
cp -r "$testdir/assets" "$testdir/signed"
signed "$testdir/signed"
grep -qx 'signing=openpgp' "$testdir/signed-output"
grep -qx "fingerprint=$fingerprint" "$testdir/signed-output"
cmp "$testdir/unsigned/$manifest" "$testdir/signed/$manifest"
# Every pre-existing asset is unchanged, including updater .sig and latest.json.
for item in "$testdir/assets/"*; do cmp "$item" "$testdir/signed/${item##*/}"; done

# Verify using only the published public key, not the keyring that generated the signature.
mkdir -m 700 "$testdir/verify"
GNUPGHOME="$testdir/verify" gpg --batch --quiet --import "$testdir/signed/$public" >/dev/null 2>&1
[[ -z $(GNUPGHOME="$testdir/verify" gpg --batch --with-colons --list-secret-keys 2>/dev/null) ]]
published=$(GNUPGHOME="$testdir/verify" gpg --batch --with-colons --list-keys | awk -F: '$1=="fpr"{print $10;exit}')
[[ "$published" == "$fingerprint" ]]
GNUPGHOME="$testdir/verify" gpg --batch --verify "$testdir/signed/$manifest.asc" "$testdir/signed/$manifest"
(cd "$testdir/signed" && sha256sum --check --strict "$manifest")
# Hash validation catches altered installer bytes even when its manifest remains correctly signed.
printf 'tampered\n' >> "$testdir/signed/$deb"
if (cd "$testdir/signed" && sha256sum --check --strict "$manifest" >/dev/null 2>&1); then
  echo "accepted a tampered installer" >&2; exit 1
fi
printf 'tampered\n' >> "$testdir/signed/$manifest"
if GNUPGHOME="$testdir/verify" gpg --batch --verify "$testdir/signed/$manifest.asc" "$testdir/signed/$manifest" >/dev/null 2>&1; then
  echo "accepted a tampered signed manifest" >&2; exit 1
fi

# Fail closed: missing credentials, incorrect fingerprint, wrong password, missing/unsafe asset, and overwrite.
expect_failure() {
  if "$@" >/dev/null 2>&1; then echo "unexpected signing success" >&2; exit 1; fi
}
for case_name in partial mismatch wrongpass missing symlink; do
  cp -r "$testdir/assets" "$testdir/$case_name"
done
expect_failure env LINUX_SIGNING_FINGERPRINT="$fingerprint" bash "$here/sign-linux-release.sh" "$testdir/partial" "$version"
expect_failure env LINUX_SIGNING_PRIVATE_KEY="$key" LINUX_SIGNING_KEY_PASSPHRASE="$passphrase" \
  LINUX_SIGNING_FINGERPRINT=0000000000000000000000000000000000000000 \
  bash "$here/sign-linux-release.sh" "$testdir/mismatch" "$version"
expect_failure env LINUX_SIGNING_PRIVATE_KEY="$key" LINUX_SIGNING_KEY_PASSPHRASE=incorrect \
  LINUX_SIGNING_FINGERPRINT="$fingerprint" bash "$here/sign-linux-release.sh" "$testdir/wrongpass" "$version"
rm "$testdir/missing/$deb"
expect_failure bash "$here/sign-linux-release.sh" "$testdir/missing" "$version"
rm "$testdir/symlink/$deb"
ln -s "$testdir/assets/$deb" "$testdir/symlink/$deb"
expect_failure bash "$here/sign-linux-release.sh" "$testdir/symlink" "$version"
expect_failure bash "$here/sign-linux-release.sh" "$testdir/unsigned" "$version"
for case_name in partial mismatch wrongpass missing symlink; do
  [[ ! -e "$testdir/$case_name/$manifest" && ! -e "$testdir/$case_name/$manifest.asc" && ! -e "$testdir/$case_name/$public" ]]
done

echo "Linux release signing verified: unsigned, subkey signing, public-only verification, tampering, failure gates and original bytes."
