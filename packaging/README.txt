Fervor
======

Fervor runs your own copy of an Xbox Series game on Windows. It contains no
game files: you need your own copy of the game.

Made for NVIDIA GeForce RTX cards, desktop and laptop, with Intel or AMD
processors. AMD and Intel graphics cards are not supported.

START
-----
Open Fervor.exe. The pages are tabs along the top; PLAY (and Prepare
shaders, when they need it) stays at the top right on every page.

  Setup tab     Choose the game folder (the one with game_scarlett_master.exe),
                set the high-performance GPU (laptops) and the NVIDIA shader
                heap (asks for administrator once). RTX 20 and 30 cards: a
                button downloads MFG Unlocker and NVIDIA Streamline from their
                authors for DLSS frame generation (experimental; Fervor does
                not ship them). MVFG, Fervor's own frame generator (F10), works
                on any card without them.
  PC check tab  What this PC is (card, processor, memory, display) and the
                settings Fervor recommends for it, each with its reason:
                Recommended, or More FPS (costly effects turned down). Switch
                off what to keep, then Apply.
  Graphics tab  The game's own options (the same as F10 in game), to change
                before starting it.
  Settings tab  Frame rate cap, streaming budget, performance panel, render
                scale, output resolution, CPU cores, crowd and traffic
                density (lower them if busy streets are slow), HDR. Saved
                as you change them.
  Play tab      PLAY, and Prepare shaders: after an update the game builds
                its shaders at its menu (20 to 30 minutes); Prepare shaders
                builds them before you play, with a progress bar, so the
                game then starts straight away.
  Mods tab      Fervor comes without mods: download the ones you want, then add
                their files or their .zip here (or drop them on the window).
                Turn each mod on or off, or all of them at once. If the game
                crashed, its next start is in Safe Mode (no mods, no frame
                generation, windowed); the Play and Mods tabs say so, and
                "Start normally" skips it. Stopping the game from the
                launcher is not a crash.
  Builds tab    Check for updates, and switch between the builds you have. A
                profiling build (for measuring where time goes) is only
                made when one is needed; releases carry the normal build.
  Console tab   The game's log as it is written, with filters for warnings,
                shaders and frame rate; Copy puts the lines shown on the
                clipboard.

In the game: F9 performance panel (press again for the Fervor card: frame
rate, lows, frame graph, GPU, CPU per thread and memory), F10 settings menu.

FROM VELOX
----------
Fervor was called Velox before. Unpack this zip over your Velox folder
and open Fervor.exe: your velox.ini settings are brought over, and the Builds
tab moves Velox.exe, bin\velox-engine.exe and velox.ini to _old\. On the
Setup tab, set the high-performance GPU and the NVIDIA shader heap again:
Windows ties both to the engine's file name, now bin\fervor-engine.exe.

FILES
-----
  Fervor.exe             the launcher
  fervor.ini             its settings (written by the launcher)
  extra.env              optional: extra engine variables, NAME=value a line
  bin\fervor-engine.exe  the engine
  bin\D3D12\             Direct3D 12 Agility SDK (Microsoft)
  bin\dlss\              NVIDIA DLSS, with its license
  bin\*.dll              Visual C++ runtime (Microsoft)
  controls.ini           key bindings (Classic PC layout; F10 -> Controls)
  controls.example.ini   every key binding, explained
  mods\                  your mods: .asi and .dll files load at the start
  cache\                 compiled shaders (do not delete: rebuilding is slow)
  data\                  your SAVES and in-game settings (do not delete)
  logs\play.log          the last session's log

LICENSE
-------
Fervor is free software under the GNU General Public License, version 3 or
later (LICENSE.txt). It comes with ABSOLUTELY NO WARRANTY.
Source code and credits: https://github.com/fervorlabs/fervor
