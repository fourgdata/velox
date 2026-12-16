//! The performance panels, painted: the frame thread only records frame times ([`frame`]); a
//! thread of its own paints the small panel twice a second, and the Fervor card ([`card`]) four
//! times, (GDI, Windows' own fonts) into a picture the overlay blends over the output. The small
//! panel's drawing is ported from the author's own panels for VIctory and Darner (`painted/*`).

mod canvas;
mod card;
mod machine;
mod paint;
mod small;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use paint::Snapshot;

/// How often the small panel is painted anew, and the card.
const EVERY: Duration = Duration::from_millis(500);
const CARD_EVERY: Duration = Duration::from_millis(250);
/// What the 1 % low is of.
const MINUTE_MS: f64 = 60_000.0;
/// After the panel opens, frames are not counted for this long (the first frames after a load or
/// a switch are not the game's usual ones).
const WARM_MS: f64 = 2000.0;
/// The shortest while a rate is figured over.
const MIN_RATE_MS: f64 = 100.0;

/// The output's size the panel was last asked for, as `width << 32 | height` (0: not yet).
static OUTPUT: AtomicU64 = AtomicU64::new(0);

/// The frames recorded while the panel shows.
struct Recorder {
    start: Instant,
    /// The last minute's counted frames: when each ended (ms since `start`) and its time.
    minute: VecDeque<(f64, f32)>,
    /// The presents' count and the time at the last paint, and the title's frames since.
    counts: (super::perf::PresentCount, f64, u32),
    last_paint: f64,
    /// When the last frame was noted.
    last_frame: Option<Instant>,
    to_paint: Sender<Snapshot>,
}

static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);

/// One of the title's frames reached the host's present, while a panel shows.
pub(super) fn frame(presents: super::perf::PresentCount) {
    let mut held = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
    // The size is read again under the lock that hiding the panel takes: a present that read it
    // before F9 turned the panel off must not make a record (and a thread) anew.
    let size = super::perf::size();
    if size == super::perf::Size::Off {
        return;
    }
    let r = held.get_or_insert_with(|| Recorder {
        start: Instant::now(),
        minute: VecDeque::new(),
        counts: (presents, 0.0, 0),
        last_paint: -1e9,
        last_frame: None,
        to_paint: painter(),
    });
    let at = Instant::now();
    let now = at.duration_since(r.start).as_secs_f64() * 1000.0;
    // (The time since the last frame: none at the first.)
    let ms = r
        .last_frame
        .replace(at)
        .map_or(0.0, |last| at.duration_since(last).as_secs_f32() * 1000.0);
    r.counts.2 += 1;
    if ms > 0.0 && now >= WARM_MS {
        r.minute.push_back((now, ms));
        while r.minute.front().is_some_and(|f| now - f.0 > MINUTE_MS) {
            r.minute.pop_front();
        }
    }
    let every = if size == super::perf::Size::Medium { CARD_EVERY } else { EVERY };
    // (Not at the first frames: a rate over a few milliseconds is not one.)
    if now - r.last_paint < every.as_secs_f64() * 1000.0 || now - r.counts.1 < MIN_RATE_MS {
        return;
    }
    r.last_paint = now;
    let mut snapshot = r.snapshot(now, presents);
    if size == super::perf::Size::Medium {
        snapshot.card = true;
        snapshot.frames = r.minute.iter().map(|f| f.1).collect();
    }
    let _ = r.to_paint.send(snapshot);
}

/// F9 or the menu changed the panel's size to `size`: the record goes with the panels, and is
/// painted at the next frame for the new size.
pub(super) fn sized(size: super::perf::Size) {
    // Under the record's lock, with the painting thread's showing the picture: what it paints for
    // the size left is not shown after this.
    let mut held = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
    if size == super::perf::Size::Off {
        *held = None;
        super::hide_corner();
    } else if let Some(r) = held.as_mut() {
        r.last_paint = -1e9;
    }
}

impl Recorder {
    fn snapshot(&mut self, now: f64, presents: super::perf::PresentCount) -> Snapshot {
        // Rates over the last paint's while.
        let (presents0, at0, frames) = self.counts;
        let secs = ((now - at0) / 1000.0).max(0.001);
        let title = f64::from(frames) / secs;
        let screen = presents.since(presents0).map(|count| count as f64 / secs);
        self.counts = (presents, now, 0);
        let lows = super::perf::frame_lows(self.minute.iter().map(|f| f.1));
        let (times, _, amd) = super::perf::generation();
        let (_, height) = output();
        Snapshot {
            fps: title,
            frame_ms: if title > 0.0 { 1000.0 / title } else { 0.0 },
            low1_fps: lows.map_or(0.0, |[ms, _, _]| 1000.0 / f64::from(ms)),
            generation: (times, amd),
            // `PRESENTS` tracks NGX and Streamline; AMD's proxy uses DXGI's `GetLastPresentCount()`.
            screen_fps: if times > 1 { screen.unwrap_or(title) } else { title },
            counted: lows.is_some(),

            height,
            card: false,
            frames: Vec::new(),
        }
    }
}

