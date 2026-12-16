//! `larp recommend`: the settings the players' reports say work best on this
//! PC (`larp_hle::settings::recommend`, `docs/recommended-settings.md`),
//! beside what is set now. It prints; only `--apply` writes, and then only
//! the lines printed.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use larp_hle::settings::HeapRead;
use larp_hle::settings::recommend::{self, Advice, Place};

/// The title's `settings.ini`: by the title's executable (its folder's
/// `MicrosoftGame.config` names the title), else the game folder's
/// (`LARP_GAME_DIR`), else the one title folder there is under the data
/// folder.
fn settings_file(exe: Option<&Path>) -> Result<PathBuf> {
    let cfg = larp_core::Config::load()?;
    let dir = match exe {
        Some(exe) if exe.is_dir() => Some(exe.to_owned()),
        Some(exe) => exe.parent().map(Path::to_owned),
        None => cfg.game_dir.clone(),
    };
    if let Some(manifest) = dir.and_then(|d| std::fs::read_to_string(d.join("MicrosoftGame.config")).ok()) {
        let title = larp_hle::runtime::Title::from_manifest(&manifest);
        return Ok(cfg.data_dir.join(format!("{:08X}", title.id)).join("settings.ini"));
    }
    let mut titles: Vec<PathBuf> = std::fs::read_dir(&cfg.data_dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.len() == 8 && n.to_string_lossy().chars().all(|c| c.is_ascii_hexdigit())))
                .collect()
        })
        .unwrap_or_default();
    match (titles.pop(), titles.is_empty()) {
        (Some(one), true) => Ok(one.join("settings.ini")),
        _ => anyhow::bail!("no title found: give the title's executable (`larp recommend <game exe>`) or set LARP_GAME_DIR"),
    }
}

/// This PC as `name<TAB>value` lines (`larp recommend --tsv`), for a
/// launcher to read: the card, its memory, the system's memory and logical
/// processors, the system, the processor, the display, NVIDIA's shader heap
/// and the title's `settings.ini`. A line that could not be read is left
/// out.
pub fn print_pc(exe: Option<&Path>, heap: Option<&HeapRead>) {
    let hw = recommend::hardware();
    let scheduling = larp_gpu::tdr::gpu_scheduling();
    for line in pc_lines(hw, crate::header::cpu_name().as_deref(), heap.map(|read| read.mb), scheduling, settings_file(exe).ok().as_deref()) {
        println!("{line}");
    }
}

fn pc_lines(
    hw: &larp_gpu::hwinfo::Hardware,
    cpu: Option<&str>,
    heap: Option<Option<u32>>,
    scheduling: Option<bool>,
    settings: Option<&Path>,
) -> Vec<String> {
    use larp_gpu::hwinfo::Vendor;
    // A tab or a line end in a name would break its line.
    let clean = |text: &str| text.replace(['\t', '\r', '\n'], " ").trim().to_owned();
    let mut lines = Vec::new();
    if !hw.gpu.is_empty() {
        lines.push(format!("gpu\t{}", clean(&hw.gpu)));
    }
    let vendor = match hw.vendor {
        Vendor::Nvidia => "nvidia",
        Vendor::Amd => "amd",
        Vendor::Intel => "intel",
        Vendor::Other => "other",
    };
    lines.push(format!("vendor\t{vendor}"));
    for (name, value) in [("vram_mb", hw.vram_mb), ("ram_gb", hw.ram_gb), ("threads", u64::from(hw.threads))] {
        if value > 0 {
            lines.push(format!("{name}\t{value}"));
        }
    }
    lines.push(format!("os\t{}", hw.os.name()));
    if let Some(cpu) = cpu.map(clean).filter(|c| !c.is_empty()) {
        lines.push(format!("cpu\t{cpu}"));
    }
    if let Some(d) = hw.display {
        lines.push(format!("display\t{}x{} {}", d.width, d.height, d.refresh_hz));
        lines.push(format!("hdr\t{}", u8::from(d.hdr)));
    }
    match heap {
        Some(Some(mb)) => lines.push(format!("heap\t{mb}")),
        Some(None) => lines.push("heap\tdefault".to_owned()),
        None => {}
    }
    // Windows' Hardware-accelerated GPU scheduling: DLSS frame generation
    // needs it on.
    if let Some(on) = scheduling {
        lines.push(format!("gpu_scheduling\t{}", u8::from(on)));
    }
    if let Some(path) = settings {
        lines.push(format!("settings\t{}", clean(&path.display().to_string())));
    }
    lines
}

fn cpu_line(name: Option<&str>) -> Option<String> {
    let name = name?.trim();
    (!name.is_empty()).then(|| format!("cpu            {name}"))
}

