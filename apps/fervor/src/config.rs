//! The launcher's settings, in `fervor.ini` beside `Fervor.exe`
//! (`key = value` lines; `;` or `#` start a comment), turned into the
//! engine's variables at each start ([`engine_env`]). `extra.env` (optional,
//! `NAME=value` lines) adds variables of its own after them, for settings
//! the launcher has no control for.
//!
//! A folder Velox (Fervor's name before 0.8.0) set up has `velox.ini`, and
//! one set up by the older scripts `options.ini` and `user.env`: [`load`]
//! reads those when there is no `fervor.ini` yet.

use std::fs;
use std::io;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
    SeriesS,
    SeriesX,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    Off,
    Small,
    Medium,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cores {
    /// The engine's default: the game's threads on the performance cores.
    Performance,
    /// Nothing bound: Windows may also use the efficiency cores.
    All,
    /// One host core per console processor, as the game places them.
    Console,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub console: Console,
    pub intro: bool,
    /// 30, 40 or 60.
    pub frame_rate: u32,
    /// `None`: the automatic budget.
    pub stream_budget_mb: Option<u32>,
    pub overlay: Overlay,
    /// `None`: the game's own setting (F10). Else a share of each side, 0.33 to 1.0.
    pub render_scale: Option<f32>,
    /// `None`: the game's own output size. Else one of [`RESOLUTIONS`].
    pub resolution: Option<String>,
    pub cores: Cores,
    pub hdr: bool,
    /// `None`: the game's own setting (F10). Else the people the game
    /// spawns, in percent of its own number (0 to 150).
    pub crowd: Option<u32>,
    /// `None`: the game's own setting (F10). Else the cars the game spawns,
    /// in percent of its own number (0 to 150).
    pub traffic: Option<u32>,
    /// "Playing Fervor" on the player's Discord profile while the game runs.
    pub discord: bool,
    /// The engine loads the mods in `mods\` (`crate::mods`).
    pub mods: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            console: Console::SeriesS,
            intro: false,
            frame_rate: 60,
            stream_budget_mb: None,
            overlay: Overlay::Small,
            render_scale: None,
            resolution: None,
            cores: Cores::Performance,
            hdr: false,
            crowd: None,
            traffic: None,
            discord: true,
            mods: true,
        }
    }
}

/// Crowd and traffic densities the launcher offers, in percent.
pub const DENSITIES: [u32; 8] = [100, 85, 75, 65, 50, 40, 25, 10];

/// A density in percent from `game`, `75`, `75%` or `0.75`; `None` for the
/// game's own setting or anything else.
fn density_of(v: &str) -> Option<u32> {
    let v = v.trim().trim_end_matches('%').trim();
    if v.eq_ignore_ascii_case("game") || v.is_empty() {
        return None;
    }
    let n: f64 = v.parse().ok()?;
    let percent = if v.contains('.') { n * 100.0 } else { n };
    (0.0..=150.0)
        .contains(&percent)
        .then(|| percent.round() as u32)
}

/// Output sizes the engine accepts, with what the launcher shows for them.
pub const RESOLUTIONS: [(&str, &str); 5] = [
    ("4k", "3840 x 2160"),
    ("1440p", "2560 x 1440"),
    ("1080p", "1920 x 1080"),
    ("936p", "1664 x 936"),
    ("720p", "1280 x 720"),
];

pub const GAME_EXE: &str = "game_scarlett_master.exe";

pub fn read_or_empty(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text.trim_start_matches('\u{feff}').to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// `key = value` pairs of an ini-like text, keys lowercased, comments and
/// section headers dropped.
pub fn ini_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.split([';', '#']).next().unwrap_or("").trim();
            let (k, v) = line.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        })
        .collect()
}

/// `NAME=value` assignments of an env file in order: a value in matching
/// quotes loses them; an empty value takes the variable away (`None`).
pub fn env_assignments(text: &str) -> Vec<(String, Option<String>)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                return None;
            }
            let (name, value) = line.split_once('=')?;
            let name = name.trim();
            let valid = name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return None;
            }
            let mut value = value.trim();
            for q in ['"', '\''] {
                if value.len() >= 2 && value.starts_with(q) && value.ends_with(q) {
                    value = &value[1..value.len() - 1];
                }
            }
            Some((
                name.to_owned(),
                (!value.is_empty()).then(|| value.to_owned()),
            ))
        })
        .collect()
}

