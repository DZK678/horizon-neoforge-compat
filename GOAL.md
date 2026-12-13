# Product goal

Read this before `NEXT_AGENT.md`, `AGENTS.md`, `README.md`, or `docs/HANDOFF.md`.
Where those disagree with this file, this file wins. Older checkpoints are
history. This file changes the goal only. It does not make the client able to
join, and it awards no tracker points. **66/100. CANNOT JOIN.** Steps 12–19
are done. Steps 20–22 and 24 (`items`, `blocks`, `entities`, `resource-semantics`, parallel) and Step 25 (`launcher`, Alone) are next.

## What to build

A Horizon client that can connect to a **Minecraft 1.21.1 / NeoForge 21.1.248**
server, and a stable plug so a later Horizon mod can exchange that mod's own
messages with the NeoForge copy of the same mod already running on the server.

The server keeps its normal NeoForge mods. This repository does not install a
helper mod on that server. Create, Ponder, Sable, and the other rewrites stay
separate projects. They call the plug. They do not each grow their own
connection layer, and they do not require this layer to be redesigned. Grow the
plug only when a message cannot be carried at all.

21.1.248 is the only supported build. Do not claim another 21.1.x build works.
Do not test against the user's auto-updating server.

## Who may enter the world

The client a person would run must keep **both production finish refusals**
until the exit checklist at the bottom is proven on 21.1.248. Do not remove
them as a shortcut.

Tests may go further. A test-only profile may complete configuration and enter
play. That profile must be impossible to select by accident from the production
client.

A throwaway pair may live only under `tests/`. It proves one custom channel. It
is not shipped, and it is not put on a real server.

## Work in this order

**Target modpack scope (`docs/MODPACK_PROTOCOL_AUDIT.md`).** Prioritize the
protocols that pack needs: play-phase custom payloads **and split** (steps
9–12), stock configuration tasks (14–18), blocks/items/entities/recipes
(19–24), then launcher and join (25–30). Do not start Create, Sable, or any
other mod rewrite from this repo. Content mods wait until 19–24 exist.
`neoforge:split` stays in steps 9–12 even though no mod names that channel.
Step 13 (Java split) is done. Fabric payloads through Sinytra
and Simple Voice Chat's UDP voice path are outside this plug. Defer only
custom `IConfigurationTask` handlers.

66/100 is the tracker in `COMPATIBILITY_PROGRESS.md`, not "one step left".
Steps 1–6 and 8–19 do not mean the rest is close. Do not add another no-point
owner regression, timer, or opted-out codec unless it is the current step.

**Server rule.** A step marked **No server** is unit tests, a scripted peer,
pinned Java, or the existing hosted CI. Do not start Minecraft for it.
A step marked **Server** needs an isolated NeoForge **21.1.248** only, empty
world, EULA accepted only in that server's own directory, nothing committed.
Not the user's server. Give those steps to the agent that has a server.
Hosted GitHub Actions is not a Minecraft server.

**Who may do the step.**

- **Strong** means a stronger model. It decides refusal, inventories, and
  whether a row is done. It is the only one that may edit the finish path.
- **Weak ok** means a weaker model may do only the mechanical part named
  there. It may not close the row, change points, edit `GOAL.md`, edit the
  finish path, merge, or write that the client can join.
- **Alone** means one agent. Do not run it beside another **Alone** step.
- **Parallel** means a second agent on its own branch, touching only the
  files that step names. Two agents never share a branch.

**One connection agent.** Steps 9–12, 18, 25, and 26–29 touch the owner, the
loader, or the Horizon patch. Those are **Alone** and not parallel with each
other. Steps 9–12, 18, and 19 are done; the next **Alone** connection step is 25 (`launcher`).

**Done as local or test-profile work (not tracker-complete):**

1. **Enum inventory for the test profile.** Done locally. **No server.**
   The `enums` row is now closed by step 16 (hosted run 48959252916).
2. **Stock configuration on the test profile.** Done locally. **No server.**
3. **Test-only play.** Done against a scripted peer. **No server.**
4. **The plug.** Public API exists. **No server.**
5. **Scripted plug proof.** Scripted pair is done. **No server** for that.
   The leftover live echo is **Server. Weak ok** to run the existing script
   only. Optional. Not parallel with step 26. Not `fixture-join`.
