# Fervor

Fervor (formerly Velox) is a performance-focused fork of LarpCity
(`larpcity/larp`, no longer online), a compatibility layer that runs an Xbox
Series title on Windows from files the user supplies. Fervor is its own build
and was never an official LarpCity release.

**This repository contains no game files, code or assets.** You need your own
copy of the game.

## Requirements

- **An NVIDIA GeForce RTX card, desktop or laptop.** Fervor is built and
  tuned for NVIDIA only (DLSS, Reflex, the NVIDIA shader heap). AMD and Intel
  graphics cards are not supported.
- **An Intel or AMD processor** with AVX2 (x86-64-v3). The game was made for
  the console's AMD processor; Fervor turns its AMD-only instructions into
  native code on Intel CPUs and keeps the game on the performance cores of
  Intel's hybrid CPUs. AMD Ryzen CPUs run it as they are.
- Windows 10 or 11, 64-bit.

## Goal

Higher and steadier in-world frame rates on NVIDIA GeForce RTX cards, desktop
and laptop, with Intel or AMD processors, without visual regressions. Every
change is measured with `tools/frame-report/frame_report.py`. The numbers so
far come from an RTX 5070 Laptop (8 GB) with an i7-14700HX, where LarpCity
v1.3.1 gave 20 to 30 fps in the city.

## What Fervor changes

- **Fervor.exe, a launcher** (`apps/fervor`): set up the PC (game folder,
  high-performance GPU, NVIDIA shader heap, Defender exclusion), choose the
  settings, start the game, see the last session's frame rate, and install
  or switch builds from this repository's releases.
- Carries LarpCity `main` as of December 2026, with many performance fixes
  that were not in its v1.3.1 release.
- **Intel CPUs:** the game's `clzero` memory-clearing loops (an AMD-only
  instruction, which faulted on every run on Intel) become native code when
  the game loads.
- **Busy streets:** a game thread refused streamed memory 16 times in a row
  waits for memory to be given back instead of retrying over a million times
  a second, and two new settings, **Crowd density** and **Traffic density**
  (F10 and the launcher), lower the processor's load where it is heaviest.
- **Card memory:** render targets are placed in heaps of their own
  (LarpCity's `LARP_COMMITTED_RT_PLACED_TEST`, on by default in Fervor): on the
  NVIDIA driver a committed render target takes three times its size of the
  card's memory.
- **Intel hybrid CPUs:** the game's threads stay on the P-cores, and storage
  decompression moves to the E-cores so it no longer takes their time
  (`LARP_BG_ECORES=0` turns it off). The game's command-list recording
  threads run at its job threads' priority (LarpCity's
  `LARP_OPT_RECORD_PRIORITY`, on by default in Fervor), and its threads flush
  denormal floats to zero, which spares the CPU's slow path for them
  (`LARP_DENORMALS=keep` turns it off).
- **Deferred command lists (opt-in):** the game's command-list calls only
  write their arguments down, and Fervor's own threads translate them for
  Direct3D 12, bound to the P-cores, so the game's threads go back to the
  game sooner (LarpCity's `LARP_DEFER_LISTS`). Copies of buffers no longer
  wait for the card's render-target and depth work to drain (LarpCity's
  `LARP_SCOPED_COPY_BARRIER`). Velox 0.7.0 turned both on; from Velox 0.7.1
  they are off again while a texture and model corruption seen on 0.7.0 is
  looked into. Either can be turned on with `=1` in `extra.env`.
- **Less RAM in use:** the NVIDIA driver maps its shader cache files into the
  game and the pages it read while the pipelines were made stayed counted as
  RAM in use for the whole session (gigabytes on a large cache). Fervor gives
  them back to Windows' standby list once in the first ten minutes; the
  driver gets them back at once if it reads them again
  (`LARP_DRIVER_CACHE_TRIM=0` turns it off). Once the game is in play,
  Fervor also lets go of the translated shader code it held for every
  shader (some 0.7 GB): a pipeline made later reads its shaders' code back
  from the shader cache on disk (`LARP_SHED_DXIL=0` keeps it all).
  `logs\play.log` says how much was given back and where the rest of the
  process's memory lies.
- **A complete package:** each release carries the Direct3D 12 Agility SDK,
  NVIDIA DLSS (super resolution, ray reconstruction, frame generation) and the
  Visual C++ runtime, checked against pinned hashes when it is built.
- Release builds use whole-program LTO, a single codegen unit and
  `x86-64-v3` (AVX2) code generation.
