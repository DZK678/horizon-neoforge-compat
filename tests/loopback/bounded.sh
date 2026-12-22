#!/usr/bin/env bash
# GOAL.md step 5 loopback test helper: run a command with a hard deadline.
# Usage: tests/loopback/bounded.sh <seconds> <command> [args...]
# Exits with the command's own status if it finishes in time. Otherwise GNU
# timeout sends TERM to the command's whole process group, then KILL 5 s
# later, and this script prints FAIL and exits 124. So a peer that never
# disconnects fails within <seconds> + 5 s instead of hanging.
set -uo pipefail
t="${1:-}"; shift || true
case "$t" in ''|*[!0-9]*) echo "bounded.sh: first argument must be whole seconds" >&2; exit 2;; esac
[ "$t" -ge 1 ] && [ $# -ge 1 ] || { echo "usage: bounded.sh <seconds >= 1> <command> [args...]" >&2; exit 2; }
command -v timeout >/dev/null || { echo "bounded.sh: GNU coreutils timeout is required" >&2; exit 2; }
timeout --kill-after=5 "$t" "$@"; rc=$?
if [ "$rc" -eq 124 ] || [ "$rc" -eq 137 ]; then
  echo "FAIL: no result within ${t}s (deadline hit; the peer never disconnected). Exit 124." >&2
  exit 124
fi
exit "$rc"
