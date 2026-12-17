//! Starts the game with the engine (`bin\fervor-engine.exe`): the variables
//! and arguments it needs, the Fervor folder as its working folder, and its
//! output in `logs\play.log`.

use crate::config::{self, Console, GAME_EXE, Settings};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// No console window for a child (`CREATE_NO_WINDOW`).
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    cmd
}

/// The engine's file name.
pub const ENGINE_EXE: &str = "fervor-engine.exe";

/// Engine switches Fervor turns on for every start; `extra.env`, read after
/// them, can turn each off (`=0`). `FERVOR_COMMITTED_RT_PLACED_TEST`: render
/// targets in a heap of their own (upstream #3285: on the NVIDIA driver a
/// committed one takes three times its size of card memory).
/// `FERVOR_OPT_RECORD_PRIORITY`: the threads that record the command lists
/// raised to the title's job threads' priority (upstream #6004).
///
/// `FERVOR_DEFER_LISTS` (upstream #6273): the title's list calls are written
/// down and translated by threads of ours, so the title hands its lists to the
/// card sooner. `FERVOR_BARRIER_COALESCE`, `FERVOR_DEEP_BARRIERS`,
/// `FERVOR_SYNC_AFTER_COMPUTE` and `FERVOR_OPT_RTV_DEDUP`: fewer and narrower
/// barriers and no repeated render-target binds, so the card waits less
/// between lists. In a city drive on an RTX 5070 Laptop (card-bound) the five
/// together took the median from 25.2 to 27.3 fps and the slowest tenth from
/// 22.6 to 24.9, the card idle per frame from 3.1 to 1.0 ms. Deferred lists
/// alone gave nothing (25.4): the card then waited on its other queues
/// instead, which the barrier switches cut.
///
/// `FERVOR_COPY_BATCH_BARRIERS` and `FERVOR_SCOPED_COPY_BARRIER` (upstream
/// #6560) stay at the engine's default (off): with them on as well, distant
/// trees showed colour noise, the look of a texture read before its copy
/// landed. `extra.env` can still turn either on (`=1`).
const FERVOR_DEFAULTS: [(&str, &str); 7] = [
    ("FERVOR_COMMITTED_RT_PLACED_TEST", "1"),
    ("FERVOR_OPT_RECORD_PRIORITY", "1"),
    ("FERVOR_DEFER_LISTS", "1"),
    ("FERVOR_BARRIER_COALESCE", "1"),
    ("FERVOR_DEEP_BARRIERS", "1"),
    ("FERVOR_SYNC_AFTER_COMPUTE", "1"),
    ("FERVOR_OPT_RTV_DEDUP", "1"),
];

pub fn engine(root: &Path) -> Option<PathBuf> {
    Some(root.join("bin").join(ENGINE_EXE)).filter(|p| p.is_file())
}

pub struct Running {
    pub child: Child,
    log: PathBuf,
}

impl Running {
    /// The exit code once the game has ended; its error output is then
    /// added to the end of `play.log`.
    pub fn poll(&mut self) -> Option<i32> {
        let status = self.child.try_wait().ok()??;
        let err = err_path(&self.log);
        if let Ok(text) = fs::read(&err)
            && let Ok(mut log) = OpenOptions::new().append(true).open(&self.log)
        {
            let _ = log.write_all(&text);
            let _ = fs::remove_file(&err);
        }
        Some(status.code().unwrap_or(-1))
    }

    /// The log the run writes.
    pub fn log(&self) -> &Path {
        &self.log
    }

    /// Stops the game or the shader run from the launcher. That is not a
    /// crash, so the crash marker the engine leaves when it is stopped is
    /// removed: the next start is not in Safe Mode. A run that has already
    /// ended (a crash) keeps its marker.
    pub fn stop(&mut self, root: &Path) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        if self.child.kill().is_ok() {
            let _ = self.child.wait();
            let _ = fs::remove_file(crash_marker(root));
        }
    }
}

/// The engine's crash marker (`apps/engine` `safe_mode`): written at each start
/// and removed when the game closes normally. A start that finds it runs in
/// Safe Mode once: no mods, no frame generation, windowed.
pub fn crash_marker(root: &Path) -> PathBuf {
    root.join("cache").join("safe-mode.marker")
}

/// Whether the next start is in Safe Mode because the last one did not
/// close normally.
pub fn safe_mode_next(root: &Path) -> bool {
    crash_marker(root).is_file()
}

