//! The mods folder, `mods\` in the Fervor folder. Fervor ships no mods: the
//! player brings each mod's files. At each start the engine loads every
//! `.dll` and `.asi` directly in `mods\`, then in `bin\mods\` and the shared
//! `%LOCALAPPDATA%\larp\mods\`, in file-name order, each file name once
//! (`apps/larp/src/mods.rs`, `load_mods`). Files in subfolders are not
//! loaded, and an `.asi` beside a plugin host that loads them itself
//! (ViceHook) is left to that host.
//!
//! A mod turned off here gets `.off` after its name, which the engine does
//! not load; a removed one is moved to `_removed\` in its folder. Nothing is
//! deleted.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const FOLDER: &str = "mods";
const OFF: &str = ".off";
const REMOVED: &str = "_removed";
/// Plugin hosts that load the `.asi` files beside them (lowercase), as the
/// engine's `ASI_HOSTS`.
const ASI_HOSTS: [&str; 1] = ["vicehook.dll"];

/// The folders the engine loads mods from, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Fervor,
    Bin,
    Shared,
}

impl Place {
    pub fn label(self) -> &'static str {
        match self {
            Place::Fervor => "mods",
            Place::Bin => "bin\\mods",
            Place::Shared => "AppData (shared)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Loaded by the engine at the start.
    Loads,
    /// An `.asi` beside this plugin host, which loads it.
    ByHost(String),
    /// Turned off (`.off` after its name).
    Off,
    /// A file of the same name in this earlier folder is loaded instead.
    Hidden(Place),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mod {
    /// The file as it is now (with `.off` when turned off).
    pub path: PathBuf,
    /// The name it loads under, `name.asi` or `name.dll`.
    pub name: String,
    pub place: Place,
    pub status: Status,
    pub bytes: u64,
}

impl Mod {
    pub fn on(&self) -> bool {
        self.status != Status::Off
    }

    pub fn kind(&self) -> &'static str {
        if self.name.to_ascii_lowercase().ends_with(".asi") {
            "ASI plugin"
        } else {
            "DLL"
        }
    }
}

/// `mods\` in the Fervor folder: where the launcher adds mods.
pub fn folder(root: &Path) -> PathBuf {
    root.join(FOLDER)
}

/// The engine's mod folders for a Fervor folder, in its order.
pub fn folders(root: &Path) -> Vec<(Place, PathBuf)> {
    let mut out = vec![
        (Place::Fervor, folder(root)),
        (Place::Bin, root.join("bin").join(FOLDER)),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out.push((
            Place::Shared,
            PathBuf::from(local).join("larp").join(FOLDER),
        ));
    }
    out
}

/// The name a file loads under and whether it is on: `x.asi` and `x.dll`
/// are on, `x.asi.off` and `x.dll.off` off; any other file is no mod.
fn load_name(file: &str) -> Option<(String, bool)> {
    let lower = file.to_ascii_lowercase();
    let (name, on) = match lower.strip_suffix(OFF) {
        Some(_) => (&file[..file.len() - OFF.len()], false),
        None => (file, true),
    };
    let ext = Path::new(name)
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase();
    (matches!(ext.as_str(), "dll" | "asi") && name.len() > ext.len() + 1)
        .then(|| (name.to_owned(), on))
}

/// The mods in `folders` (each one's files: path and size), with what the
/// engine does with each, folders in the engine's order and files by name.
fn statuses(folders: Vec<(Place, Vec<(PathBuf, u64)>)>) -> Vec<Mod> {
    let mut seen: Vec<(String, Place)> = Vec::new();
    let mut out = Vec::new();
    for (place, mut files) in folders {
        files.sort();
        let mods: Vec<(PathBuf, u64, String, bool)> = files
            .into_iter()
            .filter_map(|(path, bytes)| {
                let file = path.file_name()?.to_string_lossy().into_owned();
                let (name, on) = load_name(&file)?;
                Some((path, bytes, name, on))
            })
            .collect();
        let earlier = |name: &str, seen: &[(String, Place)]| {
            seen.iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, p)| *p)
        };
        let host = mods
            .iter()
            .find(|(_, _, name, on)| {
                *on && ASI_HOSTS.contains(&name.to_ascii_lowercase().as_str())
                    && earlier(name, &seen).is_none()
            })
            .map(|(_, _, name, _)| name.clone());
        let mut here = HashSet::new();
        for (path, bytes, name, on) in mods {
            let status = if !on {
                Status::Off
            } else if let Some(first) = earlier(&name, &seen) {
                Status::Hidden(first)
            } else if let Some(host) = host
                .as_ref()
                .filter(|_| name.to_ascii_lowercase().ends_with(".asi"))
            {
                Status::ByHost(host.clone())
            } else {
                Status::Loads
            };
            if on {
                here.insert(name.to_ascii_lowercase());
            }
            out.push(Mod {
                path,
                name,
                place,
                status,
                bytes,
            });
        }
        seen.extend(here.into_iter().map(|n| (n, place)));
    }
    out
}

