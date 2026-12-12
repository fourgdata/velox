Velox
=====

Velox runs your own copy of an Xbox Series game on Windows. It contains no
game files: you need your own copy of the game.

START
-----
Open Velox.exe.

  Setup tab     Choose the game folder (the one with game_scarlett_master.exe),
                set the high-performance GPU (laptops) and the NVIDIA shader
                heap (asks for administrator once).
  Settings tab  Frame rate cap, streaming budget, performance panel, render
                scale, output resolution, CPU cores, HDR.
  Play tab      PLAY. The first start after an update compiles shaders, which
                takes 30 to 60 minutes. Let it finish once.
  Builds tab    Check for updates, and switch between the normal build and the
                profiling build (for measuring where time goes).

In the game: F9 performance panel, F10 settings menu.

FILES
-----
  Velox.exe              the launcher
  velox.ini              its settings (written by the launcher)
  extra.env              optional: extra engine variables, NAME=value a line
  bin\velox-engine.exe   the engine
  cache\                 compiled shaders (do not delete: rebuilding is slow)
  data\                  your SAVES and in-game settings (do not delete)
  logs\play.log          the last session's log

LICENSE
-------
Velox is free software under the GNU General Public License, version 3 or
later (LICENSE.txt). It comes with ABSOLUTELY NO WARRANTY.
Source code and credits: https://github.com/fourgdata/velox
