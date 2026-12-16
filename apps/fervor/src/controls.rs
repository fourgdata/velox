//! Fervor's mouse and keyboard layout: written as `controls.ini` in the Fervor
//! folder before the first start, so a new install plays with it. A folder
//! that already has a `controls.ini` keeps its own; F10 -> Controls can
//! switch to the engine's Classic PC or Modern PC layouts at any time.

use std::fs;
use std::io;
use std::path::Path;

/// The layout: the engine's Classic PC one (Shift runs and is the nitro at the
/// wheel, Space jumps, R reloads, Ctrl crouches, F and E enter vehicles and
/// interact), which it fills in from `profile = classic` at the next start.
pub const LAYOUT: &str = "\
; Fervor mouse & keyboard controls (editable live in F10 -> Controls).
; Classic PC layout: Shift runs (nitro at the wheel), Space jumps, R reloads, Ctrl crouches,
; F / E enter vehicles and interact.
; The game fills in every key of the layout on its next start.
profile = classic
keyboard_driving = 1
";

/// The layout the Velox 0.6.0 launcher wrote. Its keys pressed the wrong pad
/// buttons for the game's own scheme (Shift jumped, Ctrl ran);
/// [`write_if_missing`] replaces it where it is still as written.
const LAYOUT_0_6_0: &str = "\
; Fervor's mouse & keyboard layout (editable live in F10 -> Controls).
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
/// the engine looks for one (the Fervor folder, the title's data folder,
/// `bin`), or where the Fervor folder's is [`LAYOUT_0_6_0`] unchanged. True
/// if it wrote the file.
pub fn write_if_missing(root: &Path) -> io::Result<bool> {
    let own = root.join("controls.ini");
    let written_by_0_6_0 =
        fs::read_to_string(&own).is_ok_and(|text| text.replace("\r\n", "\n") == LAYOUT_0_6_0);
    let existing = [
        own.clone(),
        root.join("data").join("7952987A").join("controls.ini"),
        root.join("bin").join("controls.ini"),
    ];
    if !written_by_0_6_0 && existing.iter().any(|p| p.exists()) {
        return Ok(false);
    }
    fs::write(own, LAYOUT.replace('\n', "\r\n"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fervor-controls-{name}-{}", std::process::id()));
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
    fn the_0_6_0_layout_is_replaced_unless_it_was_edited() {
        let dir = folder("old");
        let file = dir.join("controls.ini");
        fs::write(&file, LAYOUT_0_6_0.replace('\n', "\r\n")).unwrap();
        assert!(write_if_missing(&dir).unwrap());
        assert_eq!(
            fs::read_to_string(&file).unwrap().replace("\r\n", "\n"),
            LAYOUT
        );
        // Edited in F10 since: the player's own.
        let edited = LAYOUT_0_6_0.replace("headlights = H", "headlights = L");
        fs::write(&file, &edited).unwrap();
        assert!(!write_if_missing(&dir).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_layout_is_classic_with_no_binding_of_its_own() {
        let entries = entries();
        let names: Vec<_> = entries.iter().map(|(n, _)| n.as_str()).collect();
        // The engine fills in the whole Classic PC preset only when the
        // file names no binding.
        assert_eq!(names, ["profile", "keyboard_driving"]);
        assert_eq!(entries[0].1, "classic");
    }
}
