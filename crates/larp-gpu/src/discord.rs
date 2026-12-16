//! Fervor on Discord: while the game runs, the player's Discord profile shows
//! "Playing Fervor" with Fervor's logo, the console the title runs as, the
//! frame rate and the time played (Discord's Rich Presence). It goes through
//! the Discord app's own local pipe (`\\.\pipe\discord-ipc-N`) and nowhere
//! else; with Discord closed nothing happens, and a Discord opened later is
//! found within half a minute. `LARP_DISCORD=0` turns it off and
//! `LARP_DISCORD_APP` names another Discord application. A preload run
//! (`LARP_PRELOAD=1`, the launcher's Prepare shaders) shows nothing: no one
//! plays in it.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::sync::Once;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Fervor's application on Discord: its name is what the profile shows.
const APP_ID: &str = "1581672237013139551";
/// The logo (`packaging/discord/fervor.png`), at the commit that added it.
const LOGO: &str =
    "https://raw.githubusercontent.com/fervor-dev/fervor/98b478612b4794d58f1f9f79808323b16df7c3d7/packaging/discord/fervor.png";
/// How often the profile is brought up to date (Discord takes at most five
/// updates in twenty seconds).
const EVERY: Duration = Duration::from_secs(20);
/// How long to wait for Discord to open, or to come back.
const RETRY: Duration = Duration::from_secs(30);

/// The title's frame rates since the profile was last brought up to date:
/// their sum and how many seconds.
static RATES: Mutex<(f64, u32)> = Mutex::new((0.0, 0));

/// Once a second, from the frame line: the second's frame rate.
pub(crate) fn second(fps: f64) {
    if fps.is_finite() && fps > 0.0 {
        let mut r = RATES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        r.0 += fps;
        r.1 += 1;
    }
}

/// On unless `LARP_DISCORD` says off, or in a preload run.
fn on() -> bool {
    larp_core::switch::asked("LARP_DISCORD").unwrap_or(true) && !crate::pipeline::preload_run()
}

fn app_id() -> Option<String> {
    let id = std::env::var("LARP_DISCORD_APP").ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| APP_ID.to_owned());
    let id = id.trim().to_owned();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Called from periodic host maintenance: starts the worker once.
pub(crate) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        if !on() {
            return;
        }
        let Some(app) = app_id() else {
            tracing::info!("Discord: no application id, the profile is left alone (LARP_DISCORD_APP)");
            return;
        };
        if let Err(error) = std::thread::Builder::new().name("larp-discord".into()).spawn(move || run(&app)) {
            tracing::warn!(%error, "could not start the Discord worker");
        }
    });
}

/// The worker: finds Discord, keeps the profile up to date, and finds it
/// again if it closes.
fn run(app: &str) {
    let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut said = false;
    let mut nonce = 0u64;
    loop {
        let Some(mut pipe) = connect() else {
            std::thread::sleep(RETRY);
            continue;
        };
        match handshake(&mut pipe, app) {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!("Discord: the application id {app} was refused; the profile is left alone");
                return;
            }
            Err(_) => {
                std::thread::sleep(RETRY);
                continue;
            }
        }
        if !said {
            tracing::info!("Discord: the profile shows Fervor (LARP_DISCORD=0 for none)");
            said = true;
        }
        loop {
            nonce += 1;
            let body = activity(started, nonce, &state());
            if send(&mut pipe, 1, &body).and_then(|()| receive(&mut pipe)).is_err() {
                break;
            }
            std::thread::sleep(EVERY);
        }
        std::thread::sleep(RETRY);
    }
}

fn connect() -> Option<std::fs::File> {
    (0..10).find_map(|i| std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok())
}