pub fn run(exe: Option<&Path>, apply: bool, heap: Option<HeapRead>) -> Result<()> {
    let hw = recommend::hardware();
    let proposal = recommend::propose(hw, heap.as_ref().map(|read| read.mb));
    println!("this PC        {}", recommend::hardware_line(hw));
    if let Some(line) = cpu_line(crate::header::cpu_name().as_deref()) {
        println!("{line}");
    }
    println!("class          {:?}, {:?}", proposal.family, proposal.tier);
    let settings = settings_file(exe);
    let changes = match &settings {
        Ok(path) => {
            println!("settings       {}", path.display());
            recommend::changes(&proposal, &recommend::current_in_files(path))
        }
        // Without the title's files: against a new install's (nothing set).
        Err(e) => {
            println!("settings       not found ({e}); shown against a new install");
            recommend::changes(&proposal, &|place: Place, key: &str| if place == Place::Menu && key == "console" { "series-x".to_owned() } else { String::new() })
        }
    };
    if changes.is_empty() {
        println!("\nNothing to change: the settings match the recommendation for this PC.");
    } else {
        println!("\nRecommended (now -> recommended):");
    }
    for c in &changes {
        println!("  {} : {} -> {}", c.line.key, c.from, c.line.value);
        println!("      {}", larp_core::i18n::text(c.line.why));
        println!("      [{}]", c.line.evidence);
        if c.line.key == "console" {
            println!("      (the series-s.cmd and series-x.cmd launchers name the console themselves: start {}.cmd)", c.line.value);
        }
    }
    if !proposal.advice.is_empty() {
        println!("\n{}", larp_core::i18n::text("recommend.advice"));
        for a in &proposal.advice {
            println!("  - {}", a.text());
            // The command for this executable, as the advisor gives it at the start.
            if let (Advice::Heap(mb), Some(read)) = (a, &heap) {
                for line in crate::advisor::heap_fix_for(None, &read.target, *mb) {
                    println!("    {line}");
                }
            }
        }
    }
    if !apply {
        if !changes.is_empty() {
            println!("\nNothing was changed. `larp recommend --apply` writes these lines; F10 has the same under \"{}\".", larp_core::i18n::text("recommend.row.label"));
        }
        return Ok(());
    }
    let path = settings?;
    let n = recommend::apply_to_files(&path, &changes).with_context(|| format!("writing {}", path.display()))?;
    println!("\n{n} written to {} and the menu's file beside it. A variable or launcher option that sets the same thing still goes first.", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{cpu_line, pc_lines};
    use larp_gpu::hwinfo::{Display, Hardware, Os, Vendor};
    use std::path::Path;

    #[test]
    fn the_pc_lines_name_each_part_once() {
        let hw = Hardware {
            gpu: "NVIDIA GeForce RTX 5070 Laptop GPU".to_owned(),
            vendor: Vendor::Nvidia,
            vram_mb: 8151,
            ram_gb: 32,
            threads: 28,
            os: Os::Windows11,
            display: Some(Display { width: 1920, height: 1080, refresh_hz: 165, hdr: false }),
        };
        let lines = pc_lines(&hw, Some("Intel(R) Core(TM) i7-14700HX\t"), Some(None), Some(false), Some(Path::new("C:\\Fervor\\data\\7952987A\\settings.ini")));
        assert_eq!(
            lines,
            [
                "gpu\tNVIDIA GeForce RTX 5070 Laptop GPU",
                "vendor\tnvidia",
                "vram_mb\t8151",
                "ram_gb\t32",
                "threads\t28",
                "os\tWindows 11",
                "cpu\tIntel(R) Core(TM) i7-14700HX",
                "display\t1920x1080 165",
                "hdr\t0",
                "heap\tdefault",
                "gpu_scheduling\t0",
                "settings\tC:\\Fervor\\data\\7952987A\\settings.ini",
            ]
        );
        let unknown = Hardware { gpu: String::new(), vendor: Vendor::Other, vram_mb: 0, ram_gb: 0, threads: 4, os: Os::Proton, display: None };
        assert_eq!(pc_lines(&unknown, None, None, None, None), ["vendor\tother", "threads\t4", "os\tLinux (Wine/Proton)"]);
    }

    #[test]
    fn recommend_names_the_processor_when_available() {
        let model = "Intel(R) Core(TM) Ultra 7 258V";
        assert_eq!(
            cpu_line(Some(model)).as_deref(),
            Some("cpu            Intel(R) Core(TM) Ultra 7 258V")
        );
        assert_eq!(cpu_line(Some("   ")), None);
        assert_eq!(cpu_line(None), None);
    }
}
