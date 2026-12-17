#!/bin/sh
# emit.sh EVENT: hand the hook's JSON (on stdin) to `aifx hook EVENT` in the background.
# It returns at once and always exits 0, so it never holds up or blocks a turn.
#   AIFX_BIN       the aifx command (default: aifx on the PATH)
#   AIFX_HOOK_LOG  where aifx's errors go (default: /tmp/some_analytics_hook.log)

event="${1:-unknown}"
aifx="${AIFX_BIN:-aifx}"
log="${AIFX_HOOK_LOG:-/tmp/some_analytics_hook.log}"

{
    if ! command -v "$aifx" >/dev/null 2>&1; then
        cat >/dev/null
        echo "$(date '+%Y-%m-%dT%H:%M:%S') $event: $aifx not found" >&2
    elif payload=$(mktemp "${TMPDIR:-/tmp}/aifx-hook.XXXXXX") && cat >"$payload"; then
        (
            "$aifx" hook "$event" <"$payload"
            status=$?
            [ "$status" -eq 0 ] || echo "$(date '+%Y-%m-%dT%H:%M:%S') $event: $aifx exited $status" >&2
            rm -f "$payload"
        ) </dev/null >/dev/null 2>>"$log" &
    else
        cat >/dev/null
        [ -n "$payload" ] && rm -f "$payload"
        echo "$(date '+%Y-%m-%dT%H:%M:%S') $event: could not keep the payload" >&2
    fi
} 2>>"$log"

exit 0
