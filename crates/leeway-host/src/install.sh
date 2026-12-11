# Puts the Leeway command-line program on the computer this runs on, for a project whose folder is there.
# Leeway runs it over SSH as: sh -c "$SCRIPT" leeway-install MODE VERSION [ARG]
#
#   check VERSION            say what this computer is and whether that version is already installed
#   download VERSION URL     download leeway-VERSION-TARGET.tar.gz and its .sha256 from URL, check, install
#   stdin VERSION SHA256     read the program itself from standard input (copied from the other computer), check,
#                            install
#   run VERSION URL ARGS...  as download (only when that version is missing), then start it: exec leeway ARGS...
#                            Standard input and output are then the program's own (for `leeway acp` over ssh), so
#                            the leeway- lines go to standard error.
#
# Each version goes in its own folder, ~/.leeway/bin/VERSION/leeway, and is moved into place only when complete, so a
# half-finished install is never used. run notes the version it starts in ~/.leeway/bin/current. Lines Leeway reads start with "leeway-"; errors go to standard error.
# Exit codes: 2 bad arguments, 3 unsupported computer, 4 no curl/wget/sha256 tool, 5 download failed,
# 6 checksum mismatch, 7 bad archive, 8 could not write the folder, 10 (check) not installed.
set -u
mode=${1:-}
version=${2:-}
arg=${3:-}
if [ $# -ge 3 ]; then shift 3; else shift $#; fi
say() { if [ "$mode" = run ]; then echo "$*" >&2; else echo "$*"; fi; }
case $version in
  ''|*[!0-9A-Za-z.+_-]*) echo "leeway-install: '$version' is not a version" >&2; exit 2 ;;
esac

os=$(uname -s 2>/dev/null)
arch=$(uname -m 2>/dev/null)
case $os in Linux) os=linux ;; Darwin) os=macos ;; esac
case $arch in amd64|x86_64) arch=x86_64 ;; arm64|aarch64) arch=aarch64 ;; esac
case $os/$arch in
  linux/x86_64) target=x86_64-unknown-linux-musl ;;
  linux/aarch64) target=aarch64-unknown-linux-musl ;;
  macos/x86_64|macos/aarch64) target=universal-apple-darwin ;;
  *) target= ;;
esac
say "leeway-os $os"
say "leeway-arch $arch"
if [ -z "$target" ]; then
  echo "leeway-install: there is no Leeway build for $os on $arch" >&2
  exit 3
fi
say "leeway-target $target"

dir="${HOME:?}/.leeway/bin/$version"
bin="$dir/leeway"
# Before run starts a version: note it as the one started last, in ~/.leeway/bin/current, so a relay of another
# version knows it may remove its own folder once it has finished its work.
started() {
  printf '%s\n' "$version" > "$dir/../current.$$" 2>/dev/null && mv -f "$dir/../current.$$" "$dir/../current" 2>/dev/null
  rm -f "$dir/../current.$$" 2>/dev/null
  return 0
}
if [ -x "$bin" ]; then
  say "leeway-path $bin"
  [ "$mode" = run ] && { started; exec "$bin" "$@"; }
  exit 0
fi
[ "$mode" = check ] && { say "leeway-missing"; exit 10; }

sum() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  else echo "leeway-install: needs sha256sum or shasum" >&2; exit 4
  fi
}
fetch() {
  if command -v curl >/dev/null 2>&1; then curl -fsSL --retry 2 --connect-timeout 20 -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then wget -q -T 20 -O "$2" "$1"
  else echo "leeway-install: needs curl or wget to download" >&2; exit 4
  fi
}

tmp=$(mktemp -d "${TMPDIR:-/tmp}/leeway-install.XXXXXX") || exit 8
trap 'rm -rf "$tmp"' EXIT HUP INT TERM

case $mode in
  download|run)
    [ -n "$arg" ] || { echo "leeway-install: no download address" >&2; exit 2; }
    asset="leeway-$version-$target.tar.gz"
    fetch "$arg/$asset" "$tmp/$asset" || { echo "leeway-install: could not download $arg/$asset" >&2; exit 5; }
    fetch "$arg/$asset.sha256" "$tmp/sum" || { echo "leeway-install: could not download $arg/$asset.sha256" >&2; exit 5; }
    want=$(cut -d' ' -f1 < "$tmp/sum")
    got=$(sum "$tmp/$asset") || exit 4
    if [ -z "$want" ] || [ "$got" != "$want" ]; then echo "leeway-install: $asset does not match its checksum" >&2; exit 6; fi
    mkdir "$tmp/x" && tar -xzf "$tmp/$asset" -C "$tmp/x" 2>/dev/null || { echo "leeway-install: $asset is not a readable archive" >&2; exit 7; }
    [ -f "$tmp/x/leeway" ] || { echo "leeway-install: $asset holds no leeway program" >&2; exit 7; }
    new="$tmp/x/leeway"
    ;;
  stdin)
    case $arg in
      *[!0-9a-f]*|'') echo "leeway-install: '$arg' is not a sha256" >&2; exit 2 ;;
    esac
    cat > "$tmp/leeway" || exit 8
    got=$(sum "$tmp/leeway") || exit 4
    [ "$got" = "$arg" ] || { echo "leeway-install: the copied program does not match its checksum" >&2; exit 6; }
    new="$tmp/leeway"
    ;;
  *) echo "leeway-install: unknown mode '$mode'" >&2; exit 2 ;;
esac

chmod 755 "$new" || exit 8
mkdir -p "$dir" || { echo "leeway-install: could not make $dir" >&2; exit 8; }
mv -f "$new" "$bin.part.$$" && mv -f "$bin.part.$$" "$bin" || { rm -f "$bin.part.$$"; echo "leeway-install: could not write $bin" >&2; exit 8; }
say "leeway-path $bin"
if [ "$mode" = run ]; then
  rm -rf -- "$tmp"
  trap - EXIT HUP INT TERM
  started
  exec "$bin" "$@"
fi
