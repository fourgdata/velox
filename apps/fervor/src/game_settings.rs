//! The game's own options, the ones the in-game menu (F10) shows, in
//! `data\<title id>\settings.ini`. The engine writes that file with a
//! comment over every option: its name and what it does, then the values it
//! takes, when a change takes effect and the variable that wins over it:
//!
//! ```text
//! ; Upscaler mode. Render size while DLSS, FSR or DittoSR upscales, ...
//! ; Values: default, native, ultra quality, quality, .... Takes effect at once. LARP_UPSCALER_SCALE wins over it.
//! upscaler_mode = ultra quality
//! ```
//!
//! [`parse`] reads the options from those comments, so an option a newer
//! engine adds shows in the launcher without a launcher change.
//! [`set_values`] changes values in place: every other line, the comments
//! included, stays as it was, as the menu's own save keeps them.

use crate::config::{GAME_EXE, read_or_empty};
use std::path::{Path, PathBuf};

/// One option of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct GameOption {
    pub key: String,
    /// Its name, as the menu shows it.
    pub title: String,
    /// What it does.
    pub about: String,
    /// The values the file takes, `default` first when it takes it.
    pub values: Vec<String>,
    /// The value set now (`default` for none).
    pub value: String,
    /// When a change takes effect ("Takes effect at once.").
    pub when: String,
    /// The variable that wins over the file's value, if any.
    pub env: Option<String>,
}

impl GameOption {
    /// Whether a change waits for the next start.
    pub fn at_next_start(&self) -> bool {
        self.when.contains("next start")
    }
}

/// A `[section]` of the file and its options.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub name: String,
    /// The comment over its header.
    pub about: String,
    pub options: Vec<GameOption>,
}

impl Section {
    /// The name the launcher shows for it.
    pub fn title(&self) -> String {
        match self.name.as_str() {
            "picture" => "Picture and game".to_owned(),
            "untested" => "Graphics quality".to_owned(),
            "layer" => "Engine".to_owned(),
            other => {
                let mut chars = other.chars();
                chars.next().map_or_else(String::new, |c| {
                    c.to_uppercase().collect::<String>() + chars.as_str()
                })
            }
        }
    }
}

/// The settings file of the game in `game_dir`: by the title id in its
/// `MicrosoftGame.config`, else the one title folder under `data`.
pub fn path(root: &Path, game_dir: Option<&str>) -> Option<PathBuf> {
    let data = root.join("data");
    if let Some(id) = game_dir.and_then(title_id) {
        return Some(data.join(format!("{id:08X}")).join("settings.ini"));
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(&data)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy();
                    n.len() == 8 && n.chars().all(|c| c.is_ascii_hexdigit())
                })
        })
        .collect();
    (found.len() == 1).then(|| found.remove(0).join("settings.ini"))
}

/// The title id in the game folder's `MicrosoftGame.config`
/// (`<TitleId>0x7952987A</TitleId>` or without `0x`).
fn title_id(game_dir: &str) -> Option<u32> {
    let dir = Path::new(game_dir);
    let dir = if dir.join(GAME_EXE).is_file() || dir.is_dir() {
        dir.to_path_buf()
    } else {
        dir.parent()?.to_path_buf()
    };
    let text = std::fs::read_to_string(dir.join("MicrosoftGame.config")).ok()?;
    title_id_in(&text)
}

fn title_id_in(manifest: &str) -> Option<u32> {
    let start = manifest.find("<TitleId>")? + "<TitleId>".len();
    let end = start + manifest[start..].find('<')?;
    let digits: String = manifest[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let digits = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
        .unwrap_or(&digits);
    u32::from_str_radix(digits, 16).ok()
}

/// A `key = value` line's key and value (an inline comment left out).
fn entry(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = t.split_once('=')?;
    let value = value.trim();
    let value = match value.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => value.split([';', '#']).next().unwrap_or("").trim(),
    };
    Some((key.trim(), value))
}

/// The option an option's comment (its lines joined) describes, with
/// `key` and `value`; `None` when the comment lists no values the launcher
/// can offer as a choice (a folder's path, a free number).
fn option_of(comment: &str, key: &str, value: &str) -> Option<GameOption> {
    let at = comment.find("Values: ")?;
    let (head, tail) = (comment[..at].trim(), &comment[at + "Values: ".len()..]);
    let (title, about) = match head.split_once(". ") {
        Some((t, a)) => (t.trim().to_owned(), a.trim().to_owned()),
        None => (head.trim_end_matches('.').to_owned(), String::new()),
    };
    let ends = tail.find("Takes effect").unwrap_or(tail.len());
    let list = tail[..ends].trim().trim_end_matches('.');
    let rest = tail[ends..].trim();
    let mut values = Vec::new();
    for item in list.split(", ") {
        let item = item.trim();
        if item.is_empty() || item.starts_with("a ") || item.starts_with("or ") {
            continue;
        }
        // `default (off)`: the value is the word before its note.
        let word = item.split(" (").next().unwrap_or(item).trim();
        if !values.iter().any(|v: &String| v == word) {
            values.push(word.to_owned());
        }
    }
    if values.len() < 2 {
        return None;
    }
    let when = match rest.find('.') {
        Some(dot) if rest.starts_with("Takes effect") => {
            // The reason in brackets can hold a full stop of its own.
            let close = rest
                .find(')')
                .filter(|&c| c > dot)
                .map_or(dot, |c| rest[c..].find('.').map_or(dot, |d| c + d));
            rest[..=close].to_owned()
        }
        _ => String::new(),
    };
    let env = rest.find("LARP_").map(|i| {
        rest[i..]
            .chars()
            .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
            .collect::<String>()
    });
    Some(GameOption {
        key: key.to_owned(),
        title,
        about,
        values,
        value: value.to_owned(),
        when,
        env,
    })
}

