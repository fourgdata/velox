//! The PC check: what this PC is (from `fervor-engine.exe recommend
//! --tsv`, which reads the card, the memory, the processor and the display
//! without starting the game) and the settings Fervor recommends for it.
//!
//! The recommendations are Fervor's own, from its test runs on an RTX 5070
//! Laptop (8 GB) with an Intel Core i7-14700HX, and from the reports the
//! engine's own table cites (`docs/recommended-settings.md`). Each says why.
//! They go to two files: the launcher's `fervor.ini` (console, output size,
//! streaming budget, frame cap, cores, crowd and traffic) and the game's
//! `settings.ini` (everything the in-game menu shows).

use crate::config::{Console, Cores, Settings};
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

/// NVIDIA's shader heap as the driver profile has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heap {
    /// Not read (not NVIDIA, or the profile could not be read).
    Unknown,
    /// The driver's default.
    Default,
    Mb(u32),
}

/// This PC, as the engine read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pc {
    pub gpu: String,
    pub vendor: Vendor,
    /// The card's own memory in MiB (0: not known).
    pub vram_mb: u64,
    pub ram_gb: u64,
    pub threads: u32,
    pub os: String,
    pub cpu: String,
    /// The desktop's display: width, height, refresh rate (0: not known).
    pub display: Option<(u32, u32, u32)>,
    pub hdr: bool,
    pub heap: Heap,
    /// Windows' Hardware-accelerated GPU scheduling (None: not known).
    pub gpu_scheduling: Option<bool>,
}

impl Pc {
    /// The card's memory in whole GB, as the box says it.
    pub fn vram_gb(&self) -> u64 {
        (self.vram_mb + 512) >> 10
    }

    /// An NVIDIA RTX card: what Fervor is made for.
    pub fn rtx(&self) -> bool {
        self.vendor == Vendor::Nvidia && self.gpu.to_ascii_uppercase().contains("RTX")
    }

    /// An RTX card whose model number starts with one of `series`.
    fn rtx_series(&self, series: [char; 2]) -> bool {
        let name = self.gpu.to_ascii_uppercase();
        self.rtx()
            && name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
                w.len() == 4 && w.starts_with(series) && w.chars().all(|c| c.is_ascii_digit())
            })
    }

    /// An RTX 40 or 50 card (frame generation on the card itself).
    pub fn rtx_40_or_50(&self) -> bool {
        self.rtx_series(['4', '5'])
    }

    /// An RTX 20 or 30 card: no DLSS frame generation of its own.
    pub fn rtx_20_or_30(&self) -> bool {
        self.rtx_series(['2', '3'])
    }

    pub fn laptop(&self) -> bool {
        self.gpu.to_ascii_lowercase().contains("laptop")
    }

    fn intel_cpu(&self) -> bool {
        self.cpu.contains("Intel")
    }
}