fn env_value(assignments: &[(String, Option<String>)], name: &str) -> Option<String> {
    assignments
        .iter()
        .rev()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| v.clone())
}

fn scale_of(text: &str) -> Option<f32> {
    match text.trim().to_ascii_lowercase().as_str() {
        "" | "game" => None,
        "native" => Some(1.0),
        "ultra quality" => Some(0.77),
        "quality" => Some(0.667),
        "balanced" => Some(0.58),
        "performance" => Some(0.5),
        "ultra performance" => Some(0.333),
        other => other
            .parse::<f32>()
            .ok()
            .filter(|f| (0.33..=1.0).contains(f)),
    }
}

fn on(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "1" | "on" | "true" | "yes"
    )
}

fn apply(s: &mut Settings, key: &str, v: &str) {
    match key {
        "console" => {
            s.console = if v.eq_ignore_ascii_case("series-x") {
                Console::SeriesX
            } else {
                Console::SeriesS
            }
        }
        "intro" => s.intro = on(v),
        "frame_rate" => {
            if let Ok(n @ (30 | 40 | 60)) = v.parse::<u32>() {
                s.frame_rate = n;
            }
        }
        "stream_budget" => s.stream_budget_mb = v.parse::<u32>().ok().filter(|n| *n > 0),
        "overlay" | "larp_perf_overlay" => {
            s.overlay = match v.to_ascii_lowercase().as_str() {
                "" | "0" | "off" => Overlay::Off,
                "mini" | "small" => Overlay::Small,
                _ => Overlay::Medium,
            }
        }
        "render_scale" | "larp_upscaler_scale" => s.render_scale = scale_of(v),
        "resolution" | "larp_resolution" => {
            s.resolution = (!v.is_empty() && v != "game").then(|| v.to_owned())
        }
        "cores" | "larp_cores" => {
            s.cores = match v.to_ascii_lowercase().as_str() {
                "all" | "free" => Cores::All,
                "console" | "title" => Cores::Console,
                _ => Cores::Performance,
            }
        }
        "hdr" | "larp_hdr" => s.hdr = on(v),
        "crowd_density" | "larp_crowd_density" => s.crowd = density_of(v),
        "traffic_density" | "larp_traffic_density" => s.traffic = density_of(v),
        "discord" | "larp_discord" => s.discord = on(v),
        "mods" => s.mods = on(v),
        _ => {}
    }
}

/// The settings file Velox, Fervor's name before 0.8.0, kept: the same
/// lines as `fervor.ini`.
pub const VELOX_SETTINGS: &str = "velox.ini";

/// The settings in `fervor.ini`; in a folder Velox set up, those of
/// `velox.ini`; or, in a folder the older scripts set up, those of
/// `options.ini` and `user.env`.
pub fn load(root: &Path) -> Settings {
    let mut s = Settings::default();
    for file in ["fervor.ini", VELOX_SETTINGS] {
        let text = read_or_empty(&root.join(file)).unwrap_or_default();
        if !text.trim().is_empty() {
            for (k, v) in ini_pairs(&text) {
                apply(&mut s, &k, &v);
            }
            return s;
        }
    }
    for (k, v) in ini_pairs(&read_or_empty(&root.join("options.ini")).unwrap_or_default()) {
        if k == "frame_rate" || k == "stream_budget" {
            apply(&mut s, &k, &v);
        }
    }
    let env = env_assignments(&read_or_empty(&root.join("user.env")).unwrap_or_default());
    s.overlay = Overlay::Off;
    for name in [
        "LARP_PERF_OVERLAY",
        "LARP_UPSCALER_SCALE",
        "LARP_RESOLUTION",
        "LARP_CORES",
        "LARP_HDR",
    ] {
        if let Some(v) = env_value(&env, name) {
            apply(&mut s, &name.to_ascii_lowercase(), &v);
        }
    }
    s
}

