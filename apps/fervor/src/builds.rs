//! Engine builds: which one is installed, the ones kept in `_builds\`,
//! switching between them, installing the newest release from GitHub, and
//! moving the older package's files out of the way.

use crate::launch::{ENGINE_EXE, VELOX_ENGINE_EXE, hidden};
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const REPO: &str = "fervorlabs/fervor";
pub const BUILDS: &str = "_builds";

#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    pub name: String,
    pub dir: PathBuf,
    /// The SHA-256 the build's checksum file states (upper-case hex).
    pub sha256: Option<String>,
}

impl Build {
    pub fn profiling(&self) -> bool {
        self.name.contains("tracy")
    }

    fn engine(&self) -> Option<PathBuf> {
        [ENGINE_EXE, VELOX_ENGINE_EXE, "larp.exe"]
            .into_iter()
            .map(|n| self.dir.join("bin").join(n))
            .find(|p| p.is_file())
    }
}

pub fn sha256_of(path: &Path) -> io::Result<String> {
    use std::io::Read;
    let mut hasher = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect())
}

fn stated_sha(dir: &Path) -> Option<String> {
    [
        "fervor-engine.exe.sha256",
        "velox-engine.exe.sha256",
        "larp.exe.sha256",
    ]
        .into_iter()
        .find_map(|n| fs::read_to_string(dir.join(n)).ok())
        .and_then(|t| {
            t.split_whitespace()
                .next()
                .map(|h| h.trim_start_matches('\u{feff}').to_ascii_uppercase())
        })
        .filter(|h| h.len() == 64)
}

/// The builds unpacked in `_builds\`, newest name last.
pub fn local(root: &Path) -> Vec<Build> {
    let mut out: Vec<Build> = fs::read_dir(root.join(BUILDS))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| Build {
            name: e.file_name().to_string_lossy().into_owned(),
            dir: e.path(),
            sha256: stated_sha(&e.path()),
        })
        .filter(|b| b.engine().is_some())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Copies a directory tree, replacing what is at `to`.
fn replace_dir(from: &Path, to: &Path) -> io::Result<()> {
    if to.exists() {
        fs::remove_dir_all(to)?;
    }
    copy_dir(from, to)
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// What installing a build did that the user should know.
#[derive(Debug, Default)]
pub struct Installed {
    /// A newer launcher was put in place: it is used from the next start.
    pub launcher_updated: bool,
}

/// Installs a build from `_builds\`: its engine as `bin\fervor-engine.exe`
/// (after its checksum is checked), its replacement shaders and tools, and
/// its launcher when it differs from the running one.
pub fn install(root: &Path, build: &Build) -> Result<Installed, String> {
    let engine = build
        .engine()
        .ok_or_else(|| format!("{} has no engine in bin", build.name))?;
    let got = sha256_of(&engine).map_err(|e| e.to_string())?;
    match &build.sha256 {
        Some(want) if *want == got => {}
        Some(want) => {
            return Err(format!(
                "{}: the engine's SHA-256 is {got}, its checksum file says {want}. Not installed.",
                build.name
            ));
        }
        None => {
            return Err(format!(
                "{} has no checksum file. Not installed.",
                build.name
            ));
        }
    }
    let bin = root.join("bin");
    fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    fs::copy(&engine, bin.join(ENGINE_EXE))
        .map_err(|e| format!("copying the engine: {e} (is the game still running?)"))?;
    let shaders = build.dir.join("bin").join("shader-replace");
    if shaders.is_dir() {
        replace_dir(&shaders, &bin.join("shader-replace"))
            .map_err(|e| format!("copying shader-replace: {e}"))?;
    }
    let tools = build.dir.join("tools");
    if tools.is_dir() {
        copy_dir(&tools, &root.join("tools")).map_err(|e| format!("copying tools: {e}"))?;
    }
    // The runtimes the package carries (Direct3D 12 Agility SDK, DLSS).
    for dir in ["D3D12", "dlss"] {
        let from = build.dir.join("bin").join(dir);
        if from.is_dir() {
            copy_dir(&from, &bin.join(dir))
                .map_err(|e| format!("copying bin\\{dir}: {e} (is the game still running?)"))?;
        }
    }
    // The Visual C++ runtime beside the engine.
    for dll in ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"] {
        let from = build.dir.join("bin").join(dll);
        if from.is_file() {
            fs::copy(&from, bin.join(dll))
                .map_err(|e| format!("copying {dll}: {e} (is the game still running?)"))?;
        }
    }
    for doc in ["README.txt", "LICENSE.txt", "controls.example.ini"] {
        let from = build.dir.join(doc);
        if from.is_file() {
            let _ = fs::copy(&from, root.join(doc));
        }
    }
    let mut done = Installed::default();
    let new_launcher = build.dir.join("Fervor.exe");
    if let Ok(current) = std::env::current_exe()
        && new_launcher.is_file()
        && sha256_of(&new_launcher).ok() != sha256_of(&current).ok()
    {
        // A running program can be renamed but not overwritten.
        let old = current.with_file_name("Fervor.old.exe");
        let _ = fs::remove_file(&old);
        if fs::rename(&current, &old).is_ok() {
            fs::copy(&new_launcher, &current).map_err(|e| format!("updating the launcher: {e}"))?;
            done.launcher_updated = true;
        }
    }
    Ok(done)
}