/// The file's sections and their options, in the file's order.
pub fn parse(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut comment: Vec<&str> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() {
            comment.clear();
        } else if let Some(c) = t.strip_prefix(';').or_else(|| t.strip_prefix('#')) {
            comment.push(c.trim());
        } else if t.starts_with('[') && t.ends_with(']') {
            sections.push(Section {
                name: t[1..t.len() - 1].trim().to_owned(),
                about: comment.join(" "),
                options: Vec::new(),
            });
            comment.clear();
        } else if let Some((key, value)) = entry(line) {
            if sections.is_empty() {
                sections.push(Section {
                    name: String::new(),
                    about: String::new(),
                    options: Vec::new(),
                });
            }
            let joined = comment.join(" ");
            if let Some(option) = option_of(&joined, key, value)
                && let Some(section) = sections.last_mut()
            {
                section.options.retain(|o| o.key != option.key);
                section.options.push(option);
            }
            comment.clear();
        }
    }
    sections.retain(|s| !s.options.is_empty());
    sections
}

/// The value of `key` in the file's text (its last line), if it has one.
pub fn value_in(text: &str, key: &str) -> Option<String> {
    text.lines()
        .rev()
        .filter_map(entry)
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_owned())
}

/// `text` with each `(key, value)` set: in place of the key's last line,
/// its inline comment kept; a key it lacks goes at the end of the file
/// (the engine reads keys in any section). Line ends stay as they were.
pub fn set_values(text: &str, changes: &[(String, String)]) -> String {
    let text = text.trim_start_matches('\u{feff}');
    let crlf = text.contains("\r\n");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for (key, value) in changes {
        let written = format!("{key} = {value}");
        match lines
            .iter()
            .rposition(|l| entry(l).is_some_and(|(k, _)| k == key))
        {
            Some(i) => {
                let comment = lines[i]
                    .split_once('=')
                    .and_then(|(_, v)| v.find([';', '#']).map(|at| v[at..].trim_end().to_owned()));
                lines[i] = match comment {
                    Some(c) if !value.contains('"') => format!("{written} {c}"),
                    _ => written,
                };
            }
            None => {
                if lines.is_empty() {
                    lines.push("[picture]".to_owned());
                }
                lines.push(written);
            }
        }
    }
    let end = if crlf { "\r\n" } else { "\n" };
    lines.join(end) + end
}

/// The file as it is now: its text, or empty when it does not exist yet
/// (the engine makes it at the game's first start).
pub fn read(path: &Path) -> std::io::Result<String> {
    read_or_empty(path)
}

/// Writes `changes` into the file at `path` (made when missing), the rest
/// kept.
pub fn write(path: &Path, changes: &[(String, String)]) -> std::io::Result<()> {
    let text = read(path)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, set_values(&text, changes))
}