pub fn render(s: &Settings) -> String {
    let lines = [
        "; Fervor settings. The launcher (Fervor.exe) writes this file; change them there."
            .to_owned(),
        format!(
            "console = {}",
            if s.console == Console::SeriesX {
                "series-x"
            } else {
                "series-s"
            }
        ),
        format!("intro = {}", u8::from(s.intro)),
        format!("frame_rate = {}", s.frame_rate),
        format!(
            "stream_budget = {}",
            s.stream_budget_mb
                .map_or_else(|| "auto".to_owned(), |n| n.to_string())
        ),
        format!(
            "overlay = {}",
            match s.overlay {
                Overlay::Off => "off",
                Overlay::Small => "small",
                Overlay::Medium => "medium",
            }
        ),
        format!(
            "render_scale = {}",
            s.render_scale
                .map_or_else(|| "game".to_owned(), |f| format!("{f:.2}"))
        ),
        format!("resolution = {}", s.resolution.as_deref().unwrap_or("game")),
        format!(
            "cores = {}",
            match s.cores {
                Cores::Performance => "performance",
                Cores::All => "all",
                Cores::Console => "console",
            }
        ),
        format!("hdr = {}", u8::from(s.hdr)),
        format!(
            "crowd_density = {}",
            s.crowd
                .map_or_else(|| "game".to_owned(), |n| format!("{n}%"))
        ),
        format!(
            "traffic_density = {}",
            s.traffic
                .map_or_else(|| "game".to_owned(), |n| format!("{n}%"))
        ),
        format!("discord = {}", u8::from(s.discord)),
        format!("mods = {}", u8::from(s.mods)),
    ];
    lines.join("\r\n") + "\r\n"
}

pub fn save(root: &Path, s: &Settings) -> io::Result<()> {
    fs::write(root.join("fervor.ini"), render(s))
}

/// The engine's variables for these settings, in the order they are set;
/// `None` takes a variable away.
pub fn engine_env(s: &Settings) -> Vec<(&'static str, Option<String>)> {
    vec![
        ("LARP_FRAME_RATE", Some(s.frame_rate.to_string())),
        (
            "LARP_PERF_OVERLAY",
            match s.overlay {
                Overlay::Off => None,
                Overlay::Small => Some("mini".to_owned()),
                Overlay::Medium => Some("medium".to_owned()),
            },
        ),
        (
            "LARP_UPSCALER_SCALE",
            s.render_scale.map(|f| format!("{f:.2}")),
        ),
        ("LARP_RESOLUTION", s.resolution.clone()),
        (
            "LARP_CORES",
            match s.cores {
                Cores::Performance => None,
                Cores::All => Some("free".to_owned()),
                Cores::Console => Some("title".to_owned()),
            },
        ),
        ("LARP_HDR", s.hdr.then(|| "1".to_owned())),
        (
            "LARP_CROWD_DENSITY",
            s.crowd.map(|n| format!("{:.2}", f64::from(n) / 100.0)),
        ),
        (
            "LARP_TRAFFIC_DENSITY",
            s.traffic.map(|n| format!("{:.2}", f64::from(n) / 100.0)),
        ),
        ("LARP_DISCORD", (!s.discord).then(|| "0".to_owned())),
        ("LARP_NO_MODS", (!s.mods).then(|| "1".to_owned())),
    ]
}

/// The game folder `game-dir.txt` names, if any.
pub fn game_dir(root: &Path) -> Option<String> {
    let text = read_or_empty(&root.join("game-dir.txt")).ok()?;
    let line = text.lines().next()?.trim().trim_matches('"').to_owned();
    (!line.is_empty()).then_some(line)
}

