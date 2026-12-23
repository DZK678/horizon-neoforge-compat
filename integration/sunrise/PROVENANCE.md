# Where the code in the Sunrise patch comes from

For the licence question in [NOTICE.md](NOTICE.md). "MIT ref" is Horizon `de8b4e2526`, the last
commit under MIT. "Later" is Horizon after it, up to `ae632edf`, under LGPL-3.0-or-later.

## NeoForge layer: LGPL-3.0-or-later

Ported from this repository's `integration/horizon-early-configuration.patch`. Everything in the
patch that the next section does not list belongs here or was written for Sunrise in this port:
the ordered connection and framing, the queued writer and ledger, the reconnect tag, `net.rs` and
its `early_configuration`, `ordered_owner`, `launcher_runtime` and `explicit_*` modules, the
NeoForge attribute and command hooks, and their tests. Ported files keep their SPDX headers.

## 1.21.1 adapter: mostly MIT-era Horizon

Counts compare trimmed lines longer than 4 characters after renaming horizon to sunrise, so they
are approximate: MIT ref / later / new or changed in this port. Paths are under
`crates/sunrise-protocol/src/`.

| File | Horizon source | Counts | Later hunks present in the port |
|---|---|---|---|
| `adapter.rs` | same | 88/2/57 | `mod splash_sound`; `pinned_ids` visibility |
| `adapter/session.rs` | same | 253/0/51 | none (the later hunks are 1.20.x contexts and their test) |
| `adapter/ids.rs` | same | 177/0/145 | none (`synced*` not ported) |
| `adapter/pinned_ids.rs` | same | 100/4/3 | `DRAGON_BREATH`, `EFFECT`, `FLASH`, `INSTANT_EFFECT` |
| `adapter/splash_sound.rs` | same | 0/73/0 | **whole file**: absent at the MIT ref |
| `adapter/translate.rs` | same | 471/2/169 | none of substance (two `) => {` lines) |
| `adapter/translate/tests.rs` | tests in `translate.rs` | 269/0/210 | none |
| `adapter/translate/v1_21_10.rs` | inline module there | 34/0/6 | none |
| `adapter/translate/v1_21_11.rs` | inline module there | 152/2/14 | the `(17..0xFE)` index guard and its comment |
| `adapter/translate/v26_1.rs` | inline module there | 104/0/7 | none |
| `adapter/translate/v1_21_1.rs` | same | 404/0/6 | none (the one later line removed) |
| `adapter/translate/v1_21_1/boats.rs` | same, unchanged since MIT | 290/0/6 | none |
| `adapter/translate/v1_21_1/recipes.rs` | same | 386/1/43 | `mod tests;` |
| `adapter/translate/v1_21_1/recipes/tests.rs` | inline tests at the MIT ref | 243/1/0 | the move to a file; same text apart from formatting |
| `adapter/translate/v1_21_3.rs` | same, unchanged since MIT | 121/0/15 | none |
| `adapter/translate/v1_21_4.rs` | same, unchanged since MIT | 487/0/74 | none |
| `adapter/translate/v1_21_5.rs` | same, unchanged since MIT | 132/0/23 | none |
| `adapter/translate/v1_21_8.rs` | same, unchanged since MIT | 233/0/31 | none |
| `adapter/v1_21_1.rs` | same, unchanged since MIT | 65/0/1 | none |
| `adapter/v1_21_1_ids.rs` | same, plus 1.20.3/1.21.4/1.21.5/1.21.8 tables, all unchanged since MIT | 463/0/59 | none |
| `item/v1_21_1.rs` | same | 421/1/59 | `wrapping_sub` in the instrument and sound readers |
| `item/v1_21_4.rs` | same | 137/7/277 | `jukebox_playable` in `TOOLTIP_FLAGS`; reading a dropped component's flag; `wrapping_sub` in the holder set; the jukebox test |
| `item/v1_21_5.rs` | same | 21/0/53 | none (the later equip-sound hunks are not ported) |
| `adapter/text.rs`, `adapter/translate/registries.rs` and its tests, `item/typed_data.rs` | none | new | - |

So the only later (LGPL) adapter code is the whole of `adapter/splash_sound.rs` and the few lines
named in the last column. Hooks in Sunrise's own files (`buf.rs`, `item.rs`, `item/skip.rs`,
`entity_data.rs`, `packets/play.rs`, `play/commands.rs`, `play/merchant.rs`) were written for
Sunrise. In `entity_data.rs`, `Particle::read_older` and `float_rgb` do what later Horizon hunks
do.