/// The menu's own file beside `settings.ini`: `recommend_prompt = done`
/// there tells the game not to offer its own recommendation at the start,
/// once the launcher's was applied.
pub fn mark_recommendation_done(settings: &Path) -> std::io::Result<()> {
    let Some(dir) = settings.parent() else {
        return Ok(());
    };
    let menu = dir.join("menu_style.ini");
    let text = read_or_empty(&menu)?;
    if value_in(&text, "recommend_prompt").as_deref() == Some("done") {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let changes = [("recommend_prompt".to_owned(), "done".to_owned())];
    let text = if text.trim().is_empty() {
        "recommend_prompt = done\r\n".to_owned()
    } else {
        set_values(&text, &changes)
    };
    std::fs::write(menu, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "; The compatibility layer's settings for this title.\r\n\
; More text.\r\n\
\r\n\
; Settings whose effect was read in the title's code.\r\n\
[picture]\r\n\
\r\n\
; Resolution. Output size the title renders at: its window, its back buffers.\r\n\
; Values: default, 3840x2160, 1920x1080. Takes effect at the next start (the title makes its window and back buffers at this size once, at start). LARP_RESOLUTION wins over it.\r\n\
resolution = default\r\n\
\r\n\
; Upscaler mode. Render size while DLSS, FSR or DittoSR upscales, each side as a part of the output's: native 1, ultra quality 0.77.\r\n\
; Values: default, native, ultra quality, quality. Takes effect at once: the title makes its renderer's resources again. LARP_UPSCALER_SCALE wins over it.\r\n\
upscaler_mode = ultra quality\r\n\
\r\n\
; Exposure (EV). Live brightness offset in EV for the finished picture (-2.0 to +2.0 EV). Works immediately without restarting.\r\n\
; Values: default, -2.0, -0.25, 0.0, +0.25, +2.0. Takes effect at once. LARP_EXPOSURE wins over it.\r\n\
exposure = default ; mine\r\n\
\r\n\
[untested]\r\n\
\r\n\
; Sun shadow quality. Quality of the sun's shadows.\r\n\
; Values: default, low, medium, high, ultra. Takes effect at once: the title makes its renderer's resources again.\r\n\
directional_shadow_quality = low\r\n\
\r\n\
; Layer settings read at startup.\r\n\
[layer]\r\n\
\r\n\
; Pipeline cache folder. Where compiled pipelines are kept.\r\n\
; Values: default, a folder's path. Takes effect at the next start. LARP_PIPELINE_CACHE_DIR wins over it.\r\n\
pipeline_cache_dir = default\r\n\
\r\n\
; Worker threads for background shader/pipeline compilation (the build at the menu,\r\n\
; above all after an update). `low` compiles more slowly on fewer threads.\r\n\
; Values: default (by processors and memory), low, medium, high, max, or a number\r\n\
; (1 to 32). Takes effect at the next start. LARP_PRELOAD_THREADS wins over it\r\n\
; (LARP_PRELOAD_CPU when that is unset).\r\n\
preload_threads = default\r\n";

    #[test]
    fn options_are_read_from_their_comments() {
        let sections = parse(SAMPLE);
        let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["picture", "untested", "layer"]);
        let picture = &sections[0];
        assert_eq!(
            picture.about,
            "Settings whose effect was read in the title's code."
        );
        let res = &picture.options[0];
        assert_eq!(res.key, "resolution");
        assert_eq!(res.title, "Resolution");
        assert_eq!(res.values, ["default", "3840x2160", "1920x1080"]);
        assert_eq!(res.env.as_deref(), Some("LARP_RESOLUTION"));
        assert!(res.at_next_start());
        assert_eq!(
            res.when,
            "Takes effect at the next start (the title makes its window and back buffers at this size once, at start)."
        );
        let mode = &picture.options[1];
        assert_eq!(mode.value, "ultra quality");
        assert_eq!(
            mode.values,
            ["default", "native", "ultra quality", "quality"]
        );
        assert!(!mode.at_next_start());
        let ev = &picture.options[2];
        assert_eq!(ev.title, "Exposure (EV)");
        assert_eq!(ev.values[1], "-2.0");
        assert_eq!(ev.value, "default", "the inline comment is not the value");
        let sun = &sections[1].options[0];
        assert_eq!(sun.env, None);
        assert_eq!(sun.value, "low");
        // The folder's path is no choice; the thread count keeps its words.
        let layer = &sections[2];
        assert_eq!(layer.options.len(), 1);
        assert_eq!(layer.options[0].key, "preload_threads");
        assert_eq!(
            layer.options[0].values,
            ["default", "low", "medium", "high", "max"]
        );
        assert_eq!(
            layer.options[0].env.as_deref(),
            Some("LARP_PRELOAD_THREADS")
        );
    }

    #[test]
    fn setting_values_keeps_every_other_line() {
        let changed = set_values(
            SAMPLE,
            &[
                ("upscaler_mode".to_owned(), "quality".to_owned()),
                ("exposure".to_owned(), "+0.25".to_owned()),
                ("motion_blur".to_owned(), "off".to_owned()),
            ],
        );
        assert!(changed.contains("\r\nupscaler_mode = quality\r\n"));
        assert!(changed.contains("\r\nexposure = +0.25 ; mine\r\n"));
        assert!(changed.ends_with("motion_blur = off\r\n"));
        let before: Vec<&str> = SAMPLE.lines().collect();
        let after: Vec<&str> = changed.lines().collect();
        assert_eq!(after.len(), before.len() + 1);
        let differ = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 2);
        assert_eq!(
            value_in(&changed, "upscaler_mode").as_deref(),
            Some("quality")
        );
        assert_eq!(value_in(&changed, "exposure").as_deref(), Some("+0.25"));
        assert_eq!(parse(&changed)[0].options[1].value, "quality");
    }

    #[test]
    fn a_missing_file_gets_the_lines_alone() {
        let text = set_values(
            "",
            &[("texture_detail".to_owned(), "1 level down".to_owned())],
        );
        assert_eq!(text, "[picture]\ntexture_detail = 1 level down\n");
        assert_eq!(
            value_in(&text, "texture_detail").as_deref(),
            Some("1 level down")
        );
    }

    #[test]
    fn the_title_id_is_read_with_or_without_0x() {
        let m =
            "<Game configVersion=\"1\"><Identity Name=\"x\"/><TitleId>7952987A</TitleId></Game>";
        assert_eq!(title_id_in(m), Some(0x7952_987A));
        assert_eq!(title_id_in("<TitleId>0x0000 12aB</TitleId>"), Some(0x12AB));
        assert_eq!(title_id_in("<StoreId>x</StoreId>"), None);
    }
}
