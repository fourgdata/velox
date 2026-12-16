//! Prepare shaders: a preload run of the engine (`launch::prepare`) makes
//! every shader and pipeline the game listed in earlier runs before the
//! player presses Play, so the game starts warm instead of building them
//! at its menu (20 to 30 minutes after an update).
//!
//! The launcher keeps a note, `cache\fervor-shaders.txt`, of what the last
//! complete build of them was made for: the engine and the start's
//! variables and console. While the note matches, the shaders are ready.

use crate::config::{Console, Settings, read_or_empty};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The list the game's earlier runs left (`created-pipelines.bin`): its
/// size, `None` when there is none yet.
pub fn listed_bytes(root: &Path) -> Option<u64> {
    let file = root
        .join("cache")
        .join("pipelines")
        .join("created-pipelines.bin");
    std::fs::metadata(file).ok().map(|m| m.len())
}

/// The file the engine writes its count to while preparing.
pub fn progress_file(root: &Path) -> PathBuf {
    root.join("cache").join("fervor-prepare-progress.txt")
}

fn note_file(root: &Path) -> PathBuf {
    root.join("cache").join("fervor-shaders.txt")
}

/// The engine's count, as `progress_file` holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub made: u64,
    pub of: u64,
    pub shaders_made: u64,
    pub shaders_of: u64,
    /// All are made; the engine is writing the last to disk.
    pub saving: bool,
}

impl Progress {
    pub fn parse(text: &str) -> Option<Progress> {
        let mut words = text.split_whitespace();
        let mut number = || words.next()?.parse::<u64>().ok();
        let (made, of, shaders_made, shaders_of) = (number()?, number()?, number()?, number()?);
        let saving = text.contains("saving");
        Some(Progress {
            made,
            of,
            shaders_made,
            shaders_of,
            saving,
        })
    }

    pub fn read(root: &Path) -> Option<Progress> {
        Progress::parse(&std::fs::read_to_string(progress_file(root)).ok()?)
    }

    /// The part done, 0 to 1: the shaders to translate weigh as much as the
    /// pipelines (a translation takes about as long as a pipeline's build).
    pub fn fraction(&self) -> f32 {
        if self.saving {
            return 1.0;
        }
        let done = self.made + self.shaders_made;
        let all = self.of + self.shaders_of;
        if all == 0 {
            0.0
        } else {
            (done as f64 / all as f64).clamp(0.0, 1.0) as f32
        }
    }

    /// The time left at the rate so far, once there is a rate to go by.
    pub fn left(&self, elapsed: Duration) -> Option<Duration> {
        let f = f64::from(self.fraction());
        if !(0.02..1.0).contains(&f) || elapsed < Duration::from_secs(20) {
            return None;
        }
        Some(Duration::from_secs_f64(
            elapsed.as_secs_f64() * (1.0 - f) / f,
        ))
    }
}

/// `extra.env` switches that change no shader and no pipeline: the engine
/// keeps its prepared pipelines when one of them changes (each is in its
/// runtime-only list or its list of places, `larp-gpu` `pipeline::manifest`),
/// so turning one on or off does not make the shaders "not prepared" here
/// either. Only the ones Fervor's own notes and tests set.
const RUNTIME_ONLY: &[&str] = &[
    "LARP_COMMITTED_RT_PLACED_TEST",
    "LARP_OPT_RECORD_PRIORITY",
    "LARP_DEFER_LISTS",
    "LARP_SCOPED_COPY_BARRIER",
    "LARP_BARRIER_COALESCE",
    "LARP_DEEP_BARRIERS",
    "LARP_SYNC_AFTER_COMPUTE",
    "LARP_COPY_BATCH_BARRIERS",
    "LARP_OPT_RTV_DEDUP",
    "LARP_KEPT_MIPS_MB",
    "LARP_SUBRENDER_WORKERS",
    "LARP_LOG",
    "LARP_CARD_TIMES",
    "LARP_FG_MIDFRAME",
    "LARP_EVEN_PACING",
    "LARP_VIEW_AGE",
    "LARP_DSP_REVERB",
    "LARP_SKIP_INTRO",
    "LARP_SKIP_BINK",
    "LARP_PERF_OVERLAY",
    "LARP_CONTROLS",
    "LARP_PROMPTS",
    "LARP_MOUSE_CAMERA",
    "LARP_HUD_LOG",
    "LARP_PUZZLE_HUD",
    "LARP_STICK_PUZZLE",
    "LARP_DLSS_PATH",
];

/// Whether an `extra.env` line can change what the shaders are built for.
fn changes_shaders(line: &str) -> bool {
    let line = line.to_ascii_uppercase();
    let name = line.split('=').next().unwrap_or("").trim();
    name.starts_with("LARP_")
        && !RUNTIME_ONLY.contains(&name)
        && !name.starts_with("LARP_LOG_")
        && !name.starts_with("LARP_PRELOAD_")
}