/// Whether Discord took the application (false: it closed the pipe on it).
fn handshake(pipe: &mut std::fs::File, app: &str) -> std::io::Result<bool> {
    send(pipe, 0, &format!(r#"{{"v":1,"client_id":"{}"}}"#, escape(app)))?;
    let (op, _) = receive(pipe)?;
    Ok(op == 1)
}

/// One frame: its opcode and length (little endian), then the JSON.
fn frame(op: u32, body: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    out
}

fn send(pipe: &mut std::fs::File, op: u32, body: &str) -> std::io::Result<()> {
    pipe.write_all(&frame(op, body))
}

fn receive(pipe: &mut std::fs::File) -> std::io::Result<(u32, Vec<u8>)> {
    let mut head = [0u8; 8];
    pipe.read_exact(&mut head)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("a frame too long"));
    }
    let mut body = vec![0u8; len];
    pipe.read_exact(&mut body)?;
    Ok((op, body))
}

/// The line under the console: the frame rate since the last update (with
/// frame generation, the rate shown), or that the game is starting.
fn state() -> String {
    let (sum, n) = {
        let mut r = RATES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *r)
    };
    let each = crate::overlay::perf::generation().0;
    state_of(if n > 0 { sum / f64::from(n) } else { 0.0 }, each)
}

fn state_of(fps: f64, each: u32) -> String {
    if fps < 1.0 {
        "Starting up".to_owned()
    } else if each > 1 {
        format!("{:.0} fps with frame generation", fps * f64::from(each))
    } else {
        format!("{fps:.0} fps")
    }
}

/// What the profile shows under Fervor's name, as Discord's `SET_ACTIVITY`.
fn activity(started: u64, nonce: u64, state: &str) -> String {
    let details = format!("Running as {}", crate::console::current().name());
    let version = option_env!("RELEASE_TAG")
        .and_then(|t| t.strip_prefix("fervor-"))
        .filter(|v| !v.is_empty())
        .map_or_else(|| "Fervor".to_owned(), |v| format!("Fervor {v}"));
    format!(
        concat!(
            r#"{{"cmd":"SET_ACTIVITY","nonce":"fervor-{}","args":{{"pid":{},"activity":{{"#,
            r#""type":0,"details":"{}","state":"{}","timestamps":{{"start":{}}},"#,
            r#""assets":{{"large_image":"{}","large_text":"{}"}}}}}}}}"#
        ),
        nonce,
        std::process::id(),
        escape(&details),
        escape(state),
        started,
        escape(LOGO),
        escape(&version),
    )
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_its_opcode_and_length_then_the_json() {
        let f = frame(1, "{}");
        assert_eq!(f, [1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']);
    }

    #[test]
    fn the_activity_is_json_with_the_logo_and_the_start() {
        let a = activity(1_700_000_000, 3, "54 fps \"x\"");
        assert!(a.starts_with(r#"{"cmd":"SET_ACTIVITY","nonce":"fervor-3","args":{"pid":"#), "{a}");
        assert!(a.contains(r#""state":"54 fps \"x\"""#), "{a}");
        assert!(a.contains(r#""timestamps":{"start":1700000000}"#), "{a}");
        assert!(a.contains(LOGO), "{a}");
        assert!(a.ends_with("}}}}"), "{a}");
        // Balanced braces, outside strings.
        let (mut depth, mut in_str, mut esc) = (0i32, false, false);
        for c in a.chars() {
            match (in_str, esc, c) {
                (true, true, _) => esc = false,
                (true, false, '\\') => esc = true,
                (true, false, '"') | (false, _, '"') => in_str = !in_str,
                (false, _, '{') => depth += 1,
                (false, _, '}') => depth -= 1,
                _ => {}
            }
            assert!(depth >= 0, "{a}");
        }
        assert_eq!((depth, in_str), (0, false), "{a}");
    }

    #[test]
    fn the_state_says_the_rate_shown() {
        assert_eq!(state_of(0.0, 0), "Starting up");
        assert_eq!(state_of(31.4, 0), "31 fps");
        assert_eq!(state_of(27.0, 2), "54 fps with frame generation");
    }

    #[test]
    fn fervor_s_application_is_a_discord_id() {
        assert!(APP_ID.len() >= 17 && APP_ID.bytes().all(|b| b.is_ascii_digit()));
    }

    #[test]
    fn escape_keeps_json_strings_whole() {
        assert_eq!(escape("a\"b\\c\n"), "a\\\"b\\\\c\\u000a");
    }
}