- A profiling build and `tools/fervor/profile.cmd` record where CPU time goes
  on a player's PC (Tracy). The release workflow builds it only when its
  `tracy` input is set, so releases carry just the build to play.
- **Fervor's own F10 menu:** dark carbon with red for what is picked, flat
  square tabs (the one shown in solid red), section names in red and Segoe UI
  throughout; the classic panel (M) has the same colours with "FERVOR" in its
  title. The frame rate in the performance panels (F9) is red.
- **The Fervor card (F9):** F9 goes from the one-line panel to a card and then
  off. The card shows the frame rate large, the frame time, the last minute's
  average, 1 % and 0.1 % lows and best second, and a graph of the last frames'
  times with the 30 and 60 fps lines; then the graphics card (its name, load,
  time a frame, draws, and its memory by what uses it), the processor (its
  name, a bar for each thread's load, and the game's share) and the memory
  (the game's and the system's). The upscaler and frame generation sit in its
  head. It is painted on a thread of its own, four times a second.
- **Discord:** while the game runs, the player's Discord profile shows
  "Playing Fervor" with Fervor's logo, the console the game runs as, the frame
  rate and the time played. It talks only to the Discord app on the same PC;
  the launcher's Settings tab turns it off (`LARP_DISCORD=0`).
- **The launcher before the game:** a PC check that reads the card, the
  processor, the memory and the display (`fervor-engine.exe recommend --tsv`)
  and recommends settings for them with their reasons (Recommended or More
  FPS), applied with one button; a Graphics page with every option of the
  game's own menu, read from the comments of its `settings.ini`; and Prepare
  shaders, which runs LarpCity's preload run (`LARP_PRELOAD=1`) with the
  same variables as Play and shows its progress (`LARP_PRELOAD_PROGRESS`), so
  the game starts without building its shaders at the menu.
- **The launcher's look:** pages as tabs along the top with PLAY at the top
  right, settings as full-width rows (name, what it does, its control on the
  right) with switches, a Console page that shows the game's log as it is
  written (filters for warnings, shaders and frame rate), and a status bar
  with what Fervor is doing and the versions.
- Everything a player sees says Fervor: the launcher, the engine
  (`bin\fervor-engine.exe`), the window title, the F10 menu's words and the
  package files. The code still uses LarpCity's internal names (crates,
  `LARP_*` variables).

## Installing

1. Download the newest `fervor-X.Y.Z.zip` from
   [Releases](https://github.com/fervorlabs/fervor/releases).
2. Unpack it into a new, empty folder (or over an existing Fervor folder). It
   runs on its own: no LarpCity files are needed.
3. Open `Fervor.exe`. On the Setup tab, choose the game folder, set the
   high-performance GPU and the NVIDIA shader heap.
4. Coming from a Velox folder? Unpack over it: the launcher reads your
   `velox.ini`, saves it as `fervor.ini`, and the Builds tab moves Velox's
   launcher, engine and settings file to `_old\`. Set the high-performance GPU
   and the shader heap again on the Setup tab: both are tied to the engine's
   file name, which is now `fervor-engine.exe`. Coming from a LarpCity folder
   instead? Unpack over a copy of it: your
   `options.ini` and `user.env` settings are brought over, and the Builds tab
   moves the older package's scripts to `_old\`. Set the high-performance GPU
   and the shader heap again (both are tied to the engine's file name).
5. Open the PC check tab and apply the recommended settings, then press PLAY.
   The first start compiles shaders (20 to 30 minutes); after an update,
   Prepare shaders on the Play tab builds them before you play.

## Building

See [docs/larpcity-README.md](docs/larpcity-README.md) for LarpCity's full
build instructions. In short, on Windows with Rust, the Visual Studio 2022 C++
Build Tools and the Windows SDK's `dxc.exe`:

```powershell
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo build --locked --release -p larp
```

## Credits and license

Fervor is based on LarpCity by its contributors, which is itself based on
CNF's original `larp`. The streamed-memory back-off is LarpCity's (#3746). NVIDIA DLSS
is NVIDIA's (`bin\dlss\LICENSE.txt`); the Direct3D 12 Agility SDK and the
Visual C++ runtime are Microsoft's, redistributed under their terms. All of LarpCity's documentation is kept in `docs/`,
and LarpCity's own README is in [docs/larpcity-README.md](docs/larpcity-README.md).

Fervor is licensed under the GNU General Public License v3.0 or later, the same
as LarpCity. See [LICENSE](LICENSE).