6. **Test-profile empty world.** One loopback run already happened.
   **Server, already run.** Do not repeat it. It is not a production join.

**Not done. Do not skip ahead of an Alone step that is already in progress.**

7. **Leave the finish path alone.** **No server. Strong. Alone.** Nobody
   implements this. Production finish is step 29.
8. **`routing` (2).** Done. Hosted run credited the row. **No server.**
   Do not redo it.
9. **`owner` play half (4).** Done (hosted run 47715098048). **No server.**
   Do not redo it.
10. **`split-authority` (2).** Done (hosted run 47733949661). **No server.**
    Do not redo it.
11. **`transport-budgets` (3).** Done (hosted run 47811163134). **No server.**
    Do not redo it.
12. **`transport-runtime` (3).** Done (hosted run 48773459781). **No server.**
    Do not redo it.
13. **`java-split` (2).** Done (`4eab2df`). **No server.** Do not redo it.
14. **`config-files` (3).** Done (hosted run 48906740172). **No server.**
    Do not redo it.
15. **`data-maps` (3).** Done (hosted run 48958436817). **No server.**
    Do not redo it.
16. **`enums` (3).** Done (hosted run 48959252916). **No server.**
    Do not redo it.
17. **`host-flags` (3).** Done (hosted run 48959252916). **No server.**
    Do not redo it.
18. **`task-order` (2).** Done (hosted run 48981374910). **No server.**
    Do not redo it.
19. **`content-transaction` (4).** Done (hosted run 49037604786). **No server.**
    Do not redo it.
20. **`items` (4).** **No server. Strong. Parallel with 21, 22, 24** after
    19, in item files only. **Weak ok** to add fixture vectors after the
    codec and the refusal rules exist.
21. **`blocks` (5).** **No server. Strong. Parallel with 20, 22, 24** after
    19. **Weak ok** for extra fixtures only. The empty-world decode is not
    this row.
22. **`entities` (3).** **No server. Strong. Parallel with 20, 21, 24**
    after 19. **Weak ok** for extra fixtures only.
23. **`recipes-tags` (4).** **No server. Strong. Alone** after 20–22.
    **Weak ok** to fill an audit table. Not ok to decide implement versus
    reject.
24. **`resource-semantics` (2).** **No server. Strong. Parallel with 20–22**
    after 19. A matching hash is not enough.
25. **`launcher` (2).** **No server. Strong. Alone.** After 12 and 18.
    Keep the profile across reconnect, transfer, and reconfiguration. No
    vanilla fallback.
26. **`baseline-join` (3).** **Server. Strong. Alone.** After 18 and 25.
    Production client, not the test profile. Retained log. Exact versions.
27. **`fixture-join` (3).** **Server. Strong. Alone.** After 26. One channel
    on that isolated server. No helper mod. Not Create, Ponder, or Sable.
28. **`live-lifecycle` (2).** **Server. Strong. Alone.** After 26, not beside
    27. Timeout, malformed, unsupported, mid-write failure, clean reconnect.
29. **`finish-proof` (2).** **Server. Strong. Alone.** After 27 and 28.
    Only here may the remaining production finish refusal be removed, then
    rerun 26–28 on that exact source. Still 21.1.248 only.
30. **Rewrite readiness (4).** **No server. Weak ok** to draft the docs from
    the retained logs. **Strong** must accept the readiness sentence. Do not
    start another world if those logs exist. 100/100 does not rewrite mods.

## Exit checklist

All of these are required before anyone writes that the client can join.
They are steps 26–29, not step 7:

- Stock 21.1.248 configuration completes for real, including enums, not by
  skipping tasks.
- The production client enters play on an isolated 21.1.248 server and stays
  through an empty-world spawn.
- A later mod can use the plug, proven by the throwaway test pair, without a
  server-side helper and without rewriting the connection layer.

Tracker rows still change only when that row's existing evidence rule is met.
Steps in this file do not award points.

## Still forbidden

Merging, force-pushing, rewriting individual mods, testing the user's server,
claiming 21.1.x in general, inventing a host inventory, acknowledging an
unsupported task, and treating the tracker percent as closeness to joining.

Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.
