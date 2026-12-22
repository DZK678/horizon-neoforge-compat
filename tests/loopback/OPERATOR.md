# Loopback proofs: operator steps (GOAL.md steps 5 and 6)

This is the last part of GOAL.md step 5. It runs only on **your own machine**,
against an **isolated loopback test server** with an empty flat world. It is
never your real server, and the mod in `echo_mod/` is never put on a real one.

Viktor prepared and dry-ran everything up to the EULA gate (step 5 below).
**Only you can accept the Minecraft EULA.** Viktor never writes `eula=true`,
never starts the server, and you cannot authorise Viktor to accept the EULA
for you.

## Tested prerequisites

What Viktor actually ran (other versions are untested):

- Linux x86_64 (Ubuntu-like), about 8 GiB free disk (the tested run used about 5.2 GiB), 4 CPU / 8 GB RAM.
- Rust 1.97.0 via rustup (`rustup toolchain install 1.97.0 --profile minimal`),
  target `x86_64-unknown-linux-gnu`.
- Native build packages: `build-essential pkg-config libasound2-dev libudev-dev`.
- JDK 21: Eclipse Temurin 21.0.13.1+2. The URL and SHA-256 are in
  `provenance/loopback-21.1.248.json`. Check it with `sha256sum -c`.
- `python3` (3.14 tested; it needs `tomllib`, so 3.11 or newer), `git`, `curl`,
  `sha256sum` and GNU coreutils `timeout`.
- Network for the one-time downloads: GitHub (Horizon pin), crates.io and
  maven.neoforged.net. The live run itself uses only 127.0.0.1.

## Get the code

The branch arrives as a git bundle that starts at the public PR 6 head
`6803cace9973fd4d8048716e6a716ffe554998e9`:

    git clone https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat.git
    cd horizon-neoforge-compat
    git fetch origin pull/6/head
    test "$(git rev-parse FETCH_HEAD)" = 6803cace9973fd4d8048716e6a716ffe554998e9
    git bundle verify /path/to/feat-horizon-mod-channel-api.bundle
    git fetch /path/to/feat-horizon-mod-channel-api.bundle \
      feat/horizon-mod-channel-api:feat/horizon-mod-channel-api
    git checkout feat/horizon-mod-channel-api
    sha256sum -c SHA256SUMS

The remaining commands run from this checkout.

## Steps

1. Get the exact Horizon pin, the same way as `.github/workflows/horizon-full.yml`:

       git init ~/horizon-pin
       git -C ~/horizon-pin remote add origin https://github.com/rdbtCVS/horizon.git
       git -C ~/horizon-pin fetch --depth 1 origin ae632edf48f6cae3ba52a5c81523ec712488c9cc
       git -C ~/horizon-pin checkout --detach FETCH_HEAD

2. Build and check the client side once (tens of minutes). The scratch dir must not exist yet:

       export RUSTFLAGS='-C debuginfo=0' HORIZON_TELEMETRY_URL=off
       python3 integration/check_full.py ~/horizon-pin --scratch ~/horizon-lb-scratch \
         --target x86_64-unknown-linux-gnu --minimum-build-free-gib 6

   It ends with `PASS: full patched client ...`. Use the same `RUSTFLAGS` in step 7,
   so the test binary is reused rather than rebuilt.

3. Prepare a fresh server dir outside this repo. This downloads NeoForge's
   installer, checks the pinned SHA-256, installs libraries and builds the
   echo mod. It does not write eula.txt and does not start anything:

       tests/loopback/prepare_server.sh ~/horizon-loopback-srv <jdk21-home>

   As part of this step, the build prints
   `PASS: example_mod:echo server codec matches the Horizon copy` and the echo
   jar's SHA-256 (`d7f4bb8a...a2dc`, as in the provenance file).

4. Optional offline self-check of the deadline wrapper (fake commands only):
   `tests/loopback/check_bounded.sh` ends with `PASS`.

5. **EULA gate: you, personally.** Read https://aka.ms/MinecraftEULA. If you
   accept it, write the file yourself:

       echo eula=true > ~/horizon-loopback-srv/eula.txt

6. Start the test server in one terminal. Wait for `Done (` in its output:

       tests/loopback/run_server.sh ~/horizon-loopback-srv <jdk21-home>

7. In a second terminal, run the client (same `RUSTFLAGS` as step 2):

       tests/loopback/run_client.sh ~/horizon-lb-scratch 127.0.0.1:25565

   It passes when the server disconnects it with `horizon loopback echo ok`.
   The server log must show `HORIZON_LOOPBACK_ECHO sent counter=1 text=ping`
   and then `HORIZON_LOOPBACK_ECHO ok counter=2 text=pong:ping`.
   The live test runs under a hard deadline, `HORIZON_LOOPBACK_TIMEOUT` seconds
   (default 120, then KILL 5 s later). If the server never disconnects the
   client, it prints `FAIL: no result within 120s ...` and exits 124.

8. Type `stop` in the server terminal. Keep the client output and the result of
   `grep HORIZON_LOOPBACK_ECHO ~/horizon-loopback-srv/logs/latest.log`.
   Do not commit the EULA file, the world or the logs.

A deadline failure (exit 124) or any other failure is a code issue for the next
agent, not a reason to try a real server. Hand back both outputs.

## Step 6: stock empty world (no mod)

Same prerequisites and EULA gate as above, in a **fresh** directory that has no
mod in it:

    export HORIZON_LOOPBACK_PROFILE=stock
    tests/loopback/prepare_server.sh ~/horizon-loopback-stock <jdk21-home>
    # EULA gate: you, personally (step 5 above), in this dir only
    tests/loopback/run_server.sh ~/horizon-loopback-stock <jdk21-home>     # refuses unless mods/ is empty
    HORIZON_WORLD_STAY_SECS=40 tests/loopback/run_client.sh ~/horizon-lb-scratch 127.0.0.1:25565

The client stays `HORIZON_WORLD_STAY_SECS` seconds (default 40), then closes the
connection itself and prints its `HORIZON_WORLD` lines. It passes if it joined, was still
connected at the deadline, and decoded a chunk and the command tree with no
`DecodeError`. About 10 s in it also sends `/list` once (an ordinary permission-0 command;
`HORIZON_WORLD_COMMAND` chooses another one, and empty sends none), and with `list` it passes only if
the server's `commands.list.players` reply names the tester. Keep `HORIZON_LOOPBACK_TIMEOUT`
(default 120) above the stay. Type `stop` afterwards, and keep only the `HORIZON_WORLD`
lines and the join/leave lines of the server log. What a run shows and does not
show is described in `docs/EMPTY_WORLD.md`.

### Step 6 content (optional, same server and scope)

Start the client with `HORIZON_WORLD_EXPECT=content`. Within about 10 s of `Tester joined the game`,
type these lines into the server console:

    setblock 3 -60 3 minecraft:gold_block
    summon minecraft:pig 5.5 -60 5.5 {NoAI:1b}
    give Tester minecraft:crafting_table 3
    attribute Tester minecraft:player.sneaking_speed base set 0.45
    attribute Tester neoforge:swim_speed base set 1.25
    attribute Tester neoforge:nametag_distance base set 33
    attribute Tester neoforge:creative_flight base set 1

The test then also checks the chunk column, the block, the item, the pig and the
attributes (see `docs/EMPTY_WORLD.md`). Use a fresh world, because the expected values assume default superflat.
