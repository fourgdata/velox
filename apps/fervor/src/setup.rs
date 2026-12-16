//! One-time PC setup the README asks for, done from buttons:
//! the dedicated GPU for `larp.exe`, the NVIDIA shader heap, the optional
//! Defender exclusion for the pipeline cache, and a desktop shortcut.

use crate::launch::hidden;
use std::path::Path;
use std::process::Command;

const GPU_PREFERENCES: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// Single quotes for a PowerShell string literal.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn powershell(script: &str) -> Result<String, String> {
    let out = hidden(Command::new("powershell.exe").args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]))
    .output()
    .map_err(|e| format!("could not start PowerShell: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("PowerShell failed")
            .trim()
            .to_owned())
    }
}

/// Runs a program as administrator (Windows asks the user) and waits for it.
fn elevated(program: &Path, args: &[&str]) -> Result<(), String> {
    let list = args
        .iter()
        .map(|a| ps_quote(a))
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(
        "$p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode",
        ps_quote(&program.to_string_lossy()),
        if list.is_empty() {
            "@()".to_owned()
        } else {
            list
        }
    );
    powershell(&script).map(drop).map_err(|e| {
        if e.contains("canceled") || e.contains("cancelled") {
            "Cancelled at the administrator prompt.".to_owned()
        } else {
            e
        }
    })
}

/// Whether Windows is told to run the engine on the high-performance GPU.
pub fn gpu_preference_set(engine: &Path) -> bool {
    hidden(
        Command::new("reg.exe")
            .args(["query", GPU_PREFERENCES, "/v"])
            .arg(engine),
    )
    .output()
    .is_ok_and(|o| {
        o.status.success() && String::from_utf8_lossy(&o.stdout).contains("GpuPreference=2")
    })
}

/// Windows Settings > Display > Graphics > High performance, for the engine
/// (needed on laptops so the game runs on the NVIDIA card).
pub fn set_gpu_preference(engine: &Path) -> Result<(), String> {
    let out = hidden(
        Command::new("reg.exe")
            .args(["add", GPU_PREFERENCES, "/v"])
            .arg(engine)
            .args(["/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"]),
    )
    .output()
    .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// `<engine> nv-profile --mb <mb>` as administrator: the NVIDIA driver's
/// shader heap for the engine (1024 for 8 to 10 GB cards, 2048 above). The
/// driver profile is matched by file name, so it is set again after the
/// engine's name changes.
pub fn set_shader_heap(engine: &Path, mb: u32) -> Result<(), String> {
    elevated(engine, &["nv-profile", "--mb", &mb.to_string()])
}

/// Windows Defender exclusion for the compiled pipeline cache (about 75,000
/// small files written at the first start).
pub fn add_defender_exclusion(root: &Path) -> Result<(), String> {
    let folder = root.join("cache").join("pipelines");
    let script = format!(
        "Add-MpPreference -ExclusionPath {}",
        ps_quote(&folder.to_string_lossy())
    );
    let ps = Path::new("powershell.exe");
    elevated(ps, &["-NoProfile", "-Command", &script])
}

/// A "Fervor" shortcut on the desktop that opens this launcher.
pub fn desktop_shortcut(exe: &Path, root: &Path) -> Result<(), String> {
    let script = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut([IO.Path]::Combine([Environment]::GetFolderPath('Desktop'), 'Fervor.lnk')); \
         $s.TargetPath = {}; $s.WorkingDirectory = {}; $s.Description = 'Fervor launcher'; $s.Save()",
        ps_quote(&exe.to_string_lossy()),
        ps_quote(&root.to_string_lossy())
    );
    powershell(&script).map(drop)
}

#[cfg(test)]
mod tests {
    use super::ps_quote;

    #[test]
    fn quotes_are_doubled_inside_powershell_literals() {
        assert_eq!(
            ps_quote(r"C:\Player's Games\Fervor"),
            r"'C:\Player''s Games\Fervor'"
        );
    }
}