fn output() -> (u32, u32) {
    match OUTPUT.load(Ordering::Relaxed) {
        0 => (1920, 1080),
        v => ((v >> 32) as u32, v as u32),
    }
}

/// A painted picture: its size and straight-alpha pixels.
type Strip = Arc<(u32, u32, Vec<[u8; 4]>)>;

/// Starts the painting thread; it ends when the recorder (the sender) goes.
fn painter() -> Sender<Snapshot> {
    let (to, from) = std::sync::mpsc::channel::<Snapshot>();
    let _ = std::thread::Builder::new()
        .name("larp-perf-panel".into())
        .spawn(move || paint_loop(from));
    to
}

fn paint_loop(from: Receiver<Snapshot>) {
    // The PC's readings, against the last ones (the card's).
    let mut pc: Option<machine::Sampler> = None;
    while let Ok(mut s) = from.recv() {
        // Only the newest.
        while let Ok(newer) = from.try_recv() {
            s = newer;
        }
        if RECORDER.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            continue;
        }
        let (canvas, size) = if s.card {
            let read = pc.get_or_insert_with(machine::Sampler::new).read();
            (card::paint(&card::Figures::gather(&s, read)), super::perf::Size::Medium)
        } else {
            let mut canvas = small::paint(&s, s.height);
            shade(&mut canvas.px, canvas.w, |_| 0.9 * super::panels::opacity());
            (canvas, super::perf::Size::Small)
        };
        let strip = Arc::new((canvas.w, canvas.h, straight(&canvas.px)));
        // Under the record's lock, which a change of size takes: a picture made as the panel is
        // hidden, or for the size left, is not shown after.
        let held = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_some() && super::perf::size() == size {
            super::show_painted_in_corner(shows(strip));
        }
    }
}

/// The background's colour gradient under a premultiplied picture `w` wide, `strength(row)` (0 to
/// 1) at each row.
fn shade(px: &mut [u8], w: u32, strength: impl Fn(usize) -> f32) {
    // The colour chosen in the menu, at the picture's corners (top left, top right, bottom left,
    // bottom right).
    let colour = super::panels::background();
    let rows = px.len() / (w as usize * 4).max(1);
    for (y, row) in px.chunks_exact_mut((w * 4) as usize).enumerate() {
        let s = strength(y).clamp(0.0, 1.0);
        if s <= 0.0 {
            continue;
        }
        let fy = y as f32 / rows.max(2).saturating_sub(1) as f32;
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let fx = x as f32 / w.max(2).saturating_sub(1) as f32;
            let a = f32::from(p[3]) / 255.0;
            let under = s * (1.0 - a);
            for i in 0..3 {
                let top = colour[0][i] + (colour[1][i] - colour[0][i]) * fx;
                let bottom = colour[2][i] + (colour[3][i] - colour[2][i]) * fx;
                let at = top + (bottom - top) * fy;
                p[i] = (f32::from(p[i]) + under * at).round().min(255.0) as u8;
            }
            p[3] = ((a + under) * 255.0).round() as u8;
        }
    }
}

/// Premultiplied RGBA bytes as straight-alpha pixels.
fn straight(px: &[u8]) -> Vec<[u8; 4]> {
    px.chunks_exact(4)
        .map(|p| {
            let a = p[3];
            if a == 0 {
                [0, 0, 0, 0]
            } else {
                let un =
                    |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
                [un(p[0]), un(p[1]), un(p[2]), a]
            }
        })
        .collect()
}

