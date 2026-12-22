#!/usr/bin/env bash
# GOAL.md steps 5 and 6, TESTS ONLY: prepare an isolated NeoForge 21.1.248
# loopback test server with an empty flat world. Step 5 (default) adds the
# throwaway echo mod; HORIZON_LOOPBACK_PROFILE=stock (step 6) adds no mod at
# all: mods/ stays empty. It NEVER writes eula.txt and NEVER starts Minecraft.
# Usage:
#   [HORIZON_LOOPBACK_PROFILE=stock] tests/loopback/prepare_server.sh <server-dir outside the repo> <jdk-home> [installer.jar]
# Without installer.jar it downloads the publisher's installer and checks the
# pinned SHA-256 in provenance/loopback-21.1.248.json before running it.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; repo="$(cd "$here/../.." && pwd)"
dir="$1"; jdk="$2"; installer="${3:-}"; profile="${HORIZON_LOOPBACK_PROFILE:-echo}"
case "$profile" in echo|stock) ;; *) echo "refused: HORIZON_LOOPBACK_PROFILE must be echo or stock" >&2; exit 2;; esac
INSTALLER_URL="https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.248/neoforge-21.1.248-installer.jar"
INSTALLER_SHA256="68eeab77059ba53df1812f1afa5bf530ab2566a3cdcd5f924aa6e71be42e410c"
mkdir -p "$dir"; dir="$(cd "$dir" && pwd)"
case "$dir/" in "$repo/"*) echo "refused: server dir $dir is inside the repo" >&2; exit 2;; esac
if [ -e "$dir/eula.txt" ] || [ -e "$dir/world" ]; then
  echo "refused: $dir already has eula.txt or a world; use a fresh dir" >&2; exit 2
fi
if [ -z "$installer" ]; then installer="$dir/.neoforge-21.1.248-installer.jar"; curl -fsSL -o "$installer" "$INSTALLER_URL"; fi
echo "$INSTALLER_SHA256  $installer" | sha256sum -c -
# Installs libraries only; the installer does not start a server.
(cd "$dir" && "$jdk/bin/java" -jar "$installer" --installServer "$dir" > "$dir/installer.log" 2>&1)
mkdir -p "$dir/mods"
if [ "$profile" = echo ]; then
  "$here/build_echo_mod.sh" "$dir" "$dir/.echo-build" "$jdk"
  cp "$dir/.echo-build/horizon-loopback-echo-0.0.0.jar" "$dir/mods/"
fi
cat > "$dir/server.properties" <<'PROPS'
# Isolated loopback test server for tests/loopback only (GOAL.md steps 5 and 6).
server-ip=127.0.0.1
server-port=25565
online-mode=false
enforce-secure-profile=false
network-compression-threshold=-1
level-name=world
level-type=minecraft\:flat
generate-structures=false
spawn-monsters=false
spawn-animals=false
spawn-npcs=false
view-distance=2
simulation-distance=2
max-players=1
enable-rcon=false
enable-query=false
enable-status=false
white-list=false
motd=horizon loopback test (not a real server)
PROPS
test ! -e "$dir/eula.txt" || { echo "BUG: eula.txt exists" >&2; exit 3; }
echo "prepared $dir, profile $profile (no eula.txt written, nothing started). Next: tests/loopback/OPERATOR.md"
