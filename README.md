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

- **Velox.exe, a launcher** (`apps/velox`): set up the PC (game folder,
  high-performance GPU, NVIDIA shader heap, Defender exclusion), choose the
  settings, start the game, see the last session's frame rate, and install
  or switch builds from this repository's releases.
- Tracks LarpCity `main`, which carries many performance fixes that are not in
  the v1.3.1 release.
- Release builds use whole-program LTO, a single codegen unit and
  `x86-64-v3` (AVX2) code generation.
- A profiling build and `tools/velox/profile.cmd` record where CPU time goes
  on a player's PC (Tracy).
- Everything a player sees says Velox: the launcher, the engine
  (`bin\velox-engine.exe`), the window title and the package files. The code
  keeps LarpCity's internal names (crates, `LARP_*` variables) so LarpCity's
  changes can still be merged in.

## Installing

1. Download the newest `velox-X.Y.Z.zip` from
   [Releases](https://github.com/fourgdata/velox/releases).
2. Unpack it into your Velox folder: an existing LarpCity folder (copy it
   first and keep the original) or the folder of a LarpCity FULL package,
   which carries the runtime files Velox does not ship (`bin\dlss`,
   `bin\fsr`, `bin\D3D12`).
3. Open `Velox.exe`. Your old `options.ini` and `user.env` settings are
   brought over. The Builds tab moves the older package's scripts to `_old\`.
4. On the Setup tab, set the high-performance GPU and the shader heap again
   (both are tied to the engine's file name).
5. Press PLAY. The first start compiles shaders (30 to 60 minutes).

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