fn files_in(dir: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (e.path(), meta.len()))
        })
        .collect()
}

/// Every mod in the engine's mod folders for this Fervor folder.
pub fn list(root: &Path) -> Vec<Mod> {
    statuses(
        folders(root)
            .into_iter()
            .map(|(place, dir)| (place, files_in(&dir)))
            .collect(),
    )
}

/// The files in `mods\` that are no mod (a mod's settings and data).
pub fn other_files(root: &Path) -> usize {
    files_in(&folder(root))
        .iter()
        .filter(|(p, _)| {
            p.file_name()
                .and_then(|n| load_name(&n.to_string_lossy()))
                .is_none()
        })
        .count()
}

/// Turns a mod on or off by its name (`.off` after it or not).
pub fn set_on(m: &Mod, on: bool) -> Result<(), String> {
    let dir = m.path.parent().ok_or("the mod has no folder")?;
    let target = if on {
        dir.join(&m.name)
    } else {
        dir.join(format!("{}{OFF}", m.name))
    };
    if target == m.path {
        return Ok(());
    }
    if target.exists() {
        return Err(format!(
            "{} is there already: remove one of the two copies of {}.",
            target.display(),
            m.name
        ));
    }
    fs::rename(&m.path, &target).map_err(|e| format!("{}: {e}", m.path.display()))
}

/// Moves a file into `_removed\` in its own folder, replacing an older
/// removed copy of it. Returns where it went.
fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no folder"))?
        .join(REMOVED);
    fs::create_dir_all(&dir)?;
    let target = dir.join(
        path.file_name()
            .ok_or_else(|| io::Error::other("no name"))?,
    );
    if target.is_file() {
        fs::remove_file(&target)?;
    }
    fs::rename(path, &target)?;
    Ok(target)
}

/// Moves a mod to `_removed\` in its folder.
pub fn remove(m: &Mod) -> Result<(), String> {
    set_aside(&m.path)
        .map(drop)
        .map_err(|e| format!("{}: {e}", m.path.display()))
}

/// What [`add`] put in `mods\`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    /// Files written.
    pub files: usize,
    /// Mods among them that the engine will load (file names).
    pub mods: Vec<String>,
    /// `.dll` and `.asi` files that landed in a subfolder, where the engine
    /// does not load them (paths inside `mods\`).
    pub nested: Vec<String>,
}

impl Added {
    /// What happened, for the launcher's status line.
    pub fn summary(&self) -> String {
        let mut text = match self.mods.len() {
            0 => format!(
                "{} files added to the mods folder, but none is a .dll or .asi the game loads.",
                self.files
            ),
            1 => format!("Added {}. It loads at the next start.", self.mods[0]),
            n => format!("Added {n} mods. They load at the next start."),
        };
        if !self.nested.is_empty() {
            text.push_str(&format!(
                " Not loaded, because they are in a subfolder: {}. Move them into the mods folder itself if the mod's instructions say so.",
                self.nested.join(", ")
            ));
        }
        text
    }

    fn wrote(&mut self, rel: &Path) {
        self.files += 1;
        let Some(name) = rel.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        if load_name(&name).is_some_and(|(_, on)| on) {
            if rel.components().count() == 1 {
                self.mods.push(name);
            } else {
                self.nested.push(rel.display().to_string());
            }
        }
    }
}

/// Before a mod file is written at `target`: an earlier copy of it that was
/// turned off goes to `_removed\`, so the new copy is the only one.
fn replace_turned_off(target: &Path) -> io::Result<()> {
    let mut off = target.as_os_str().to_owned();
    off.push(OFF);
    let off = PathBuf::from(off);
    if off.is_file() {
        set_aside(&off)?;
    }
    Ok(())
}

