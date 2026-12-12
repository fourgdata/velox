# Velox

Velox is a performance-focused fork of [LarpCity](https://github.com/larpcity/larp)
(`larp`), a compatibility layer that runs an Xbox Series title on Windows from
files the user supplies. Velox is its own build and is not an official LarpCity
release. Bugs found in Velox should not be reported to LarpCity.

**This repository contains no game files, code or assets.** You need your own
copy of the game.

## Goal

Raise the in-world frame rate on 8 GB laptop GPUs (the reference machine is an
RTX 5070 Laptop with an i7-14700HX) from the 20 to 30 fps that LarpCity v1.3.1
gives, toward 40 fps, without visual regressions. Every change is measured
against that baseline with `tools/frame-report/frame_report.py`.

## What Velox changes

- Tracks LarpCity `main`, which carries many performance fixes that are not in
  the v1.3.1 release.
- Release builds use whole-program LTO, a single codegen unit and
  `x86-64-v3` (AVX2) code generation.
- Ships defaults for 8 GB cards in `packaging/user.env` (automatic stream
  budget instead of a fixed one).
- The window title and log say `Velox` so a Velox run is never mistaken for an
  official LarpCity build.

The program keeps LarpCity's file names (`larp.exe`, `LARP_*` variables, the
`Larp\` folder layout), so it drops into an existing LarpCity folder.

## Installing a build

1. Copy your whole `Larp` folder to a new folder, for example `Velox`. Keep
   the original as a fallback.
2. From a Velox build (GitHub Actions, workflow **Velox release build**),
   copy `larp.exe` and the `shader-replace` folder into the copy's `bin\`,
   replacing the old ones.
3. Copy `user.env` from the build next to `options.ini`.
4. In `options.ini`, set `stream_budget = default`.
5. Start `series-s.cmd`. The first start rebuilds the shader cache (it can
   take 30 to 60 minutes). Let it finish once.

## Building

See [docs/larpcity-README.md](docs/larpcity-README.md) for LarpCity's full
build instructions. In short, on Windows with Rust, the Visual Studio 2022 C++
Build Tools and the Windows SDK's `dxc.exe`:

```powershell
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo build --locked --release -p larp
```

## Credits and license

Velox is based on LarpCity by its contributors, which is itself based on
CNF's original `larp`. All of LarpCity's documentation is kept in `docs/`,
and LarpCity's own README is in [docs/larpcity-README.md](docs/larpcity-README.md).

Velox is licensed under the GNU General Public License v3.0 or later, the same
as LarpCity. See [LICENSE](LICENSE).