/// Lets the next start be a normal one after all.
pub fn skip_safe_mode(root: &Path) -> io::Result<()> {
    match fs::remove_file(crash_marker(root)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn err_path(log: &Path) -> PathBuf {
    let mut name = log.as_os_str().to_owned();
    name.push(".err");
    PathBuf::from(name)
}

/// The variables a start of the game with `s` sets, in order (`None` takes
/// one away): the folders, Fervor's defaults, the settings, then `extra.env`.
pub fn variables(root: &Path, s: &Settings) -> Vec<(String, Option<String>)> {
    let bin = root.join("bin");
    let path = |p: PathBuf| Some(p.display().to_string());
    let mut vars: Vec<(String, Option<String>)> = vec![
        ("FERVOR_CACHE_DIR".to_owned(), path(root.join("cache"))),
        ("FERVOR_DATA_DIR".to_owned(), path(root.join("data"))),
        ("FERVOR_DLSS_PATH".to_owned(), path(bin.join("dlss"))),
        ("FERVOR_FSR_PATH".to_owned(), path(bin.join("fsr"))),
        ("FERVOR_DS_TRIGGERS".to_owned(), Some("1".to_owned())),
        ("FERVOR_PROMPTS".to_owned(), Some("auto".to_owned())),
        ("FERVOR_TRAINER".to_owned(), Some("1".to_owned())),
    ];
    // Streamline from the launcher's RTX 20/30 download (`fgpack`), which the
    // engine does not look for in the Fervor folder by itself.
    if let Some(dir) = crate::fgpack::streamline_dir(root) {
        vars.push(("FERVOR_STREAMLINE_DIR".to_owned(), path(dir)));
    }
    for (name, value) in FERVOR_DEFAULTS {
        vars.push((name.to_owned(), Some(value.to_owned())));
    }
    for (name, value) in config::engine_env(s) {
        vars.push((name.to_owned(), value));
    }
    if let Ok(text) = config::read_or_empty(&root.join("extra.env")) {
        vars.extend(config::env_assignments(&text));
    }
    vars
}

/// The value a start with `s` gives the variable `name`, if any.
pub fn variable(vars: &[(String, Option<String>)], name: &str) -> Option<String> {
    vars.iter()
        .rev()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| v.clone())
}

/// The engine's command to start the game with `s`, its output to `log`:
/// the same for playing and for preparing shaders, so that both read the
/// same variables and the shader cache keys they make are the same.
fn game_command(root: &Path, s: &Settings, log: &Path) -> Result<Command, String> {
    let game = config::game_dir(root).ok_or("No game folder yet: pick it on the Setup tab.")?;
    let title = Path::new(&game).join(GAME_EXE);
    if !title.is_file() {
        return Err(format!(
            "{} is missing: pick the game folder again on the Setup tab.",
            title.display()
        ));
    }
    let exe =
        engine(root).ok_or("The engine is missing from bin: install a build on the Builds tab.")?;
    for dir in [
        root.join("cache"),
        root.join("data"),
        root.join("logs"),
        crate::mods::folder(root),
    ] {
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    crate::controls::write_if_missing(root)
        .map_err(|e| format!("{}: {e}", root.join("controls.ini").display()))?;

    let mut cmd = Command::new(&exe);
    // Only these variables: none taken over from the launcher's own.
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("FERVOR_")
        {
            cmd.env_remove(name);
        }
    }
    for (name, value) in variables(root, s) {
        match value {
            Some(v) => cmd.env(name, v),
            None => cmd.env_remove(name),
        };
    }
    cmd.arg("run").arg(&title).arg("--execute");
    if s.console == Console::SeriesS {
        cmd.args(["--console", "series-s"]);
    }
    if let Some(mb) = s.stream_budget_mb {
        cmd.args(["--stream-budget", &mb.to_string()]);
    }
    cmd.arg("--");
    if !s.intro {
        cmd.arg("-skipToIIS");
    }
    let out = File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = File::create(err_path(log)).map_err(|e| format!("{}: {e}", log.display()))?;
    cmd.current_dir(root)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    hidden(&mut cmd);
    Ok(cmd)
}

/// The value of `FERVOR_SAFE_MODE` the Play page's "Start in Safe Mode" box
/// gives: the engine's light Safe Mode (no mods, no frame generation,
/// windowed), with the normal shaders, budgets and console kept.
pub const SAFE_MODE_BOX: &str = "recovery";

/// The command to play with `s`: the game's command, and the light Safe
/// Mode while the box is ticked. It is set last, so it wins over a
/// `FERVOR_SAFE_MODE` line in `extra.env`.
fn play_command(root: &Path, s: &Settings, log: &Path) -> Result<Command, String> {
    let mut cmd = game_command(root, s, log)?;
    if s.safe_mode {
        cmd.env("FERVOR_SAFE_MODE", SAFE_MODE_BOX);
    }
    Ok(cmd)
}

pub fn start(root: &Path, s: &Settings) -> Result<Running, String> {
    let log = root.join("logs").join("play.log");
    let child = play_command(root, s, &log)?
        .spawn()
        .map_err(|e| format!("Could not start the engine: {e}"))?;
    Ok(Running { child, log })
}

/// Starts a preload run (`FERVOR_PRELOAD=1`): the game starts as it does to
/// play, the engine makes every shader and pipeline the earlier runs
/// listed, keeps them on disk, writes its count to `progress` as it goes,
/// and leaves before the game takes any input. Its output goes to
/// `logs\prepare.log`, so the last session's `play.log` stays.
pub fn prepare(root: &Path, s: &Settings, progress: &Path) -> Result<Running, String> {
    let log = root.join("logs").join("prepare.log");
    let _ = fs::remove_file(progress);
    let child = game_command(root, s, &log)?
        .env("FERVOR_PRELOAD", "1")
        .env("FERVOR_PRELOAD_PROGRESS", progress)
        .spawn()
        .map_err(|e| format!("Could not start the engine: {e}"))?;
    Ok(Running { child, log })
}

/// Opens a folder (or a file with its Windows handler) in Explorer.
pub fn open(path: &Path) -> io::Result<()> {
    hidden(Command::new("explorer.exe").arg(path))
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("fervor-launch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("cache")).unwrap();
        root
    }

    #[test]
    fn the_crash_marker_means_safe_mode_until_skipped() {
        let root = temp("marker");
        assert!(!safe_mode_next(&root));
        fs::write(crash_marker(&root), "fervor-safe-mode-marker=1\n").unwrap();
        assert!(safe_mode_next(&root));
        skip_safe_mode(&root).unwrap();
        assert!(!safe_mode_next(&root));
        // Nothing to remove is not an error.
        skip_safe_mode(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// The box gives play starts the light Safe Mode, over `extra.env`, and
    /// never a shader preparing run.
    #[test]
    fn the_safe_mode_box_reaches_play_starts_only() {
        let root = temp("box");
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(GAME_EXE), "").unwrap();
        fs::write(root.join("game-dir.txt"), game.display().to_string()).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin").join(ENGINE_EXE), "").unwrap();
        fs::write(root.join("extra.env"), "FERVOR_SAFE_MODE=0\n").unwrap();
        let log = root.join("logs").join("play.log");
        let safe = |cmd: &Command| {
            cmd.get_envs()
                .filter(|(n, _)| *n == "FERVOR_SAFE_MODE")
                .last()
                .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        };
        let ticked = Settings {
            safe_mode: true,
            ..Settings::default()
        };
        assert_eq!(safe(&play_command(&root, &ticked, &log).unwrap()).as_deref(), Some(SAFE_MODE_BOX));
        assert_eq!(safe(&game_command(&root, &ticked, &log).unwrap()).as_deref(), Some("0"));
        assert_eq!(
            safe(&play_command(&root, &Settings::default(), &log).unwrap()).as_deref(),
            Some("0")
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The faster list and barrier switches reach every start, `extra.env`
    /// turns any of them off, and the two copy switches stay unset.
    #[test]
    fn the_speed_switches_are_on_unless_extra_env_says_off() {
        let root = temp("speed");
        let on = variables(&root, &Settings::default());
        for name in [
            "FERVOR_DEFER_LISTS",
            "FERVOR_BARRIER_COALESCE",
            "FERVOR_DEEP_BARRIERS",
            "FERVOR_SYNC_AFTER_COMPUTE",
            "FERVOR_OPT_RTV_DEDUP",
        ] {
            assert_eq!(variable(&on, name).as_deref(), Some("1"), "{name}");
        }
        for name in ["FERVOR_COPY_BATCH_BARRIERS", "FERVOR_SCOPED_COPY_BARRIER"] {
            assert_eq!(variable(&on, name), None, "{name}");
        }
        fs::write(root.join("extra.env"), "FERVOR_DEFER_LISTS=0\r\n").unwrap();
        let off = variables(&root, &Settings::default());
        assert_eq!(variable(&off, "FERVOR_DEFER_LISTS").as_deref(), Some("0"));
        assert_eq!(variable(&off, "FERVOR_DEEP_BARRIERS").as_deref(), Some("1"));
        let _ = fs::remove_dir_all(&root);
    }

    /// Stopping a run from the launcher removes the marker; a run that has
    /// already ended on its own (a crash) keeps it.
    #[cfg(unix)]
    #[test]
    fn stopping_is_not_a_crash() {
        let root = temp("stop");
        let log = root.join("play.log");
        fs::write(crash_marker(&root), "x").unwrap();
        let mut ended = Running {
            child: Command::new("true").spawn().unwrap(),
            log: log.clone(),
        };
        let _ = ended.child.wait();
        ended.stop(&root);
        assert!(safe_mode_next(&root));
        let mut running = Running {
            child: Command::new("sleep").arg("30").spawn().unwrap(),
            log,
        };
        running.stop(&root);
        assert!(!safe_mode_next(&root));
        assert!(running.child.try_wait().unwrap().is_some());
        let _ = fs::remove_dir_all(&root);
    }
}