/// Adds files to `mods\`: a `.zip` is unpacked into it ([`add_zip`]), any
/// other file copied as it is (a mod's settings files go beside it).
pub fn add(root: &Path, files: &[PathBuf]) -> Result<Added, String> {
    let dir = folder(root);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut added = Added::default();
    for file in files {
        let ext = file
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        match ext.as_deref() {
            Some("zip") => add_zip(&dir, file, &mut added)?,
            Some("7z" | "rar") => {
                return Err(format!(
                    "{}: Fervor unpacks .zip files only. Unpack it with 7-Zip or WinRAR first, then add the files inside.",
                    file.display()
                ));
            }
            _ => {
                let name = file
                    .file_name()
                    .ok_or_else(|| format!("{} is not a file", file.display()))?;
                let target = dir.join(name);
                if target == *file {
                    continue;
                }
                replace_turned_off(&target).map_err(|e| format!("{}: {e}", target.display()))?;
                fs::copy(file, &target).map_err(|e| format!("{}: {e}", file.display()))?;
                added.wrote(Path::new(name));
            }
        }
    }
    Ok(added)
}

/// The folders to drop from the front of a zip's entries: while every file
/// is inside one same top folder, that folder (a mod zipped with its own
/// folder around it, `Mod\Mod.asi`, unpacks as `Mod.asi`).
fn common_top(names: &[PathBuf]) -> usize {
    let mut depth = 0;
    loop {
        let mut top: Option<Component> = None;
        for name in names {
            let mut parts = name.components().skip(depth);
            let (Some(first), Some(_)) = (parts.next(), parts.next()) else {
                return depth;
            };
            match top {
                None => top = Some(first),
                Some(t) if t == first => {}
                Some(_) => return depth,
            }
        }
        if top.is_none() {
            return depth;
        }
        depth += 1;
    }
}