/// What the shaders are built for: the engine (its checksum file, else its
/// size and time), the console, the output size and every `LARP_` line of
/// `extra.env` that can change the translation or a pipeline.
pub fn fingerprint(root: &Path, s: &Settings) -> String {
    let bin = root.join("bin");
    let engine = crate::launch::engine(root);
    let sum = engine
        .as_ref()
        .and_then(|e| {
            let name = e.file_name()?.to_string_lossy().into_owned();
            std::fs::read_to_string(bin.join(format!("{name}.sha256"))).ok()
        })
        .map(|t| t.split_whitespace().next().unwrap_or("").to_owned())
        .filter(|t| !t.is_empty());
    let engine_id = sum.unwrap_or_else(|| {
        engine
            .and_then(|e| std::fs::metadata(e).ok())
            .map(|m| {
                let secs = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                format!("{}-{secs}", m.len())
            })
            .unwrap_or_default()
    });
    let extra = read_or_empty(&root.join("extra.env")).unwrap_or_default();
    let mut switches: Vec<String> = extra
        .lines()
        .map(str::trim)
        .filter(|l| changes_shaders(l))
        .map(|l| l.replace(' ', ""))
        .collect();
    switches.sort();
    format!(
        "engine={engine_id}\nconsole={}\nresolution={}\nextra={}\n",
        match s.console {
            Console::SeriesS => "series-s",
            Console::SeriesX => "series-x",
        },
        s.resolution.as_deref().unwrap_or("game"),
        switches.join(";")
    )
}

/// Whether the last complete build of the shaders was for `fingerprint`.
pub fn ready(root: &Path, fingerprint: &str) -> bool {
    read_or_empty(&note_file(root)).is_ok_and(|t| t == fingerprint)
}

/// Notes that the shaders are built for `fingerprint`.
pub fn mark_ready(root: &Path, fingerprint: &str) {
    let _ = std::fs::create_dir_all(root.join("cache"));
    let _ = std::fs::write(note_file(root), fingerprint);
}

/// Whether a game session's log says its start built every listed
/// pipeline (the engine's line when its menu warm-up is over).
pub fn log_says_built(log: &Path) -> bool {
    std::fs::read_to_string(log).is_ok_and(|t| t.contains("pipelines: every queued one is made"))
}

/// `d` as `12 min` or `45 s`.
pub fn minutes(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 90 {
        format!("{} min", (s + 30) / 60)
    } else {
        format!("{s} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_count_reads_back() {
        let p = Progress::parse("1200 4000 300 1000\n").expect("four numbers");
        assert_eq!(
            (p.made, p.of, p.shaders_made, p.shaders_of),
            (1200, 4000, 300, 1000)
        );
        assert!(!p.saving);
        assert!((p.fraction() - 0.3).abs() < 1e-6);
        let left = p.left(Duration::from_secs(60)).expect("a rate");
        assert!((left.as_secs_f64() - 140.0).abs() < 1.0, "{left:?}");
        assert_eq!(p.left(Duration::from_secs(5)), None, "too early to say");
        let done = Progress::parse("80000 80000 0 0 saving\n").expect("done");
        assert!(done.saving);
        assert_eq!(done.fraction(), 1.0);
        assert_eq!(Progress::parse("12 of"), None);
        assert_eq!(Progress::default().fraction(), 0.0);
    }

    #[test]
    fn the_note_follows_the_engine_console_and_switches() {
        let root = std::env::temp_dir().join(format!("fervor-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin").join("fervor-engine.exe"), b"engine").unwrap();
        std::fs::write(
            root.join("bin").join("fervor-engine.exe.sha256"),
            "abc123  fervor-engine.exe\n",
        )
        .unwrap();
        std::fs::write(
            root.join("extra.env"),
            "# note\r\nLARP_PROMOTE_TABLE_CBV=1\r\nLARP_HUD_LOG = 1\r\nLARP_HOST_FLOAT = 1\r\n",
        )
        .unwrap();
        let s = Settings::default();
        let print = fingerprint(&root, &s);
        assert!(print.contains("engine=abc123\n"));
        assert!(print.contains("extra=LARP_HOST_FLOAT=1;LARP_PROMOTE_TABLE_CBV=1\n"));
        assert!(!ready(&root, &print));
        mark_ready(&root, &print);
        assert!(ready(&root, &print));
        let x = Settings {
            console: Console::SeriesX,
            ..Settings::default()
        };
        assert!(!ready(&root, &fingerprint(&root, &x)));
        // A runtime switch keeps the shaders prepared; a translation switch does not.
        std::fs::write(
            root.join("extra.env"),
            "LARP_PROMOTE_TABLE_CBV=1\r\nLARP_HOST_FLOAT=1\r\nLARP_DEFER_LISTS=0\r\nlarp_scoped_copy_barrier=0\r\nLARP_LOG_FILE=x\r\n",
        )
        .unwrap();
        assert!(ready(&root, &fingerprint(&root, &s)));
        std::fs::write(root.join("extra.env"), "LARP_PROMOTE_TABLE_CBV=0\r\n").unwrap();
        assert!(!ready(&root, &fingerprint(&root, &s)));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every switch the launcher leaves out is one the engine leaves out of
    /// its pipelines' identity too.
    #[test]
    fn the_runtime_switches_are_the_engines() {
        let manifest = include_str!("../../../crates/larp-gpu/src/pipeline/manifest.rs");
        let list = |start: &str| {
            let at = manifest.find(start).expect(start);
            let end = manifest[at..].find("];").expect("end of list");
            &manifest[at..at + end]
        };
        let engine = [list("const RUNTIME_ONLY: &[&str]"), list("const PLACES:")];
        for name in RUNTIME_ONLY {
            let quoted = format!("\"{name}\",");
            assert!(engine.iter().any(|l| l.contains(&quoted)), "{name}");
        }
    }

    #[test]
    fn times_read_as_minutes_or_seconds() {
        assert_eq!(minutes(Duration::from_secs(45)), "45 s");
        assert_eq!(minutes(Duration::from_secs(20 * 60 + 40)), "21 min");
    }
}