/// Reads this PC with the engine: `recommend --tsv` reads it without a
/// Direct3D device and changes nothing.
///
/// `vars` are the variables a start sets (`launch::variables`): their data
/// folder is where the engine looks for the game's `settings.ini`.
pub fn detect(
    engine: &Path,
    game_exe: Option<&Path>,
    vars: &[(String, Option<String>)],
) -> Result<Pc, String> {
    let mut cmd = Command::new(engine);
    for name in ["LARP_DATA_DIR", "LARP_CACHE_DIR"] {
        if let Some(v) = crate::launch::variable(vars, name) {
            cmd.env(name, v);
        }
    }
    cmd.arg("recommend");
    if let Some(exe) = game_exe {
        cmd.arg(exe);
    }
    cmd.arg("--tsv");
    crate::launch::hidden(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("could not start the engine: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let pc = parse(&text);
    if pc.gpu.is_empty() && pc.threads == 0 {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        return Err(if first.is_empty() {
            "the engine said nothing about this PC (an engine older than Velox 0.7.0?)".to_owned()
        } else {
            format!("the engine could not read this PC: {first}")
        });
    }
    Ok(pc)
}

/// The engine's `name<TAB>value` lines.
pub fn parse(text: &str) -> Pc {
    let mut pc = Pc {
        gpu: String::new(),
        vendor: Vendor::Other,
        vram_mb: 0,
        ram_gb: 0,
        threads: 0,
        os: String::new(),
        cpu: String::new(),
        display: None,
        hdr: false,
        heap: Heap::Unknown,
        gpu_scheduling: None,
    };
    for line in text.lines() {
        let Some((name, value)) = line.split_once('\t') else {
            continue;
        };
        let value = value.trim();
        match name.trim() {
            "gpu" => pc.gpu = value.to_owned(),
            "vendor" => {
                pc.vendor = match value {
                    "nvidia" => Vendor::Nvidia,
                    "amd" => Vendor::Amd,
                    "intel" => Vendor::Intel,
                    _ => Vendor::Other,
                }
            }
            "vram_mb" => pc.vram_mb = value.parse().unwrap_or(0),
            "ram_gb" => pc.ram_gb = value.parse().unwrap_or(0),
            "threads" => pc.threads = value.parse().unwrap_or(0),
            "os" => pc.os = value.to_owned(),
            "cpu" => pc.cpu = value.to_owned(),
            "display" => {
                let mut parts = value.split_whitespace();
                let size = parts.next().and_then(|s| s.split_once('x'));
                let hz = parts.next().and_then(|h| h.parse().ok()).unwrap_or(0);
                if let Some((w, h)) = size
                    && let (Ok(w), Ok(h)) = (w.parse(), h.parse())
                {
                    pc.display = Some((w, h, hz));
                }
            }
            "hdr" => pc.hdr = value == "1",
            "heap" => {
                pc.heap = match value {
                    "default" => Heap::Default,
                    v => v.parse().map_or(Heap::Unknown, Heap::Mb),
                }
            }
            "gpu_scheduling" => {
                pc.gpu_scheduling = match value {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    pc
}

/// Which set of recommendations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Sharp textures and the frame rate this PC carries.
    Recommended,
    /// The recommended settings with the costly effects turned down.
    MoreFps,
}

/// Where a recommended setting is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// `fervor.ini` (the launcher's Settings tab).
    Launcher,
    /// The game's `settings.ini` (the Graphics tab, F10 in game).
    Game,
}

/// One recommended setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub place: Place,
    pub key: &'static str,
    pub value: String,
    /// Its name, for the page.
    pub name: &'static str,
    pub why: &'static str,
    /// Only while the setting is this now (a game setting); else it is left
    /// as it is.
    pub only_from: Option<&'static str>,
}

fn launcher(
    key: &'static str,
    name: &'static str,
    value: impl Into<String>,
    why: &'static str,
) -> Pick {
    Pick {
        place: Place::Launcher,
        key,
        value: value.into(),
        name,
        why,
        only_from: None,
    }
}

fn game(
    key: &'static str,
    name: &'static str,
    value: impl Into<String>,
    why: &'static str,
) -> Pick {
    Pick {
        place: Place::Game,
        key,
        value: value.into(),
        name,
        why,
        only_from: None,
    }
}

/// The Series S title's own streaming pool, in MB: a budget under it
/// thins textures once the pool fills.
const SERIES_S_POOL_MB: u32 = 3977;
/// The Series X title's own streaming pool, in MB.
const SERIES_X_POOL_MB: u32 = 6236;

const WHY_EFFECTS: &str = "Fervor test runs on an RTX 5070 Laptop: with these effects lowered the city ran at about 34 fps where the defaults gave 28 to 30. Lighting and global illumination stay at their default, since low ones flicker on NVIDIA cards.";

/// The costly effects the More FPS set turns down, with the values Fervor's
/// test runs used.
const EFFECTS: [(&str, &str, &str); 20] = [
    ("motion_blur", "Motion blur", "off"),
    ("directional_shadow_quality", "Sun shadow quality", "low"),
    ("shadow_soft_shadows", "Soft shadows", "low"),
    ("shadow_particle_shadows", "Particle shadows", "off"),
    ("rt_dynamic_shadows", "Ray-traced dynamic shadows", "off"),
    ("volumetrics_quality", "Volumetrics quality", "low"),
    (
        "volumetrics_lighting_quality",
        "Volumetric lighting quality",
        "low",
    ),
    ("particle_quality", "Particle quality", "low"),
    ("water_quality", "Water quality", "low"),
    ("water_lighting_quality", "Water lighting quality", "low"),
    (
        "water_reflection_ssr",
        "Water screen-space reflections",
        "off",
    ),
    ("water_reflection_res_x", "Water reflection width", "256"),
    ("water_reflection_res_y", "Water reflection height", "128"),
    ("mirror_quality", "Mirror quality", "low"),
    ("subsurface_scatter_quality", "Subsurface scattering", "low"),
    ("alpha_transmission", "Alpha transmission", "low"),
    ("decal_quality", "Decal quality", "low"),
    (
        "deepsurface_quality",
        "Deep surface (snow, mud) quality",
        "low",
    ),
    ("pom_quality", "Parallax occlusion quality", "low"),
    ("texture_upgrades_a_frame", "Texture upgrades a frame", "5"),
];

/// The settings Fervor recommends for `pc`.
pub fn picks(pc: &Pc, profile: Profile) -> Vec<Pick> {
    let gb = pc.vram_mb;
    let known = gb > 0;
    // Under 13.5 GB (8 to 12 GB cards): Series S.
    let series_x = known && gb >= 13_500;
    let mut out = Vec::new();
    out.push(launcher(
        "console",
        "Console",
        if series_x { "series-x" } else { "series-s" },
        if series_x {
            "16 GB of card memory holds the Series X version's larger texture pools."
        } else {
            "Series S renders to 1080p with smaller texture pools, which fit 8 to 12 GB cards. Series X on 8 GB cards runs at 2 to 12 fps in player reports."
        },
    ));
    let tall = |h: u32| pc.display.is_some_and(|(_, dh, _)| dh >= h);
    let resolution = if series_x && tall(1440) {
        "1440p"
    } else if tall(1080) || pc.display.is_none() {
        "1080p"
    } else {
        "720p"
    };
    out.push(launcher(
        "resolution",
        "Output resolution",
        resolution,
        if resolution == "1440p" {
            "Your display is 1440p or more and the card has the memory for it."
        } else {
            "The Series S picture is made for 1080p; a larger output costs card memory and frames."
        },
    ));
    if known {
        let budget = if series_x {
            Some(SERIES_X_POOL_MB.div_ceil(100) * 100)
        } else if gb >= 7_000 {
            Some(SERIES_S_POOL_MB.div_ceil(100) * 100)
        } else {
            None
        };
        out.push(launcher(
            "stream_budget",
            "Streaming budget",
            budget.map_or_else(|| "auto".to_owned(), |mb| mb.to_string()),
            if budget.is_some() {
                "The game's own texture pool fits whole: a smaller budget thins textures (blurry far away) once the pool fills, a few seconds into the world."
            } else {
                "A card under 7 GB cannot hold the game's whole texture pool: the automatic budget keeps it from running out of memory."
            },
        ));
    }
    out.push(launcher(
        "frame_rate",
        "Frame rate cap",
        "60",
        "A 30 or 40 cap holds the game there even when the PC could go faster.",
    ));
    if pc.intel_cpu() || pc.vendor == Vendor::Nvidia {
        out.push(launcher(
            "cores",
            "CPU cores",
            "performance",
            "The game's busy threads on the performance cores: on Intel CPUs with efficiency cores they run slower there.",
        ));
    }
    if pc.vendor == Vendor::Amd {
        out.push(game(
            "upscaler",
            "Upscaler",
            "fsr",
            "AMD FSR upscales on Radeon cards.",
        ));
    }
    if known {
        let (mode, why) = if gb >= 7_000 {
            (
                "ultra quality",
                "Fervor test runs: lower modes blur the streamed textures and gain little, because most of each frame's time does not shrink with the render size.",
            )
        } else if gb >= 5_500 {
            (
                "quality",
                "A 6 GB card needs a smaller render size to keep its memory free.",
            )
        } else {
            (
                "balanced",
                "A card under 6 GB needs a smaller render size to keep its memory free.",
            )
        };
        out.push(game("upscaler_mode", "Upscaler mode", mode, why));
        let (detail, why) = if gb >= 9_000 {
            (
                "default",
                "The card has the memory for full-detail textures.",
            )
        } else if gb >= 7_000 {
            (
                "1 level down",
                "One level down takes about three quarters off the nearest textures' memory, which an 8 GB card needs; together with the full streaming budget the textures stay sharp.",
            )
        } else {
            (
                "2 levels down",
                "A card under 7 GB needs the textures two levels down to keep within its memory.",
            )
        };
        out.push(game("texture_detail", "Texture detail", detail, why));
    }
    if pc.rtx_40_or_50() && gb >= 11_000 {
        out.push(game(
            "frame_generation",
            "Frame generation",
            "2x",
            "RTX 40 and 50 cards with 12 GB or more carry DLSS frame generation well (6 player reports).",
        ));
    } else if known && gb < 11_000 {
        out.push(game(
            "frame_generation",
            "Frame generation",
            "off",
            "On 8 GB cards frame generation lowers the real frame rate under it (player reports); the counter then shows frames the game did not make.",
        ));
    }
    if pc.vendor == Vendor::Nvidia {
        for (key, name) in [
            ("lighting_quality", "Lighting quality"),
            ("global_illumination_quality", "Global illumination quality"),
        ] {
            out.push(Pick {
                only_from: Some("low"),
                ..game(
                    key,
                    name,
                    "default",
                    "Low lighting or global illumination flickers on NVIDIA cards (lights pop on and off at night).",
                )
            });
        }
    }
    if profile == Profile::MoreFps {
        out.push(launcher(
            "crowd",
            "Crowd density",
            "50%",
            "Fewer people in busy streets: less work for the CPU and the card.",
        ));
        out.push(launcher(
            "traffic",
            "Traffic density",
            "50%",
            "Fewer cars in busy streets: less work for the CPU and the card.",
        ));
        out.extend(
            EFFECTS
                .iter()
                .map(|&(key, name, value)| game(key, name, value, WHY_EFFECTS)),
        );
    }
    out
}

/// Advice for things the launcher does not set itself.
pub fn advice(pc: &Pc, gpu_preference_set: bool) -> Vec<String> {
    let mut out = Vec::new();
    if pc.vendor != Vendor::Nvidia {
        out.push(
            "Fervor is made for NVIDIA GeForce RTX cards. Other cards may run it, but these recommendations were not tested on them."
                .to_owned(),
        );
    } else if !pc.rtx() {
        out.push("This NVIDIA card has no ray tracing: the game does not start on it.".to_owned());
    }
    if pc.laptop() {
        out.push(
            "Laptop: keep it plugged in and in its performance mode (Lenovo: Performance or Extreme); on battery the card runs much slower."
                .to_owned(),
        );
        if !gpu_preference_set {
            out.push(
                "Make Windows run Fervor on the NVIDIA card: Setup tab, Set high performance."
                    .to_owned(),
            );
        }
    }
    if pc.vendor == Vendor::Nvidia {
        let wanted = if pc.vram_mb < 11_000 { 1024 } else { 2048 };
        match pc.heap {
            Heap::Default => out.push(format!(
                "The NVIDIA shader heap is at the driver's default: set it to {wanted} MB on the Setup tab (prevents a common crash)."
            )),
            Heap::Mb(mb) if mb < 1024 => out.push(format!(
                "The NVIDIA shader heap is {mb} MB: set it to {wanted} MB on the Setup tab."
            )),
            _ => {}
        }
    }
    if pc.rtx_20_or_30() {
        out.push(
            "DLSS frame generation is for RTX 40 and 50 cards. On this card pick MVFG as the frame generator (F10), or try MFG Unlocker from the Setup tab."
                .to_owned(),
        );
    }
    if pc.rtx_40_or_50() && pc.gpu_scheduling == Some(false) {
        out.push(
            "Hardware-accelerated GPU scheduling is off in Windows: DLSS frame generation needs it. Turn it on (Settings > System > Display > Graphics > Change default graphics settings), then restart the PC."
                .to_owned(),
        );
    }
    if (1..=16).contains(&pc.ram_gb) {
        out.push(format!(
            "{} GB of memory: close browsers and other programs while playing; the game and its shaders need most of it.",
            pc.ram_gb
        ));
    }
    if (1..=8).contains(&pc.threads) {
        out.push(format!(
            "{} logical processors: the game keeps more threads busy than that, so expect a lower frame rate in busy streets.",
            pc.threads
        ));
    }
    out
}

/// A launcher setting's value now, as [`picks`] spells it.
pub fn launcher_value(s: &Settings, key: &str) -> String {
    match key {
        "console" => match s.console {
            Console::SeriesS => "series-s".to_owned(),
            Console::SeriesX => "series-x".to_owned(),
        },
        "resolution" => s.resolution.clone().unwrap_or_else(|| "game".to_owned()),
        "stream_budget" => s
            .stream_budget_mb
            .map_or_else(|| "auto".to_owned(), |mb| mb.to_string()),
        "frame_rate" => s.frame_rate.to_string(),
        "cores" => match s.cores {
            Cores::Performance => "performance".to_owned(),
            Cores::All => "all".to_owned(),
            Cores::Console => "console".to_owned(),
        },
        "crowd" => s
            .crowd
            .map_or_else(|| "game".to_owned(), |n| format!("{n}%")),
        "traffic" => s
            .traffic
            .map_or_else(|| "game".to_owned(), |n| format!("{n}%")),
        _ => String::new(),
    }
}

/// Sets a launcher pick on `s`.
pub fn apply_launcher(s: &mut Settings, key: &str, value: &str) {
    let percent = |v: &str| v.trim_end_matches('%').parse::<u32>().ok();
    match key {
        "console" => {
            s.console = if value == "series-x" {
                Console::SeriesX
            } else {
                Console::SeriesS
            }
        }
        "resolution" => s.resolution = (value != "game").then(|| value.to_owned()),
        "stream_budget" => s.stream_budget_mb = value.parse().ok(),
        "frame_rate" => {
            if let Ok(n) = value.parse() {
                s.frame_rate = n;
            }
        }
        "cores" => {
            s.cores = match value {
                "all" => Cores::All,
                "console" => Cores::Console,
                _ => Cores::Performance,
            }
        }
        "crowd" => s.crowd = percent(value),
        "traffic" => s.traffic = percent(value),
        _ => {}
    }
}

/// Whether a game setting's value `now` already is `wanted`: the same
/// word, or `default` where the game's default is that value.
pub fn same_game_value(key: &str, now: &str, wanted: &str) -> bool {
    let now = now.trim();
    if now.eq_ignore_ascii_case(wanted) {
        return true;
    }
    let default_is = match key {
        "frame_generation" => "off",
        "texture_detail" => "full",
        _ => return false,
    };
    (now.is_empty() || now == "default") && wanted == default_is
        || (now == default_is && wanted == "default")
}

/// A recommended setting beside what is set now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub pick: Pick,
    pub now: String,
    /// Whether applying changes it.
    pub differs: bool,
}

/// `picks` beside the launcher's settings `s` and the game's file
/// `game_text`; a pick only for another value now is left out.
pub fn rows(picks: Vec<Pick>, s: &Settings, game_text: &str) -> Vec<Row> {
    picks
        .into_iter()
        .filter_map(|pick| {
            let (now, differs) = match pick.place {
                Place::Launcher => {
                    let now = launcher_value(s, pick.key);
                    let differs = now != pick.value;
                    (now, differs)
                }
                Place::Game => {
                    let now = crate::game_settings::value_in(game_text, pick.key)
                        .unwrap_or_else(|| "default".to_owned());
                    if pick
                        .only_from
                        .is_some_and(|from| !now.eq_ignore_ascii_case(from))
                    {
                        return None;
                    }
                    let differs = !same_game_value(pick.key, &now, &pick.value);
                    (now, differs)
                }
            };
            Some(Row { pick, now, differs })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The RTX 5070 Laptop test PC, as the engine reads it.
    const LAPTOP: &str = "gpu\tNVIDIA GeForce RTX 5070 Laptop GPU\n\
vendor\tnvidia\n\
vram_mb\t8151\n\
ram_gb\t32\n\
threads\t28\n\
os\tWindows 11\n\
cpu\tIntel(R) Core(TM) i7-14700HX\n\
display\t1920x1080 165\n\
hdr\t0\n\
heap\t1024\n\
gpu_scheduling\t1\n\
settings\tC:\\Fervor\\data\\7952987A\\settings.ini\n";

    #[test]
    fn the_engine_lines_read_back() {
        let pc = parse(LAPTOP);
        assert_eq!(pc.gpu, "NVIDIA GeForce RTX 5070 Laptop GPU");
        assert_eq!(pc.vendor, Vendor::Nvidia);
        assert_eq!(pc.vram_gb(), 8);
        assert_eq!((pc.ram_gb, pc.threads), (32, 28));
        assert_eq!(pc.display, Some((1920, 1080, 165)));
        assert_eq!(pc.heap, Heap::Mb(1024));
        assert_eq!(pc.gpu_scheduling, Some(true));
        assert!(pc.rtx() && pc.rtx_40_or_50() && pc.laptop() && pc.intel_cpu());
        assert!(!pc.rtx_20_or_30());
        for (gpu, older) in [
            ("NVIDIA GeForce RTX 2070 SUPER", true),
            ("NVIDIA GeForce RTX 3080 Ti Laptop GPU", true),
            ("NVIDIA GeForce RTX 4060", false),
            ("NVIDIA GeForce GTX 1080", false),
        ] {
            let card = Pc {
                gpu: gpu.to_owned(),
                ..pc.clone()
            };
            assert_eq!(card.rtx_20_or_30(), older, "{gpu}");
        }
        let none = parse("noise\nmore noise\n");
        assert_eq!(none.gpu, "");
        assert_eq!(none.heap, Heap::Unknown);
        assert_eq!(none.gpu_scheduling, None);
    }

    fn find<'a>(p: &'a [Pick], key: &str) -> &'a str {
        &p.iter().find(|x| x.key == key).expect(key).value
    }

    #[test]
    fn an_8_gb_rtx_laptop_gets_its_tested_settings() {
        let pc = parse(LAPTOP);
        let p = picks(&pc, Profile::Recommended);
        assert_eq!(find(&p, "console"), "series-s");
        assert_eq!(find(&p, "resolution"), "1080p");
        assert_eq!(find(&p, "stream_budget"), "4000");
        assert_eq!(find(&p, "upscaler_mode"), "ultra quality");
        assert_eq!(find(&p, "texture_detail"), "1 level down");
        assert_eq!(find(&p, "frame_generation"), "off");
        assert_eq!(find(&p, "lighting_quality"), "default");
        assert!(!p.iter().any(|x| x.key == "motion_blur"));
        let more = picks(&pc, Profile::MoreFps);
        assert_eq!(find(&more, "motion_blur"), "off");
        assert_eq!(find(&more, "crowd"), "50%");
        assert_eq!(more.len(), p.len() + 2 + EFFECTS.len());
        // Never lighting or GI low.
        assert!(!more.iter().any(|x| x.key.contains("lighting_quality")
            && x.key != "volumetrics_lighting_quality"
            && x.key != "water_lighting_quality"
            && x.value == "low"));
    }

    #[test]
    fn a_16_gb_card_gets_series_x_and_frame_generation() {
        let pc = parse(
            "gpu\tNVIDIA GeForce RTX 4080\nvendor\tnvidia\nvram_mb\t16376\ndisplay\t2560x1440 144\n",
        );
        let p = picks(&pc, Profile::Recommended);
        assert_eq!(find(&p, "console"), "series-x");
        assert_eq!(find(&p, "resolution"), "1440p");
        assert_eq!(find(&p, "stream_budget"), "6300");
        assert_eq!(find(&p, "texture_detail"), "default");
        assert_eq!(find(&p, "frame_generation"), "2x");
    }

    #[test]
    fn rows_compare_with_what_is_set_now() {
        let pc = parse(LAPTOP);
        let s = Settings {
            stream_budget_mb: Some(4000),
            resolution: Some("1080p".into()),
            ..Settings::default()
        };
        let game_text =
            "upscaler_mode = quality\ntexture_detail = 1 level down\nframe_generation = default\n";
        let rows = rows(picks(&pc, Profile::Recommended), &s, game_text);
        let differs = |key: &str| rows.iter().find(|r| r.pick.key == key).expect(key).differs;
        assert!(!differs("console"));
        assert!(!differs("stream_budget"));
        assert!(differs("upscaler_mode"));
        assert!(!differs("texture_detail"));
        assert!(!differs("frame_generation"), "default is off");
        assert!(
            !rows.iter().any(|r| r.pick.key == "lighting_quality"),
            "only from low"
        );
        let low = super::rows(
            picks(&pc, Profile::Recommended),
            &s,
            "lighting_quality = low\n",
        );
        assert!(
            low.iter()
                .any(|r| r.pick.key == "lighting_quality" && r.differs)
        );
        let mut changed = s.clone();
        apply_launcher(&mut changed, "crowd", "50%");
        apply_launcher(&mut changed, "stream_budget", "auto");
        apply_launcher(&mut changed, "console", "series-x");
        assert_eq!(changed.crowd, Some(50));
        assert_eq!(changed.stream_budget_mb, None);
        assert_eq!(launcher_value(&changed, "console"), "series-x");
        assert_eq!(launcher_value(&changed, "crowd"), "50%");
    }

    #[test]
    fn advice_names_what_the_launcher_does_not_set() {
        let mut pc = parse(LAPTOP);
        let a = advice(&pc, false);
        assert!(a.iter().any(|t| t.contains("plugged in")));
        assert!(a.iter().any(|t| t.contains("Set high performance")));
        assert!(!a.iter().any(|t| t.contains("shader heap")));
        assert!(!a.iter().any(|t| t.contains("GPU scheduling")));
        pc.heap = Heap::Default;
        assert!(advice(&pc, true).iter().any(|t| t.contains("1024 MB")));
        pc.gpu_scheduling = Some(false);
        assert!(
            advice(&pc, true)
                .iter()
                .any(|t| t.contains("GPU scheduling is off"))
        );
        assert!(!advice(&pc, true).iter().any(|t| t.contains("MVFG")));
        // Frame generation is not on older cards, so the setting does not matter there.
        pc.gpu = "NVIDIA GeForce RTX 3060".to_owned();
        let older = advice(&pc, true);
        assert!(!older.iter().any(|t| t.contains("GPU scheduling")));
        assert!(older.iter().any(|t| t.contains("MVFG")));
        pc.gpu = "NVIDIA GeForce GTX 1660".to_owned();
        assert!(!advice(&pc, true).iter().any(|t| t.contains("MVFG")));
    }
}