/// Unpacks a mod's `.zip` into the mods folder `dir` ([`common_top`] folders
/// dropped). Entries that would land outside `dir` and links are skipped.
fn add_zip(dir: &Path, zip_path: &Path, added: &mut Added) -> Result<(), String> {
    let shown = zip_path.display();
    let file = fs::File::open(zip_path).map_err(|e| format!("{shown}: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("{shown}: {e}"))?;
    let mut entries = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| format!("{shown}: {e}"))?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        if let Some(name) = entry.enclosed_name() {
            entries.push((i, name));
        }
    }
    if entries.is_empty() {
        return Err(format!("{shown} has no files in it."));
    }
    let names: Vec<PathBuf> = entries.iter().map(|(_, n)| n.clone()).collect();
    let drop = common_top(&names);
    for (i, name) in entries {
        let rel: PathBuf = name.components().skip(drop).collect();
        let target = dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        replace_turned_off(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        let mut entry = archive.by_index(i).map_err(|e| format!("{shown}: {e}"))?;
        let mut out =
            fs::File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        io::copy(&mut entry, &mut out).map_err(|e| format!("{}: {e}", rel.display()))?;
        added.wrote(&rel);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fervor-mods-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files(names: &[&str]) -> Vec<(PathBuf, u64)> {
        names.iter().map(|n| (PathBuf::from(n), 1)).collect()
    }

    #[test]
    fn only_dll_and_asi_files_are_mods_and_off_is_a_suffix() {
        assert_eq!(load_name("Trainer.asi"), Some(("Trainer.asi".into(), true)));
        assert_eq!(load_name("hook.DLL"), Some(("hook.DLL".into(), true)));
        assert_eq!(load_name("hook.dll.off"), Some(("hook.dll".into(), false)));
        assert_eq!(load_name("hook.DLL.OFF"), Some(("hook.DLL".into(), false)));
        assert_eq!(load_name("Trainer.ini"), None);
        assert_eq!(load_name("readme.txt.off"), None);
        assert_eq!(load_name(".asi"), None);
        assert_eq!(load_name("asi"), None);
    }

    #[test]
    fn statuses_follow_the_engine_s_order_hosts_and_duplicates() {
        let mods = statuses(vec![
            (
                Place::Fervor,
                files(&["b.asi", "ViceHook.dll", "a.asi", "notes.ini", "old.dll.off"]),
            ),
            (Place::Bin, files(&["a.asi", "c.dll", "old.dll"])),
        ]);
        let got: Vec<(&str, Place, Status)> = mods
            .iter()
            .map(|m| (m.name.as_str(), m.place, m.status.clone()))
            .collect();
        let host = || Status::ByHost("ViceHook.dll".into());
        assert_eq!(
            got,
            vec![
                ("ViceHook.dll", Place::Fervor, Status::Loads),
                ("a.asi", Place::Fervor, host()),
                ("b.asi", Place::Fervor, host()),
                ("old.dll", Place::Fervor, Status::Off),
                // The same name in an earlier folder wins; one turned off
                // there does not hide this one.
                ("a.asi", Place::Bin, Status::Hidden(Place::Fervor)),
                ("c.dll", Place::Bin, Status::Loads),
                ("old.dll", Place::Bin, Status::Loads),
            ]
        );
    }

    #[test]
    fn a_turned_off_host_leaves_the_asi_files_to_the_engine() {
        let mods = statuses(vec![(Place::Fervor, files(&["a.asi", "vicehook.dll.off"]))]);
        assert_eq!(mods[0].status, Status::Loads);
        assert_eq!(mods[1].status, Status::Off);
    }

    #[test]
    fn turning_a_mod_off_and_on_renames_it_and_removing_sets_it_aside() {
        let root = temp("toggle");
        let dir = folder(&root);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Trainer.asi"), b"x").unwrap();
        fs::write(dir.join("Trainer.ini"), b"x").unwrap();
        let find = |root: &Path| {
            list(root)
                .into_iter()
                .find(|m| m.place == Place::Fervor && m.name == "Trainer.asi")
                .unwrap()
        };
        set_on(&find(&root), false).unwrap();
        assert!(dir.join("Trainer.asi.off").is_file());
        assert!(!dir.join("Trainer.asi").exists());
        assert_eq!(find(&root).status, Status::Off);
        set_on(&find(&root), true).unwrap();
        assert!(dir.join("Trainer.asi").is_file());
        assert_eq!(find(&root).status, Status::Loads);
        assert_eq!(other_files(&root), 1);
        remove(&find(&root)).unwrap();
        assert!(dir.join(REMOVED).join("Trainer.asi").is_file());
        assert!(
            list(&root).iter().all(|m| m.place != Place::Fervor),
            "a removed mod is not listed"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_wrapping_folder_is_dropped_but_a_mixed_top_is_kept() {
        let p = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(common_top(&p(&["Mod/Mod.asi", "Mod/Mod.ini"])), 1);
        assert_eq!(common_top(&p(&["Mod/inner/a.asi", "Mod/inner/b.ini"])), 2);
        assert_eq!(common_top(&p(&["Mod/a.asi", "readme.txt"])), 0);
        assert_eq!(common_top(&p(&["a/x.asi", "b/y.asi"])), 0);
        assert_eq!(common_top(&p(&["Mod/a.asi"])), 1);
        assert_eq!(common_top(&p(&[])), 0);
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_zip_unpacks_into_the_mods_folder_and_says_what_will_not_load() {
        let root = temp("zip");
        let src = root.join("download");
        fs::create_dir_all(&src).unwrap();
        let zip = src.join("CoolMod.zip");
        write_zip(
            &zip,
            &[
                ("CoolMod/CoolMod.asi", b"asi"),
                ("CoolMod/CoolMod.ini", b"[cfg]"),
                ("CoolMod/extras/Helper.dll", b"dll"),
                ("../escape.asi", b"bad"),
            ],
        );
        // An older copy of the mod, turned off, gives way to the new one.
        let dir = folder(&root);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("CoolMod.asi.off"), b"old").unwrap();
        let added = add(&root, &[zip]).unwrap();
        assert_eq!(fs::read(dir.join("CoolMod.asi")).unwrap(), b"asi");
        assert_eq!(fs::read(dir.join("CoolMod.ini")).unwrap(), b"[cfg]");
        assert!(dir.join("extras").join("Helper.dll").is_file());
        assert!(!dir.join("CoolMod.asi.off").exists());
        assert!(dir.join(REMOVED).join("CoolMod.asi.off").is_file());
        assert!(!root.join("escape.asi").exists() && !dir.join("escape.asi").exists());
        assert_eq!(added.files, 3);
        assert_eq!(added.mods, vec!["CoolMod.asi".to_owned()]);
        assert_eq!(
            added.nested,
            vec![Path::new("extras").join("Helper.dll").display().to_string()]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn loose_files_are_copied_as_they_are() {
        let root = temp("files");
        let src = root.join("download");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("Fps.asi"), b"a").unwrap();
        fs::write(src.join("Fps.ini"), b"b").unwrap();
        let added = add(&root, &[src.join("Fps.asi"), src.join("Fps.ini")]).unwrap();
        assert_eq!(added.files, 2);
        assert_eq!(added.mods, vec!["Fps.asi".to_owned()]);
        assert!(added.nested.is_empty());
        assert!(folder(&root).join("Fps.ini").is_file());
        assert!(add(&root, &[src.join("pack.7z")]).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
