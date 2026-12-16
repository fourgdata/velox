//! Frame generation for GeForce RTX 20 and 30 cards: MFG Unlocker
//! (<https://github.com/dashdogy/MFG-Unlocker>, MIT, with program data from
//! Intel's XeSS SDK under Intel's terms) and NVIDIA Streamline's runtime
//! (<https://github.com/NVIDIA-RTX/Streamline>, MIT). Fervor ships neither:
//! on the player's request the launcher downloads each from its author's
//! release, checks the archive's and every file's SHA-256, and puts the files
//! where the engine looks for them: `mfg\MFGUnlocker.dll` (known by its
//! version resource, `apps/larp` `fgtools`) and `streamline\`, which the
//! start names with `LARP_STREAMLINE_DIR`. With both there the engine takes
//! the Streamline route for frame generation (`apps/larp` `mods::load_mfg`).
//!
//! RTX 40 and 50 cards need neither: DLSS frame generation is on the card,
//! and 3x and more are built in.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// One file taken out of a part's archive.
pub struct File {
    /// Its path inside the archive.
    inside: &'static str,
    /// Where it goes, relative to the Fervor folder.
    to: &'static str,
    sha256: &'static str,
}

/// One download.
pub struct Part {
    pub name: &'static str,
    url: &'static str,
    sha256: &'static str,
    /// The archive's size in MB, for the progress line.
    pub mb: u64,
    files: &'static [File],
    /// Where the part comes from, and its licence.
    pub home: &'static str,
}