pub fn set_game_dir(root: &Path, dir: &Path) -> Result<(), String> {
    if !dir.join(GAME_EXE).is_file() {
        return Err(format!(
            "{} has no {GAME_EXE}: pick the folder the game's .exe is in.",
            dir.display()
        ));
    }
    fs::write(root.join("game-dir.txt"), format!("{}\r\n", dir.display()))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fervor_ini_round_trips() {
        let s = Settings {
            console: Console::SeriesX,
            intro: true,
            frame_rate: 40,
            stream_budget_mb: Some(2500),
            overlay: Overlay::Medium,
            render_scale: Some(0.45),
            resolution: Some("936p".into()),
            cores: Cores::All,
            hdr: true,
            crowd: Some(65),
            traffic: Some(50),
            discord: false,
            mods: false,
        };
        let mut back = Settings::default();
        for (k, v) in ini_pairs(&render(&s)) {
            apply(&mut back, &k, &v);
        }
        assert_eq!(back, s);
        let mut defaults = Settings {
            overlay: Overlay::Off,
            ..Settings::default()
        };
        for (k, v) in ini_pairs(&render(&Settings::default())) {
            apply(&mut defaults, &k, &v);
        }
        assert_eq!(defaults, Settings::default());
    }

    #[test]
    fn env_lines_take_quotes_off_and_empty_values_away() {
        let a = env_assignments("# c\nA=1\nB=\"two\"\n9X=bad\nA=\n");
        assert_eq!(
            a,
            vec![
                ("A".into(), Some("1".into())),
                ("B".into(), Some("two".into())),
                ("A".into(), None)
            ]
        );
        assert_eq!(env_value(&a, "A"), None);
    }

    #[test]
    fn engine_env_leaves_defaults_to_the_engine() {
        let env = engine_env(&Settings {
            overlay: Overlay::Off,
            ..Settings::default()
        });
        assert_eq!(env[0], ("LARP_FRAME_RATE", Some("60".to_owned())));
        assert!(env[1..].iter().all(|(_, v)| v.is_none()));
    }

    #[test]
    fn densities_read_as_percent_and_go_to_the_engine_as_parts() {
        assert_eq!(density_of("game"), None);
        assert_eq!(density_of("75%"), Some(75));
        assert_eq!(density_of("75"), Some(75));
        assert_eq!(density_of("0.5"), Some(50));
        assert_eq!(density_of("200"), None);
        let env = engine_env(&Settings {
            crowd: Some(65),
            traffic: Some(100),
            ..Settings::default()
        });
        let get = |n: &str| {
            env.iter()
                .find(|(k, _)| *k == n)
                .and_then(|(_, v)| v.clone())
        };
        assert_eq!(get("LARP_CROWD_DENSITY").as_deref(), Some("0.65"));
        assert_eq!(get("LARP_TRAFFIC_DENSITY").as_deref(), Some("1.00"));
    }

    #[test]
    fn discord_is_on_unless_turned_off() {
        let get = |s: &Settings| {
            engine_env(s)
                .into_iter()
                .find(|(k, _)| *k == "LARP_DISCORD")
                .and_then(|(_, v)| v)
        };
        assert_eq!(get(&Settings::default()), None);
        let off = Settings {
            discord: false,
            ..Settings::default()
        };
        assert_eq!(get(&off).as_deref(), Some("0"));
        let mut back = Settings::default();
        for (k, v) in ini_pairs("discord = 0\r\n") {
            apply(&mut back, &k, &v);
        }
        assert!(!back.discord);
    }

    #[test]
    fn mods_load_unless_turned_off() {
        let get = |s: &Settings| {
            engine_env(s)
                .into_iter()
                .find(|(k, _)| *k == "LARP_NO_MODS")
                .and_then(|(_, v)| v)
        };
        // The engine loads mods unless LARP_NO_MODS is 1.
        assert_eq!(get(&Settings::default()), None);
        let off = Settings {
            mods: false,
            ..Settings::default()
        };
        assert_eq!(get(&off).as_deref(), Some("1"));
        // A settings file from before 0.6.2 has no mods line: mods load.
        let mut back = Settings::default();
        for (k, v) in ini_pairs("discord = 1\r\n") {
            apply(&mut back, &k, &v);
        }
        assert!(back.mods);
    }

    #[test]
    fn velox_ini_is_read_until_there_is_a_fervor_ini() {
        let root = std::env::temp_dir().join(format!("fervor-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let velox = Settings {
            frame_rate: 40,
            crowd: Some(50),
            ..Settings::default()
        };
        fs::write(root.join(VELOX_SETTINGS), render(&velox)).unwrap();
        let read = load(&root);
        assert_eq!((read.frame_rate, read.crowd), (40, Some(50)));
        let fervor = Settings {
            frame_rate: 60,
            ..Settings::default()
        };
        save(&root, &fervor).unwrap();
        let read = load(&root);
        assert_eq!((read.frame_rate, read.crowd), (60, None));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn named_scales_match_the_engine_s_presets() {
        assert_eq!(scale_of("performance"), Some(0.5));
        assert_eq!(scale_of("0.2"), None);
        assert_eq!(scale_of("game"), None);
    }
}