/// Which build the installed engine is, by its SHA-256: one in `_builds\`,
/// or the one unpacked with this launcher (its checksum file in the folder).
pub fn installed(root: &Path, builds: &[Build]) -> Option<String> {
    let engine = crate::launch::engine(root)?;
    let sha = sha256_of(&engine).ok()?;
    if let Some(b) = builds
        .iter()
        .find(|b| b.sha256.as_deref() == Some(sha.as_str()))
    {
        return Some(b.name.clone());
    }
    if stated_sha(root).as_deref() == Some(sha.as_str()) {
        return Some(format!(
            "fervor-{} (came with this launcher)",
            env!("CARGO_PKG_VERSION")
        ));
    }
    Some("an unknown build".to_owned())
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = hidden(
        Command::new("curl.exe")
            .args(["-fsSL", "--retry", "2", "-A", "fervor-launcher"])
            .args(args),
    )
    .output()
    .map_err(|e| format!("could not run curl.exe: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    /// (file name, download URL) of each zip.
    pub zips: Vec<(String, String)>,
}

pub fn latest_release() -> Result<Release, String> {
    let body = curl(&[&format!(
        "https://api.github.com/repos/{REPO}/releases/latest"
    )])?;
    parse_release(&body)
}

pub fn parse_release(body: &[u8]) -> Result<Release, String> {
    let json: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    let tag = json["tag_name"]
        .as_str()
        .ok_or("no release found")?
        .to_owned();
    let zips = json["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some((
                a["name"].as_str()?.to_owned(),
                a["browser_download_url"].as_str()?.to_owned(),
            ))
        })
        .filter(|(n, _)| n.ends_with(".zip"))
        .collect();
    Ok(Release { tag, zips })
}

/// Downloads every zip of a release into `_builds\` and unpacks each into a
/// folder of its name. Returns the unpacked builds.
pub fn download(
    root: &Path,
    release: &Release,
    status: &dyn Fn(String),
) -> Result<Vec<Build>, String> {
    let dir = root.join(BUILDS);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (name, url) in &release.zips {
        status(format!("Downloading {name}..."));
        let zip_path = dir.join(name);
        curl(&["-o", &zip_path.to_string_lossy(), url])?;
        status(format!("Unpacking {name}..."));
        let stem = name.trim_end_matches(".zip");
        let target = dir.join(stem);
        if target.exists() {
            fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
        }
        let file = fs::File::open(&zip_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("{name}: {e}"))?;
        archive
            .extract(&target)
            .map_err(|e| format!("{name}: {e}"))?;
        let _ = fs::remove_file(&zip_path);
        out.push(Build {
            name: stem.to_owned(),
            dir: target.clone(),
            sha256: stated_sha(&target),
        });
    }
    Ok(out)
}

