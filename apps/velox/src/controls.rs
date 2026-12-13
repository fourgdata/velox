//! Velox's mouse and keyboard layout: written as `controls.ini` in the Velox
//! folder before the first start, so a new install plays with it. A folder
//! that already has a `controls.ini` keeps its own; F10 -> Controls can
//! switch to the engine's Classic PC or Modern PC layouts at any time.

use std::fs;
use std::io;
use std::path::Path;

/// The layout. The names are the pad buttons each key presses (`sprint` is
/// A, `jump` is X, `reload` is B, `enter_vehicle` is Y, `crouch` is the left
/// stick click, `look_behind` the right one); `profile = custom` keeps the
/// engine from replacing it with one of its presets.
pub const LAYOUT: &str = "\
; Velox's mouse & keyboard layout (editable live in F10 -> Controls).
; F10 -> Controls can switch to Classic PC or Modern PC; any rebind is saved here.
; Delete this file to have the launcher write this layout again.
profile = custom
keyboard_driving = 1

; Movement (left stick)
move_up = W
move_down = S
move_left = A
move_right = D

; Run (Shift) and confirm in menus (Enter): A
sprint = SHIFT
confirm = ENTER
; Jump and melee: X
jump = SPACE, X
; Reload, and back in menus: B
reload = R
cancel = BACKSPACE
; Enter or exit a vehicle: Y
enter_vehicle = F
; Interact: D-pad right
interact = E
; Weapon wheel: LB
weapon_wheel = TAB
; Cover, and fire from a vehicle: RB
cover = Q, MOUSE5
; Crouch, and the horn at the wheel: left stick click
crouch = CTRL
; Look behind: right stick click
look_behind = C, MOUSE3
; Focus / special (both stick clicks)
focus = CAPSLOCK, MOUSE4
menu = ESC
view = V

; D-pad (up is the phone)
dpad_up = UP
dpad_down = DOWN
dpad_left = LEFT
dpad_right = RIGHT

; At the wheel
handbrake = SPACE
headlights = H

; The mouse moves the right stick while Alt is held; IJKL are the right
; stick for lock picking and wiring puzzles.
right_stick_mouse = ALT
right_stick_up = I
right_stick_down = K
right_stick_left = J
right_stick_right = L

; The mouse buttons are the triggers (left: shoot / gas, right: aim / brake).
shoot_key = none
aim_key = none
; The mouse wheel switches the weapon wheel's panels while it is open.
wheel_radial_panels = 1
";

/// Writes [`LAYOUT`] as `root\controls.ini` when no `controls.ini` is where
/// the engine looks for one (the Velox folder, the title's data folder,
/// `bin`). True if it wrote the file.
pub fn write_if_missing(root: &Path) -> io::Result<bool> {
    let existing = [
        root.join("controls.ini"),
        root.join("data").join("7952987A").join("controls.ini"),
        root.join("bin").join("controls.ini"),
    ];
    if existing.iter().any(|p| p.exists()) {
        return Ok(false);
    }
    fs::write(root.join("controls.ini"), LAYOUT.replace('\n', "\r\n"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("velox-controls-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The `name = value` lines, as the engine reads them (`;` starts a comment).
    fn entries() -> Vec<(String, String)> {
        LAYOUT
            .lines()
            .map(|l| l.split([';', '#']).next().unwrap_or("").trim())
            .filter(|l| !l.is_empty())
            .map(|l| {
                let (k, v) = l.split_once('=').expect(l);
                (k.trim().to_owned(), v.trim().to_owned())
            })
            .collect()
    }

    #[test]
    fn a_new_folder_gets_the_layout_and_an_old_one_keeps_its_own() {
        let dir = folder("new");
        assert!(write_if_missing(&dir).unwrap());
        let text = fs::read_to_string(dir.join("controls.ini")).unwrap();
        assert_eq!(text.replace("\r\n", "\n"), LAYOUT);
        // Written once: a rebind saved by the engine stays.
        fs::write(dir.join("controls.ini"), "profile = classic\r\n").unwrap();
        assert!(!write_if_missing(&dir).unwrap());
        assert_eq!(
            fs::read_to_string(dir.join("controls.ini")).unwrap(),
            "profile = classic\r\n"
        );
        let _ = fs::remove_dir_all(&dir);

        let dir = folder("data");
        fs::create_dir_all(dir.join("data").join("7952987A")).unwrap();
        fs::write(dir.join("data").join("7952987A").join("controls.ini"), "").unwrap();
        assert!(!write_if_missing(&dir).unwrap());
        assert!(!dir.join("controls.ini").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_layout_is_custom_and_binds_each_key_once() {
        let entries = entries();
        let get = |k: &str| {
            entries
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("profile"), Some("custom"));
        assert_eq!(get("sprint"), Some("SHIFT"));
        assert_eq!(get("jump"), Some("SPACE, X"));
        // Each name once.
        let mut names: Vec<_> = entries.iter().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        let all = names.len();
        names.dedup();
        assert_eq!(names.len(), all);
        // A key presses one button on foot: Space is also the handbrake,
        // which only acts at the wheel.
        let on_foot = [
            "move_up",
            "move_down",
            "move_left",
            "move_right",
            "sprint",
            "confirm",
            "jump",
            "reload",
            "cancel",
            "enter_vehicle",
            "interact",
            "weapon_wheel",
            "cover",
            "crouch",
            "look_behind",
            "focus",
            "menu",
            "view",
            "dpad_up",
            "dpad_down",
            "dpad_left",
            "dpad_right",
            "right_stick_mouse",
            "right_stick_up",
            "right_stick_down",
            "right_stick_left",
            "right_stick_right",
        ];
        let mut keys: Vec<String> = on_foot
            .iter()
            .flat_map(|n| {
                get(n)
                    .unwrap_or_else(|| panic!("{n}"))
                    .split(',')
                    .map(|k| k.trim().to_owned())
            })
            .collect();
        keys.sort_unstable();
        let all = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), all, "a key bound twice on foot");
    }
}
