#!/usr/bin/env bash
# Runs the release build's checks on what a change touches, on this machine, before the change goes into a pull
# request.
#
# Usage:
#   scripts/pr-check.sh [--full] [--base REF] [--strict]
#
#   --full      check everything, as the release does
#   --base REF  compare with REF instead of the point where this branch left origin/main
#   --strict    fail when a check the change needs can't run on this machine
#
# Each check runs only when the change can affect it, and only where this machine has what it needs; the summary at
# the end lists what passed and what couldn't run here, with what it needs. docs/development.md lists the tools.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

scope_args=()
base_args=()
strict=false
while [ $# -gt 0 ]; do
  case "$1" in
    --full) scope_args+=(--full) ;;
    --base) scope_args+=(--base "$2"); base_args+=(--base "$2"); shift ;;
    --strict) strict=true ;;
    -h|--help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "pr-check: unknown argument $1 (see --help)" >&2; exit 2 ;;
  esac
  shift
done

os=$(uname -s)
case "$os" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  MINGW*|MSYS*|CYGWIN*) os=windows ;;
esac

passed=()
skipped=()
current=""
started=$SECONDS
part_started=$SECONDS

summary() {
  local status=$?
  echo
  echo "== Summary ($((SECONDS - started))s)"
  local p
  for p in ${passed[@]+"${passed[@]}"}; do echo "  passed     $p"; done
  for p in ${skipped[@]+"${skipped[@]}"}; do echo "  not run    $p"; done
  if [ "$status" -ne 0 ] && [ -n "$current" ]; then echo "  FAILED     $current"; fi
}
trap summary EXIT

begin() {
  current=$1
  part_started=$SECONDS
  printf '\n== %s\n' "$1"
}
pass() {
  passed+=("$current ($((SECONDS - part_started))s)")
  current=""
}
skip() {
  skipped+=("$1: $2")
}
has() { command -v "$1" >/dev/null 2>&1; }
has_target() { rustup target list --installed 2>/dev/null | grep -qx "$1"; }
webview() {
  case "$os" in
    linux) pkg-config --exists webkit2gtk-4.1 2>/dev/null ;;
    *) true ;;
  esac
}

scope=$(python3 scripts/pr_scope.py ${scope_args[@]+"${scope_args[@]}"})
echo "== What changed"
echo "$scope"
get() { echo "$scope" | sed -n "s/^$1=//p"; }
full=$(get full); ui=$(get ui); rust=$(get rust); tests=$(get test); lint=$(get lint); desktop=$(get desktop)
deps=$(get deps); bundle=$(get bundle)

# Formatting, on the lines this change adds or edits only (rustfmt.toml has the rules).
if has rustfmt; then
  begin "Formatting: the lines this change touches"
  python3 scripts/fmt_changed.py ${base_args[@]+"${base_args[@]}"}
  pass
else
  skip "Formatting" "rustup component add rustfmt"
fi

# The front end: the app and `leeway serve` embed its build, so Rust needs it too.
if [ "$ui" = true ] || [ "$rust" = true ]; then
  begin "Front end: npm ci, npm run build"
  node_major=$(node -p 'process.versions.node.split(".")[0]')
  if [ "$node_major" -lt 22 ]; then
    echo "pr-check: the front end needs Node.js 22 or newer (found $(node --version))" >&2
    exit 1
  fi
  (cd apps/desktop/ui && npm ci --no-audit --no-fund && npm run build)
  pass
fi
if [ "$ui" = true ]; then
  begin "Front end: npm test"
  (cd apps/desktop/ui && npm test)
  pass
fi

if [ "$rust" = true ]; then
  begin "Cargo.lock matches the manifests"
  cargo metadata --locked --format-version 1 >/dev/null
  pass

  # Lint rules are in [workspace.lints] in the root Cargo.toml; any warning fails the check.
  lint_args=()
  for p in $lint; do
    if [ "$p" = leeway-desktop ] && ! webview; then
      skip "Desktop app lint" "needs WebKitGTK 4.1 (docs/desktop.md)"
      continue
    fi
    lint_args+=(-p "$p")
  done
  if [ ${#lint_args[@]} -gt 0 ]; then
    begin "Rust lint: cargo clippy"
    cargo clippy --locked --all-targets "${lint_args[@]}" -- -D warnings
    pass
  fi

  if [ "$full" = true ]; then
    begin "Rust tests: cargo test"
    cargo test
    pass
  elif [ -n "$tests" ]; then
    begin "Rust tests: $tests"
    args=()
    for p in $tests; do args+=(-p "$p"); done
    cargo test "${args[@]}"
    pass
  fi

  if [ "$desktop" = true ]; then
    if webview; then
      begin "Desktop app tests: cargo test -p leeway-desktop"
      cargo test -p leeway-desktop
      pass
    else
      skip "Desktop app tests" "needs WebKitGTK 4.1 (docs/desktop.md)"
    fi
  fi

  # The release's universal macOS app holds both processors; the tests above compile only this Mac's.
  if [ "$os" = macos ]; then
    other=x86_64-apple-darwin
    [ "$(uname -m)" = x86_64 ] && other=aarch64-apple-darwin
    if has_target "$other"; then
      begin "macOS ($other): cargo check of the app and the command-line program"
      cargo check --locked -p leeway-desktop -p leeway-cli --target "$other"
      pass
    else
      skip "macOS ($other)" "rustup target add $other"
    fi
  else
    skip "macOS" "runs on a Mac"
  fi

  # Windows, from another system, through the MinGW toolchain: it compiles the same code the release builds.
  if [ "$os" != windows ]; then
    if has_target x86_64-pc-windows-gnu && has x86_64-w64-mingw32-gcc; then
      begin "Windows: cargo check of the app and the command-line program"
      cargo check --locked -p leeway-desktop -p leeway-cli --target x86_64-pc-windows-gnu
      pass
    else
      skip "Windows" "rustup target add x86_64-pc-windows-gnu, and MinGW-w64 (mingw-w64)"
    fi
  fi

  # The static Linux command-line program, as the release builds it. Off Linux it is also the only Linux compile,
  # so there it runs for every Rust change.
  if [ "$deps" = true ] || [ "$os" != linux ]; then
    musl=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
    if has cargo-zigbuild && { has zig || python3 -m ziglang version >/dev/null 2>&1; } \
       && has_target "${musl[0]}" && has_target "${musl[1]}"; then
      for t in "${musl[@]}"; do
        begin "Linux command-line program ($t): cargo zigbuild"
        cargo zigbuild --locked -p leeway-cli --target "$t"
        pass
      done
      if [ "$os" = linux ] && [ "$(uname -m)" = x86_64 ]; then
        begin "Linux command-line program runs"
        target/x86_64-unknown-linux-musl/debug/leeway --help >/dev/null
        pass
      fi
    else
      skip "Linux command-line program" \
        "cargo install cargo-zigbuild --locked, zig (python3 -m pip install ziglang), rustup target add ${musl[*]}"
    fi
  fi

  if [ "$bundle" = true ]; then
    if [ "$os" = linux ] && webview; then
      begin "Linux installers: tauri build --bundles deb,appimage"
      (cd apps/desktop && npm exec --yes --package=@tauri-apps/cli@^2 -- tauri build --debug --bundles deb,appimage)
      pass
    else
      skip "Linux installers" "runs on Linux with WebKitGTK 4.1"
    fi
  fi
fi

if [ "$strict" = true ] && [ ${#skipped[@]} -gt 0 ]; then
  current="--strict: checks this change needs couldn't run here"
  exit 1
fi
