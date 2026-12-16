#!/usr/bin/env bash
# Runs the release build's checks on what a change touches, before the change goes into a pull request.
#
# Usage:
#   scripts/pr-check.sh [--full] [--base REF] [ui|rust]...
#
#   --full      check everything, as the release does
#   --base REF  compare with REF instead of the point where this branch left origin/main
#   ui          only the front end: npm ci, npm run build (type check and bundle), npm test
#   rust        only Rust: Cargo.lock up to date, then `cargo test` on the changed packages and the packages that use
#               them, and `cargo test -p leeway-desktop` when the app is affected
#
# With no step named, both run. The "PR checks" workflow runs these same steps on every pull request, and adds the
# macOS and Windows compile, the static Linux command-line build and the installer build that the release does.
# The desktop app's tests need its system webview (docs/desktop.md); on Linux without WebKitGTK that one step is left
# to the workflow.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

scope_args=()
steps=()
while [ $# -gt 0 ]; do
  case "$1" in
    --full) scope_args+=(--full) ;;
    --base) scope_args+=(--base "$2"); shift ;;
    ui|rust) steps+=("$1") ;;
    -h|--help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "pr-check: unknown argument $1 (see --help)" >&2; exit 2 ;;
  esac
  shift
done
[ ${#steps[@]} -eq 0 ] && steps=(ui rust)
want() { local s; for s in "${steps[@]}"; do [ "$s" = "$1" ] && return 0; done; return 1; }

started=$SECONDS
section() { printf '\n== %s (%ss)\n' "$1" $((SECONDS - started)); }

section "What changed"
scope=$(python3 scripts/pr_scope.py ${scope_args[@]+"${scope_args[@]}"})
echo "$scope"
get() { echo "$scope" | sed -n "s/^$1=//p"; }
full=$(get full); ui=$(get ui); rust=$(get rust); tests=$(get test); desktop=$(get desktop)

ui_build() {
  local node_major
  node_major=$(node -p 'process.versions.node.split(".")[0]')
  if [ "$node_major" -lt 22 ]; then
    echo "pr-check: the front end needs Node.js 22 or newer (found $(node --version))" >&2
    exit 1
  fi
  (cd apps/desktop/ui && npm ci --no-audit --no-fund && npm run build)
}

if want ui && { [ "$ui" = true ] || [ "$rust" = true ]; }; then
  section "Front end: install and build"
  ui_build
  if [ "$ui" = true ]; then
    section "Front end: tests"
    (cd apps/desktop/ui && npm test)
  fi
elif want rust && [ "$rust" = true ] && [ ! -f apps/desktop/ui/dist/index.html ]; then
  # The app and `leeway serve` embed the built front end, so Rust needs it even when only Rust changed.
  section "Front end: install and build (embedded by the app)"
  ui_build
fi

if want rust && [ "$rust" = true ]; then
  section "Cargo.lock matches the manifests"
  cargo metadata --locked --format-version 1 >/dev/null

  if [ "$full" = true ]; then
    section "Rust tests: everything (cargo test)"
    cargo test
  elif [ -n "$tests" ]; then
    section "Rust tests: $tests"
    args=()
    for p in $tests; do args+=(-p "$p"); done
    cargo test "${args[@]}"
  fi

  if [ "$desktop" = true ]; then
    if [ "$(uname -s)" = Linux ] && ! pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
      section "Desktop app tests: left to the PR checks workflow (no WebKitGTK on this machine)"
    else
      section "Desktop app tests (cargo test -p leeway-desktop)"
      cargo test -p leeway-desktop
    fi
  fi
fi

section "Done"
