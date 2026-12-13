#!/usr/bin/env bash
set -euo pipefail

if [[ $# -eq 0 ]]; then
  echo "usage: $0 <command> [args...]" >&2
  exit 2
fi

LOCK_FILE="${BOARDSTUDIO_BUILD_LOCK_FILE:-$HOME/.cache/tmp/boardstudio-build.lock}"
SHALLOW_TMP="${BOARDSTUDIO_BUILD_TMPDIR:-$HOME/.cache/tmp}"
mkdir -p "$(dirname "$LOCK_FILE")" "$SHALLOW_TMP"

if ! {
  [[ "${BOARDSTUDIO_BUILD_LOCK_FD:-}" == "9" ]] &&
    [[ "${BOARDSTUDIO_BUILD_LOCK_PATH:-}" == "$LOCK_FILE" ]] &&
    { : >&9; } 2>/dev/null
}; then
  exec 9>"$LOCK_FILE"
  flock 9
fi

export BOARDSTUDIO_BUILD_LOCK_FD=9
export BOARDSTUDIO_BUILD_LOCK_PATH="$LOCK_FILE"
export TMPDIR="$SHALLOW_TMP"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

exec "$@"
