#!/usr/bin/env bash
# GOAL.md steps 5 and 6, OPERATOR ONLY: start the isolated loopback test server made
# by prepare_server.sh. Viktor never runs this. It refuses unless the operator
# has personally accepted the Minecraft EULA in this dir's eula.txt (see
# OPERATOR.md), the dir is outside the repo, and the server binds loopback only
# in offline test mode. Usage:
#   [HORIZON_LOOPBACK_PROFILE=stock] tests/loopback/run_server.sh <server-dir> <jdk-home>
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; repo="$(cd "$here/../.." && pwd)"
dir="$(cd "$1" && pwd)"; jdk="$2"
case "$dir/" in "$repo/"*) echo "refused: server dir $dir is inside the repo" >&2; exit 2;; esac
grep -qx 'eula=true' "$dir/eula.txt" 2>/dev/null || {
  echo "refused: no operator-accepted eula.txt in $dir. Read https://aka.ms/MinecraftEULA; only you can accept it (OPERATOR.md)." >&2; exit 2; }
grep -qx 'server-ip=127.0.0.1' "$dir/server.properties" || { echo "refused: server-ip must be 127.0.0.1" >&2; exit 2; }
grep -qx 'online-mode=false' "$dir/server.properties" || { echo "refused: expected the offline loopback test profile" >&2; exit 2; }
case "${HORIZON_LOOPBACK_PROFILE:-echo}" in
  echo) test "$(ls "$dir/mods")" = "horizon-loopback-echo-0.0.0.jar" || { echo "refused: mods/ must hold only the echo mod" >&2; exit 2; } ;;
  stock) test -d "$dir/mods" && test -z "$(ls -A "$dir/mods")" || { echo "refused: the stock profile needs an empty mods/" >&2; exit 2; } ;;
  *) echo "refused: HORIZON_LOOPBACK_PROFILE must be echo or stock" >&2; exit 2 ;;
esac
cd "$dir"
exec "$jdk/bin/java" @user_jvm_args.txt @libraries/net/neoforged/neoforge/21.1.248/unix_args.txt nogui