/// A painter for the overlay giving `strip`, if it was painted for that output.
fn shows(strip: Strip) -> super::Painter {
    let painted_for = output();
    Arc::new(move |w, h| {
        OUTPUT.store((u64::from(w) << 32) | u64::from(h), Ordering::Relaxed);
        // (Whether it fits is the overlay's to say, once squeezed as the picture is.)
        ((w, h) == painted_for && strip.1 > 0).then(|| (strip.0, strip.1, strip.2.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recorder with `frames` counted frames in its last minute, as 10 ms ones.
    fn recorder_with(frames: usize) -> Recorder {
        let (to_paint, _) = std::sync::mpsc::channel();
        Recorder {
            start: Instant::now(),
            minute: (0..frames).map(|i| (i as f64, 10.0)).collect(),
            counts: (super::super::perf::PresentCount::Layer(0), 0.0, 0),
            last_paint: -1e9,
            last_frame: None,
            to_paint,
        }
    }

    /// The 1 % low is shown from 100 frames and includes the whole slow tail.
    #[test]
    fn low_needs_enough_frames() {
        let zero = super::super::perf::PresentCount::Layer(0);
        assert!(!recorder_with(0).snapshot(1000.0, zero).counted);
        assert!(!recorder_with(1).snapshot(1000.0, zero).counted);
        assert!(!recorder_with(99).snapshot(1000.0, zero).counted);
        assert!(recorder_with(100).snapshot(1000.0, zero).counted);
        let mut r = recorder_with(200);
        r.minute[0].1 = 90.0;
        assert_eq!(r.snapshot(2000.0, zero).low1_fps, 20.0);
    }

    /// The panel over a grey picture, at several screens' sizes, written where
    /// `LARP_PANEL_PICTURES` says (nothing is written without it).
    #[test]
    fn pictures() {
        let Some(dir) = std::env::var_os("LARP_PANEL_PICTURES") else {
            return;
        };
        for (w, h) in [
            (1280u32, 720u32),
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
            (2560, 1600),
        ] {
            let s = Snapshot {
                fps: 60.0,
                frame_ms: 16.7,
                low1_fps: 56.0,
                generation: (2, false),
                screen_fps: 120.0,
                counted: true,
                height: h,
                card: false,
                frames: Vec::new(),
            };
            let mut canvas = small::paint(&s, h);
            shade(&mut canvas.px, canvas.w, |_| {
                0.9 * super::super::panels::opacity()
            });
            write_over_grey(&dir, &format!("small-{w}x{h}"), &canvas, (w, h));
            let card = card::paint(&fake_card(h));
            write_over_grey(&dir, &format!("card-{w}x{h}"), &card, (w, h));
            // The card alone, with its alpha (a PAM picture), to lay over a screenshot.
            if (w, h) == (1920, 1080) {
                let mut out = format!(
                    "P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
                    card.w, card.h
                )
                .into_bytes();
                out.extend(straight(&card.px).iter().flatten());
                std::fs::write(std::path::Path::new(&dir).join("card-1080p.pam"), out).expect("written");
            }
        }
    }

    /// The card's figures as a run might give them: about 41 fps with a hitch, DLSS with frame
    /// generation, a 28-thread processor and an 8 GB card.
    fn fake_card(height: u32) -> card::Figures {
        use crate::hostmem::Pool;
        let frames: Vec<f32> = (0..2400)
            .map(|i| {
                let wave = 24.4 + 2.2 * ((i as f32) * 0.21).sin() + 1.3 * ((i as f32) * 0.047).cos();
                if i % 397 == 0 { 58.0 } else if i % 151 == 0 { 36.0 } else { wave }
            })
            .collect();
        let cores = (0..28)
            .map(|i| match i {
                0..=3 => 0.92 - 0.05 * i as f32,
                4..=15 => 0.35 + 0.25 * ((i as f32) * 1.7).sin().abs(),
                _ => 0.12 + 0.2 * ((i as f32) * 0.9).cos().abs(),
            })
            .collect();
        const GB: u64 = 1 << 30;
        let machine = machine::Machine {
            cpu: Some("Intel Core i7-14700HX".into()),
            cores,
            game_cpu: Some(31.0),
            game_ram: 9 * GB + GB / 3,
            ram: Some((21 * GB + GB / 2, 32 * GB - GB / 4)),
            gpu: Some("GeForce RTX 5070 Laptop GPU".into()),
            vram: Some((7 * GB + GB / 2, 6 * GB + GB * 7 / 10)),
            pools: vec![
                (Pool::Streamed, 2 * GB + GB / 5),
                (Pool::Textures, GB + GB * 3 / 5),
                (Pool::Copies, GB - GB / 6),
                (Pool::RayTracing, GB / 3),
                (Pool::Geometry, GB / 5),
                (Pool::FrameGen, GB / 8),
            ],
            heaps_free: GB / 4,
        };
        let s = Snapshot {
            fps: 41.0,
            frame_ms: 24.4,
            low1_fps: 30.0,
            generation: (2, false),
            screen_fps: 82.0,
            counted: true,
            height,
            card: true,
            frames,
        };
        let mut f = card::Figures::gather(&s, machine);
        f.upscaler = Some("DLSS");
        f.version = "0.1.0";
        f.busy = Some(97.0);
        f.copied = Some(38.0);
        f.draws = Some(4120.0);
        f.compiling = Some((2, 41));
        f
    }

    /// `canvas` (premultiplied) over a grey picture `w` x `h` where the panels sit, written as
    /// `name`.ppm in `dir`.
    fn write_over_grey(dir: &std::ffi::OsStr, name: &str, canvas: &canvas::Canvas, (w, h): (u32, u32)) {
        let shown = straight(&canvas.px);
        let mut px = vec![[70u8, 80, 90]; (w * h) as usize];
        let (x0, y0) = super::super::panels::place((canvas.w, canvas.h), (w, h), (14 * h).div_ceil(941));
        for y in 0..canvas.h.min(h.saturating_sub(y0)) {
            for x in 0..canvas.w.min(w.saturating_sub(x0)) {
                let [r, g, b, a] = shown[(y * canvas.w + x) as usize];
                let d = &mut px[((y0 + y) * w + x0 + x) as usize];
                let mix = |o: u8, c: u8| {
                    ((u32::from(c) * u32::from(a) + u32::from(o) * (255 - u32::from(a))) / 255) as u8
                };
                *d = [mix(d[0], r), mix(d[1], g), mix(d[2], b)];
            }
        }
        let mut out = format!("P6 {w} {h} 255\n").into_bytes();
        out.extend(px.iter().flatten());
        std::fs::write(std::path::Path::new(dir).join(format!("{name}.ppm")), out).expect("written");
    }
}