pub const PARTS: [Part; 2] = [
    Part {
        name: "MFG Unlocker 1.7.3",
        url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
        sha256: "004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222",
        mb: 5,
        files: &[File {
            inside: "MFGUnlocker.dll",
            to: "mfg/MFGUnlocker.dll",
            sha256: "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        }],
        home: "https://github.com/dashdogy/MFG-Unlocker",
    },
    Part {
        name: "NVIDIA Streamline 2.14.16",
        url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
        sha256: "32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b",
        mb: 264,
        files: &[
            File {
                inside: "bin/x64/sl.interposer.dll",
                to: "streamline/sl.interposer.dll",
                sha256: "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            },
            File {
                inside: "bin/x64/sl.common.dll",
                to: "streamline/sl.common.dll",
                sha256: "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            },
            File {
                inside: "bin/x64/sl.dlss_g.dll",
                to: "streamline/sl.dlss_g.dll",
                sha256: "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            },
            File {
                inside: "bin/x64/sl.reflex.dll",
                to: "streamline/sl.reflex.dll",
                sha256: "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            },
            File {
                inside: "bin/x64/sl.pcl.dll",
                to: "streamline/sl.pcl.dll",
                sha256: "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            },
            File {
                inside: "license.txt",
                to: "streamline/license.txt",
                sha256: "7b6f23e7d6f3ad6292f9308d2b42cdc3d82ae4e9b2abb55f230279d83bedd43d",
            },
        ],
        home: "https://github.com/NVIDIA-RTX/Streamline",
    },
];

/// Says where the unlocker came from, beside it.
const NOTE: &str = "MFGUnlocker.dll was downloaded by the Fervor launcher from its author's \
release: https://github.com/dashdogy/MFG-Unlocker (MIT licence; it carries program data from \
Intel's XeSS SDK, under Intel's terms). Fervor does not ship it. Remove it on the launcher's \
Setup tab, or delete this folder.\r\n";
const NOTE_FILE: &str = "mfg/README.txt";

const STREAMLINE: &str = "streamline";
const INTERPOSER: &str = "sl.interposer.dll";

/// Whether every file is in place.
pub fn installed(root: &Path) -> bool {
    PARTS
        .iter()
        .flat_map(|p| p.files)
        .all(|f| root.join(f.to).is_file())
}

/// Whether any file is (a part installed, or left over).
pub fn any_installed(root: &Path) -> bool {
    PARTS
        .iter()
        .flat_map(|p| p.files)
        .any(|f| root.join(f.to).is_file())
}

/// The Streamline folder a start names, when its interposer is there.
pub fn streamline_dir(root: &Path) -> Option<PathBuf> {
    let dir = root.join(STREAMLINE);
    dir.join(INTERPOSER).is_file().then_some(dir)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_of(mut reader: impl Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex(&hash.finalize()))
}

/// Downloads `url` to `path` with curl.exe, saying how far it got.
fn download(part: &Part, path: &Path, status: &dyn Fn(String)) -> Result<(), String> {
    let _ = fs::remove_file(path);
    let mut child = crate::launch::hidden(
        Command::new("curl.exe")
            .args(["-fsSL", "--retry", "2", "-A", "fervor-launcher", "-o"])
            .arg(path)
            .arg(part.url),
    )
    .spawn()
    .map_err(|e| format!("could not run curl.exe: {e}"))?;
    loop {
        if let Some(done) = child.try_wait().map_err(|e| e.to_string())? {
            if done.success() {
                return Ok(());
            }
            let _ = fs::remove_file(path);
            return Err(format!("downloading {} failed ({done})", part.name));
        }
        let mb = fs::metadata(path).map_or(0, |m| m.len() >> 20);
        status(format!(
            "Downloading {}: {mb} of about {} MB...",
            part.name, part.mb
        ));
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// Takes `part`'s files out of the archive at `zip_path` into `root`, each
/// checked first. A file is written next to its place and then renamed.
fn unpack(root: &Path, part: &Part, zip_path: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", part.name))?;
    for f in part.files {
        let mut bytes = Vec::new();
        archive
            .by_name(f.inside)
            .map_err(|e| format!("{}: {} ({e})", part.name, f.inside))?
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{}: {} ({e})", part.name, f.inside))?;
        let sum = sha256_of(bytes.as_slice()).map_err(|e| e.to_string())?;
        if sum != f.sha256 {
            return Err(format!(
                "{}: {} is not the expected file (SHA-256 {sum})",
                part.name, f.inside
            ));
        }
        write_new(&root.join(f.to), &bytes)?;
    }
    Ok(())
}

fn write_new(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target.parent().ok_or("no folder")?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut temp = target.as_os_str().to_owned();
    temp.push(".part");
    let temp = PathBuf::from(temp);
    fs::write(&temp, bytes).map_err(|e| format!("{}: {e}", temp.display()))?;
    fs::rename(&temp, target).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("{}: {e}", target.display())
    })
}

/// Downloads, checks and installs every part. The archives are deleted
/// afterwards; a part already in place is not downloaded again.
pub fn install(root: &Path, status: &dyn Fn(String)) -> Result<String, String> {
    let downloads = root.join("cache").join("downloads");
    fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
    for part in &PARTS {
        if part.files.iter().all(|f| root.join(f.to).is_file()) {
            continue;
        }
        let zip_path = downloads.join(part.url.rsplit('/').next().unwrap_or("part.zip"));
        download(part, &zip_path, status)?;
        status(format!("Checking {}...", part.name));
        let sum = fs::File::open(&zip_path)
            .and_then(sha256_of)
            .map_err(|e| e.to_string())?;
        if sum != part.sha256 {
            let _ = fs::remove_file(&zip_path);
            return Err(format!(
                "{} is not the expected download (SHA-256 {sum}); nothing was installed from it",
                part.name
            ));
        }
        let result = unpack(root, part, &zip_path);
        let _ = fs::remove_file(&zip_path);
        result?;
    }
    write_new(&root.join(NOTE_FILE), NOTE.as_bytes())?;
    Ok("Frame generation files installed: start the game, then pick DLSS as the frame generator in F10.".to_owned())
}

/// Removes the files [`install`] put in place (only those), and their folders
/// when nothing else is left in them.
pub fn remove(root: &Path) -> Result<String, String> {
    let files = PARTS
        .iter()
        .flat_map(|p| p.files)
        .map(|f| f.to)
        .chain([NOTE_FILE]);
    for to in files {
        match fs::remove_file(root.join(to)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(format!("{to}: {e} (close the game first)"));
            }
            _ => {}
        }
    }
    for dir in ["mfg", STREAMLINE] {
        let _ = fs::remove_dir(root.join(dir));
    }
    Ok("MFG Unlocker and Streamline removed.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("fervor-fgpack-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn every_file_has_a_checksum_and_a_place_of_its_own() {
        let mut places = std::collections::HashSet::new();
        for part in &PARTS {
            assert_eq!(part.sha256.len(), 64, "{}", part.name);
            assert!(part.url.starts_with("https://github.com/"), "{}", part.name);
            for f in part.files {
                assert_eq!(f.sha256.len(), 64, "{}", f.inside);
                assert!(
                    f.sha256
                        .chars()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                );
                assert!(places.insert(f.to), "{}", f.to);
            }
        }
        // The engine looks for these names (`apps/larp` `fgtools`, `larp-gpu` `slfg`).
        assert!(places.contains("mfg/MFGUnlocker.dll"));
        for name in [
            "sl.interposer.dll",
            "sl.common.dll",
            "sl.dlss_g.dll",
            "sl.reflex.dll",
            "sl.pcl.dll",
        ] {
            assert!(
                places.contains(format!("streamline/{name}").as_str()),
                "{name}"
            );
        }
    }

    #[test]
    fn checked_files_unpack_and_remove_leaves_other_files() {
        let root = temp("unpack");
        let zip_path = root.join("part.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        let options: zip::write::SimpleFileOptions = Default::default();
        zip.start_file("a.dll", options).unwrap();
        zip.write_all(b"abc").unwrap();
        zip.finish().unwrap();
        // SHA-256 of "abc".
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let good = Part {
            name: "test",
            url: "https://github.com/x",
            sha256: "",
            mb: 0,
            files: &[File {
                inside: "a.dll",
                to: "mfg/a.dll",
                sha256: ABC,
            }],
            home: "",
        };
        unpack(&root, &good, &zip_path).unwrap();
        assert_eq!(fs::read(root.join("mfg/a.dll")).unwrap(), b"abc");
        let bad = Part {
            files: &[File {
                inside: "a.dll",
                to: "mfg/b.dll",
                sha256: "00",
            }],
            ..good
        };
        assert!(
            unpack(&root, &bad, &zip_path)
                .unwrap_err()
                .contains("not the expected file")
        );
        assert!(!root.join("mfg/b.dll").exists());

        // Remove takes only Fervor's files; the player's own stay.
        write_new(&root.join("mfg/MFGUnlocker.dll"), b"x").unwrap();
        write_new(&root.join("streamline/sl.interposer.dll"), b"x").unwrap();
        assert!(any_installed(&root) && !installed(&root));
        assert!(streamline_dir(&root).is_some());
        remove(&root).unwrap();
        assert!(!any_installed(&root));
        assert!(root.join("mfg/a.dll").is_file());
        assert!(!root.join(STREAMLINE).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
