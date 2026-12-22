#!/usr/bin/env bash
# Offline proof of bounded.sh deadline and exit behaviour. Fake commands only:
# no network, no Minecraft server, no EULA. Usage: tests/loopback/check_bounded.sh
set -uo pipefail
b="$(cd "$(dirname "$0")" && pwd)/bounded.sh"; fails=0; tag="hlb-$$-$RANDOM"
expect() { # expect <name> <want rc> <max seconds> <bounded args...>
  local name="$1" want="$2" max="$3"; shift 3
  local s e rc; s=$(date +%s); "$b" "$@" 2>/dev/null; rc=$?; e=$(( $(date +%s) - s ))
  if [ "$rc" -eq "$want" ] && [ "$e" -le "$max" ]; then echo "ok   $name rc=$rc ${e}s";
  else echo "FAIL $name rc=$rc (want $want) ${e}s (max $max)"; fails=$((fails+1)); fi
}
expect "finishes in time -> 0"              0   2 3 true
expect "own failure passes through -> 3"    3   2 3 sh -c 'exit 3'
expect "hang -> 124 at deadline"          124   4 2 sleep 60
expect "ignores TERM -> KILL, 124"        124   9 2 sh -c 'trap "" TERM; sleep 60'
expect "bad seconds -> 2"                   2   1 abc true
expect "zero seconds -> 2"                  2   1 0 true
expect "no command -> 2"                    2   1 5
expect "grandchild hang -> 124"           124   4 2 bash -c "(exec -a $tag sleep 60) & wait"
sleep 1
if pgrep -f "$tag" >/dev/null; then echo "FAIL grandchild survived"; fails=$((fails+1)); else echo "ok   no grandchild left"; fi
[ "$fails" -eq 0 ] && echo "PASS: bounded.sh deadline and exit behaviour" || { echo "FAILED: $fails"; exit 1; }