/// Files of the packages Fervor started from, which the launcher replaces:
/// LarpCity's scripts, then Velox's (Fervor's name before 0.8.0). Paths are
/// relative to the Fervor folder.
const OLDER_FILES: [&str; 25] = [
    "series-s.cmd",
    "series-x.cmd",
    "configure.cmd",
    "update-from-old-folder.cmd",
    "use-normal-build.cmd",
    "use-profiling-build.cmd",
    "BUILD.txt",
    "FRAME-GENERATION.md",
    "user.example.env",
    "user.example.ps1",
    "2b-Optional-Defender-Exclusion-RunAsAdmin.bat",
    "options.ini",
    "user.env",
    "bin/launch.ps1",
    "bin/configure.ps1",
    "bin/update-from-old-folder.ps1",
    "bin/larp.exe",
    "Velox.exe",
    "Velox.old.exe",
    "velox.ini",
    "bin/velox-engine.exe",
    "velox-engine.exe.sha256",
    "tools/Profile-Velox.ps1",
    "cache/velox-shaders.txt",
    "cache/velox-prepare-progress.txt",
];

pub fn older_files(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = OLDER_FILES
        .iter()
        .map(|f| root.join(f))
        .filter(|p| p.is_file())
        .collect();
    // The older package's README (Fervor's own names Fervor first).
    let readme = root.join("README.txt");
    if fs::read_to_string(&readme).is_ok_and(|t| !t.trim_start().starts_with("Fervor")) {
        out.push(readme);
    }
    // Builds unpacked with the older engine name.
    for build in local(root) {
        if build.dir.join("bin").join("larp.exe").is_file() {
            out.push(build.dir);
        }
    }
    out
}

/// Moves the older package's files into `_old\` (nothing is deleted).
/// Variables in `user.env` the launcher has no control for are kept in
/// `extra.env`. The engine must already be in place as `fervor-engine.exe`,
/// and the settings saved to `fervor.ini`.
pub fn tidy(root: &Path) -> Result<usize, String> {
    if !root.join("bin").join(ENGINE_EXE).is_file() {
        return Err("Install a Fervor 0.2 or newer build first.".to_owned());
    }
    if !root.join("fervor.ini").is_file() {
        return Err("Save the settings first.".to_owned());
    }
    let user_env = crate::config::read_or_empty(&root.join("user.env")).unwrap_or_default();
    let managed = [
        "LARP_PERF_OVERLAY",
        "LARP_UPSCALER_SCALE",
        "LARP_RESOLUTION",
        "LARP_CORES",
        "LARP_HDR",
    ];
    let extra: Vec<&str> = user_env
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#') && !t.starts_with(';')
        })
        .filter(|l| {
            !managed
                .iter()
                .any(|m| l.trim().to_ascii_uppercase().starts_with(&format!("{m}=")))
        })
        .collect();
    if !extra.is_empty() && !root.join("extra.env").exists() {
        let text = format!(
            "# Extra engine variables, set after the launcher's settings. NAME=value a line.\r\n{}\r\n",
            extra.join("\r\n")
        );
        fs::write(root.join("extra.env"), text).map_err(|e| e.to_string())?;
    }
    let old = root.join("_old");
    let mut moved = 0;
    for path in older_files(root) {
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let target = old.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if target.exists() {
            let _ = if target.is_dir() {
                fs::remove_dir_all(&target)
            } else {
                fs::remove_file(&target)
            };
        }
        fs::rename(&path, &target).map_err(|e| format!("moving {}: {e}", rel.display()))?;
        moved += 1;
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_release_answer() {
        let body = br#"{"tag_name":"fervor-0.2.0","assets":[
            {"name":"fervor-0.2.0.zip","browser_download_url":"https://example.invalid/a.zip"},
            {"name":"notes.txt","browser_download_url":"https://example.invalid/n.txt"}]}"#;
        let r = parse_release(body).unwrap();
        assert_eq!(r.tag, "fervor-0.2.0");
        assert_eq!(
            r.zips,
            vec![(
                "fervor-0.2.0.zip".to_owned(),
                "https://example.invalid/a.zip".to_owned()
            )]
        );
    }

    #[test]
    fn sha256_matches_the_standard_test_vector() {
        let dir = std::env::temp_dir().join(format!("fervor-sha-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("abc");
        fs::write(&f, b"abc").unwrap();
        assert_eq!(
            sha256_of(&f).unwrap(),
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
