# Licensing facts for the Sunrise port

This page records facts. It is not legal advice, and it does not say that the licences
below can be combined.

| Material | Revision | Licence stated there |
| --- | --- | --- |
| [Sunrise](https://github.com/sunrise-org/sunrise) | `dca5dfb078b2274d7c4fbae886736a347d5dfae9` | PolyForm Shield 1.0.0 with the Sunrise Additional Terms 1.0 (`LICENSE`), except what the next two rows name |
| Sunrise code already present at `de8b4e2526df9d7f611515b78123a26a3914176f` | that commit | MIT (`LICENSES/MIT-Horizon.txt`), or for third-party parts the licence in `THIRD_PARTY_NOTICES.md` |
| Code Sunrise imported later | listed in its `LICENSES/IMPORTS` | the licence listed there |
| [Horizon](https://github.com/rdbtCVS/horizon) | `ae632edf48f6cae3ba52a5c81523ec712488c9cc` | LGPL-3.0-or-later (`LICENSE`, `Cargo.toml`) |
| Horizon up to that same earlier commit | `de8b4e2526df9d7f611515b78123a26a3914176f` | MIT (`LICENSE`, `Cargo.toml`) |
| This repository's Horizon patch, `../horizon-early-configuration.patch` | this repository | LGPL-3.0-or-later ([../NOTICE.md](../NOTICE.md)) |
| The Python scripts in this directory | this repository | MIT ([../../LICENSE](../../LICENSE)) |

`sunrise-neoforge.patch`, once it exists, contains Sunrise context lines, code ported from
Horizon at `ae632edf` and code ported from the Horizon patch. The scripts' MIT licence does
not extend to it.

Two more facts bear on that patch:

- Of the Horizon adapter files the port starts from, some are byte-identical at
  `de8b4e2526` and `ae632edf`, and the others changed in between. `git diff` between the two
  commits shows which. `../../provenance/sunrise.json` lists the files with their hashes.
- Sunrise's `CONTRIBUTING.md` at the pinned commit lists LGPL code among the sources its
  contributors may not read, copy or adapt. A patch containing LGPL code therefore does not
  meet Sunrise's own rule for contributions.

## Open question for the maintainers

Whether, and under which terms, a patch that combines these sources, or a program built from
it, may be distributed is **not settled here**. The maintainers must decide it before the
patch or a build of it is published. Until then nothing in this repository claims that the
licences are compatible.

No endorsement by the Sunrise or Horizon projects is implied. No Minecraft or NeoForge
source, binaries or assets are included.
