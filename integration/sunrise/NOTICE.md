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

`sunrise-neoforge.patch` contains Sunrise context lines, code ported from
Horizon at `ae632edf` and code ported from the Horizon patch. The scripts' MIT licence does
not extend to it.

Two more facts bear on that patch:

- Of the Horizon adapter files the port starts from, some are byte-identical at
  `de8b4e2526` and `ae632edf`, and the others changed in between. `git diff` between the two
  commits shows which. [PROVENANCE.md](PROVENANCE.md) lists it file by file, and
  `../../provenance/sunrise.json` has the files' hashes.
- Sunrise's `CONTRIBUTING.md` at the pinned commit lists LGPL code among the sources its
  contributors may not read, copy or adapt. A patch containing LGPL code therefore does not
  meet Sunrise's own rule for contributions.

## Licence change this port needs

`sunrise-neoforge.patch` puts LGPL-3.0-or-later code (Horizon after `de8b4e2526`, and this
repository's Horizon patch) into Sunrise files that are under PolyForm Shield 1.0.0 with the
Sunrise Additional Terms. Each licence asks that the combined work stay under its own terms, so
as they stand they do not fit together. This has nothing to do with competing with Sunrise.

The change that would settle it: **the copyright holders of the LGPL parts also offer those parts
under the MIT licence for the Sunrise port.** MIT code may be included in a Sunrise fork, and it
is the licence the same Horizon code had up to `de8b4e2526`. Until they agree, those parts remain
LGPL-3.0-or-later; nothing here relicenses anybody's work.

The patch is published for review with this notice. Do not offer it to Sunrise as a contribution:
its rules exclude LGPL code.

The Sunrise context and changes in the patch come with these terms:
<https://github.com/sunrise-org/sunrise/blob/dca5dfb078b2274d7c4fbae886736a347d5dfae9/LICENSE>

Required Notice: Copyright The Sunrise contributors (https://github.com/sunrise-org/sunrise)

No endorsement by the Sunrise or Horizon projects is implied. No Minecraft or NeoForge
source, binaries or assets are included.
