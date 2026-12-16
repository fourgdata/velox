//! The Console page: the engine's log as it is written, read again every
//! second while the page shows. A run's log is `logs\play.log` (or
//! `logs\prepare.log` for Prepare shaders) and, while it runs, the `.err`
//! file beside it, where the engine's own lines go until the run ends.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most of a file's end that is read: its last lines are what the page
/// shows.
const TAIL_BYTES: u64 = 768 * 1024;
/// The most lines kept.
pub const MAX_LINES: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// A header line of the log (no time).
    Plain,
    Info,
    Warn,
    Error,
}

/// What a line is about, for the filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Problems,
    Shaders,
    Frames,
}

pub const FILTERS: [(Filter, &str); 4] = [
    (Filter::All, "All"),
    (Filter::Problems, "Warnings"),
    (Filter::Shaders, "Shaders"),
    (Filter::Frames, "Frame rate"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// `HH:MM:SS`, empty for a header line.
    pub time: String,
    pub level: Level,
    pub text: String,
    shaders: bool,
    frames: bool,
}

impl Line {
    pub fn shown(&self, filter: Filter) -> bool {
        match filter {
            Filter::All => true,
            Filter::Problems => matches!(self.level, Level::Warn | Level::Error),
            Filter::Shaders => self.shaders,
            Filter::Frames => self.frames,
        }
    }
}

/// `line` without terminal colour codes (`ESC [ ... m`).
pub fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// One line of the log: `2026-12-15T10:44:06.271200Z  INFO larp_gpu::host: 47.6 fps, ...`
/// becomes its time, its level and its message (the module left out).
pub fn parse_line(raw: &str) -> Line {
    let line = plain(raw);
    let timed = line.len() > 20
        && line.as_bytes().get(4) == Some(&b'-')
        && line.as_bytes().get(10) == Some(&b'T');
    let (time, level, text, target) = if timed {
        let time = line.get(11..19).unwrap_or("").to_owned();
        let rest = line.split_once(' ').map_or("", |(_, r)| r).trim_start();
        let (word, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        let level = match word {
            "WARN" => Level::Warn,
            "ERROR" => Level::Error,
            _ => Level::Info,
        };
        let rest = rest.trim_start();
        // `module::path: message`
        let (target, text) = match rest.split_once(": ") {
            Some((t, m)) if !t.contains(' ') => (t.to_owned(), m.to_owned()),
            _ => (String::new(), rest.to_owned()),
        };
        (time, level, text, target)
    } else {
        (String::new(), Level::Plain, line.clone(), String::new())
    };
    let lower = text.to_ascii_lowercase();
    let shaders = target.contains("pipeline")
        || target.contains("shader")
        || lower.contains("pipeline")
        || lower.contains("shader");
    let frames = lower.contains(" fps") || lower.contains("ms/frame");
    Line {
        time,
        level,
        text,
        shaders,
        frames,
    }
}

/// The last `MAX_LINES` lines of `path`'s end, `None` when it cannot be read.
fn tail(path: &Path) -> Option<Vec<String>> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // A read from the middle of the file starts in the middle of a line.
    if from > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(MAX_LINES);
    Some(lines.split_off(skip))
}

/// The log to show: the running one's, else the newest of `play.log` and
/// `prepare.log`.
pub fn log_file(root: &Path, running: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = running {
        return Some(p.to_path_buf());
    }
    let logs = root.join("logs");
    ["play.log", "prepare.log"]
        .iter()
        .map(|n| logs.join(n))
        .filter_map(|p| {
            let at = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((at, p))
        })
        .max_by_key(|(at, _)| *at)
        .map(|(_, p)| p)
}

/// The lines of `log` and, while a run writes it, of the `.err` file beside it.
pub fn read(log: &Path) -> Vec<Line> {
    let mut lines = tail(log).unwrap_or_default();
    let mut err = log.as_os_str().to_owned();
    err.push(".err");
    if let Some(more) = tail(Path::new(&err)) {
        lines.extend(more);
    }
    let skip = lines.len().saturating_sub(MAX_LINES);
    lines[skip..].iter().map(|l| parse_line(l)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_line_reads_as_time_level_and_message() {
        let raw = "\u{1b}[2m2026-12-15T10:44:06.271200Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m \u{1b}[2mlarp_gpu::host\u{1b}[0m\u{1b}[2m:\u{1b}[0m 47.6 fps, 21.0 ms/frame";
        let line = parse_line(raw);
        assert_eq!(line.time, "10:44:06");
        assert_eq!(line.level, Level::Info);
        assert_eq!(line.text, "47.6 fps, 21.0 ms/frame");
        assert!(line.shown(Filter::Frames));
        assert!(!line.shown(Filter::Shaders));
        assert!(!line.shown(Filter::Problems));

        let warn = parse_line(
            "2026-12-15T10:44:00.231937Z  WARN larp_gpu::pipeline::make: pipelines: the listed creations could not be read",
        );
        assert_eq!(warn.level, Level::Warn);
        assert!(warn.shown(Filter::Problems) && warn.shown(Filter::Shaders));
        assert_eq!(
            warn.text,
            "pipelines: the listed creations could not be read"
        );

        let header =
            parse_line("cpu            Intel(R) Core(TM) i7-14700HX, 28 logical processors");
        assert_eq!(header.level, Level::Plain);
        assert_eq!(header.time, "");
        assert!(header.shown(Filter::All));
    }

    #[test]
    fn the_running_log_and_its_err_file_are_read_together() {
        let dir = std::env::temp_dir().join(format!("fervor-console-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let log = dir.join("logs").join("play.log");
        std::fs::write(&log, "larp           build 0.7.0\n").unwrap();
        std::fs::write(
            dir.join("logs").join("play.log.err"),
            "2026-12-15T10:44:06.271200Z  INFO larp_gpu::host: 47.6 fps\n",
        )
        .unwrap();
        let lines = read(&log);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].text, "47.6 fps");
        assert_eq!(log_file(&dir, None).as_deref(), Some(log.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
