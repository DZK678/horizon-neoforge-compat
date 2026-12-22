#!/usr/bin/env bash
# GOAL.md step 5, TESTS ONLY: build the throwaway loopback echo mod with plain
# javac (no Gradle, no network). Usage:
#   tests/loopback/build_echo_mod.sh <install-dir> <out-dir> [jdk-home]
# <install-dir> is a NeoForge 21.1.248 `--installServer` dir made by
# prepare_server.sh (only its libraries/ are read). Nothing is started.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
install="$(cd "$1" && pwd)"; out="$2"; jdk="${3:-${JAVA_HOME:-}}"
javac="${jdk:+$jdk/bin/}javac"; jar="${jdk:+$jdk/bin/}jar"; java="${jdk:+$jdk/bin/}java"
lib="$install/libraries"
nf="$lib/net/neoforged/neoforge/21.1.248"
test -f "$nf/neoforge-21.1.248-universal.jar" || { echo "no NeoForge 21.1.248 install at $install" >&2; exit 2; }
# NeoForge's patched Minecraft server classes and API first, then the plain
# Mojang-named server, then every other library.
cp="$nf/neoforge-21.1.248-server.jar:$nf/neoforge-21.1.248-universal.jar:$(find "$lib/net/minecraft/server" -name '*-srg.jar' | sort | head -1)"
cp="$cp:$(find "$lib" -name '*.jar' ! -path '*/net/neoforged/neoforge/21.1.248/*' | LC_ALL=C sort | tr '\n' ':')"
rm -rf "$out"; mkdir -p "$out/classes" "$out/check"
"$javac" --release 21 -nowarn -encoding UTF-8 -cp "$cp" -d "$out/classes" \
  $(find "$here/echo_mod/src" -name '*.java' | LC_ALL=C sort)
cp -r "$here/echo_mod/resources/META-INF" "$out/classes/"
"$jar" --create --date=2024-08-08T00:00:00Z --no-manifest --file "$out/horizon-loopback-echo-0.0.0.jar" -C "$out/classes" .
"$javac" --release 21 -nowarn -cp "$cp:$out/classes" -d "$out/check" "$here/echo_mod/check/CodecCheck.java"
"$java" -cp "$cp:$out/classes:$out/check" CodecCheck
sha256sum "$out/horizon-loopback-echo-0.0.0.jar"
