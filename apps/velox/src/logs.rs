//! A short summary of the last session from `logs\play.log`: the frame rate
//! in the world, from the minute lines larp's session watch writes
//! ("session watch ...: minute N: in the world 27.1 fps with ...").

use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub build: Option<String>,
    /// The in-world frame rate of each minute.
    pub minutes: Vec<f64>,
}

impl Session {
    pub fn average(&self) -> Option<f64> {
        (!self.minutes.is_empty())
            .then(|| self.minutes.iter().sum::<f64>() / self.minutes.len() as f64)
    }
    pub fn lowest(&self) -> Option<f64> {
        self.minutes.iter().copied().reduce(f64::min)
    }
    pub fn highest(&self) -> Option<f64> {
        self.minutes.iter().copied().reduce(f64::max)
    }
}

/// Drops terminal colour codes (`ESC [ ... m`), which larp writes into its log.
fn plain(line: &str) -> String {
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

pub fn parse(text: &str) -> Session {
    let mut s = Session {
        build: None,
        minutes: Vec::new(),
    };
    for raw in text.lines() {
        let line = plain(raw);
        if s.build.is_none()
            && let Some(rest) = line.strip_prefix("larp ")
        {
            s.build = rest
                .trim()
                .strip_prefix("build ")
                .and_then(|b| b.split([' ', ',']).next())
                .map(str::to_owned);
        }
        let Some((_, after)) = line.split_once(": in the world ") else {
            continue;
        };
        if !line.contains("session watch") || !line.contains(": minute ") {
            continue;
        }
        if let Some(fps) = after
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<f64>().ok())
        {
            s.minutes.push(fps);
        }
    }
    s
}

/// The last session's summary, from `play.log` (or the error half a running
/// or interrupted session leaves in `play.log.err`).
pub fn last_session(root: &Path) -> Option<Session> {
    let logs = root.join("logs");
    let mut text = String::new();
    for name in ["play.log", "play.log.err"] {
        if let Ok(bytes) = std::fs::read(logs.join(name)) {
            text.push_str(&String::from_utf8_lossy(&bytes));
            text.push('\n');
        }
    }
    (!text.trim().is_empty()).then(|| parse(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_minutes_and_build_from_a_log_with_colour_codes() {
        let log = "larp           build v1.3.1 (release line not named by the build), commit 01a5913403c7\n\
                   2026-12-11T23:45:36Z \u{1b}[32m INFO\u{1b}[0m larp_gpu::sessionwatch: session watch (LARP_SESSION_WATCH=0 for none): minute 1: in the world 30.1 fps with 0.0 ms a frame\n\
                   2026-12-11T23:46:37Z  INFO larp_gpu::sessionwatch: session watch: scene break 1 (3 s ...) and 20 s of the world since: before it 27.1 fps\n\
                   2026-12-11T23:47:37Z  INFO larp_gpu::sessionwatch: session watch (LARP_SESSION_WATCH=0 for none): minute 2: in the world 22.6 fps with 0.0 ms a frame\n";
        let s = parse(log);
        assert_eq!(s.minutes, vec![30.1, 22.6]);
        assert_eq!(s.build.as_deref(), Some("v1.3.1"));
        assert_eq!(s.lowest(), Some(22.6));
        assert_eq!(s.highest(), Some(30.1));
        assert!((s.average().unwrap() - 26.35).abs() < 1e-9);
    }
}
