#!/usr/bin/env bash
# GOAL.md steps 5 and 6: run one ignored live test against the operator's
# isolated loopback test server: the echo exchange (default), or with
# HORIZON_LOOPBACK_PROFILE=stock the step-6 empty-world stay. Usage:
#   [HORIZON_LOOPBACK_PROFILE=stock] tests/loopback/run_client.sh <check_full scratch dir> [127.0.0.1:25565]
# <scratch> is a tree made by `integration/check_full.py` (patched pinned
# Horizon plus companion). Any non-loopback address is refused by the test.
# Phase 1 builds the test binary with no deadline (it is normally already built
# by check_full). Phase 2 runs the one live test under a hard deadline of
# HORIZON_LOOPBACK_TIMEOUT seconds (default 120; KILL 5 s later): if the server
# never disconnects the client, it prints FAIL and exits 124.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
scr="$(cd "$1" && pwd)"; addr="${2:-127.0.0.1:25565}"; limit="${HORIZON_LOOPBACK_TIMEOUT:-120}"
export CARGO_TARGET_DIR="$scr/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 \
  CARGO_PROFILE_TEST_DEBUG=0 RUSTFLAGS="-C debuginfo=0" HORIZON_LAUNCHER_NO_SELF_UPDATE=1 \
  HORIZON_NO_AUDIO=1 HORIZON_TELEMETRY_URL=off HORIZON_LOOPBACK_ADDR="$addr"
for key in HORIZON_HOME HORIZON_LAUNCHER_HOME XDG_DATA_HOME XDG_CONFIG_HOME HORIZON_LAUNCHER_TRASH \
  HORIZON_LAUNCHER_CLIPBOARD HORIZON_LAUNCHER_DESKTOP TMPDIR; do
  lower="$(echo "$key" | tr 'A-Z' 'a-z')"; mkdir -p "$scr/_runtime/$lower"; export "$key=$scr/_runtime/$lower"
done
# Reuse the dependency cache check_full used: its default is <scratch>/_cargo_home.
if [ -z "${CARGO_HOME:-}" ] && [ -d "$scr/_cargo_home" ]; then export CARGO_HOME="$scr/_cargo_home"; fi
cd "$scr"
args=(--target x86_64-unknown-linux-gnu --locked --offline -p horizon-client-lib --no-default-features --lib)
cargo test "${args[@]}" --no-run
case "${HORIZON_LOOPBACK_PROFILE:-echo}" in
  echo) test=live_loopback_echo_mod_and_example_mod_exchange_one_channel ;;
  stock) test=live_stock_empty_world_stays_through_spawn ;;
  *) echo "refused: HORIZON_LOOPBACK_PROFILE must be echo or stock" >&2; exit 2 ;;
esac
exec "$here/bounded.sh" "$limit" cargo test "${args[@]}" \
  "net::ordered_owner_tests::test_only_play::tests::$test" \
  -- --ignored --exact --nocapture
