//! The performance panel, in a corner of the output. F9 (`larp_hle`'s gameinput) goes through its
//! sizes: small (one line: the rate, the frame time and the 1 % low), the Fervor card (the rates
//! and lows of the last minute with a graph of the last frames, the card's name, load and memory by
//! pool, the processor's name and each core's load, the game's processor share and memory, the
//! upscaler and frame generation) and off; both are painted by [`super::painted`]. Shown from the
//! start with `LARP_PERF_OVERLAY` (`mini`, or `1` or `medium`). The settings menu, in the middle,
//! shows beside it.
//!
//! Hidden, a present reads one atomic here (and, at most every 50 ms, F9: [`poll_key`]). Shown, each
//! of the title's frames at the host's present notes its time ([`frame`]); the panel is painted on a
//! thread of its own from that record, from counts kept elsewhere (atomics, the frame line's
//! per-second figures: [`second`]) and from the system's queries. No lock of the submission path is
//! taken.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;

/// The panel's size: off, small or medium.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Off = 0,
    Small = 1,
    Medium = 2,
}

impl Size {
    pub fn of(n: u32) -> Size {
        match n % 3 {
            1 => Size::Small,
            2 => Size::Medium,
            _ => Size::Off,
        }
    }
}

/// Presses of F9 so far (the size is this modulo 3, [`Size::of`]), with the environment's start
/// size; [`UNREAD`] until the environment was read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
const UNREAD: u32 = u32::MAX;

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let start = match std::env::var("LARP_PERF_OVERLAY").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => Size::Off,
        "mini" | "small" => Size::Small,
        _ => Size::Medium,
    };
    let _ = TOGGLES.compare_exchange(UNREAD, start as u32, Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// The panel's size now.
pub fn size() -> Size {
    Size::of(toggles())
}

/// Whether F9 is held, as last seen.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// F9 seen held or not (by the title's input or by [`poll_key`]): a press shows the next size.
pub fn key(held: bool) {
    if HELD.swap(held, Ordering::AcqRel) != held && held {
        toggle();
    }
}

/// F9 read while the game's window has the focus, at most every [`POLL_EVERY_MS`]: the title does not
/// poll its input at every moment (at the start, while it loads), and a press then was lost. (A
/// press is held for longer than that, and the queries are system calls: not made at each present.)
fn poll_key() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1;
    let last = LAST.load(Ordering::Relaxed);
    if last != 0 && now - last < POLL_EVERY_MS {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    // SAFETY: plain queries of the foreground window and the key's state.
    let ours = unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid() && GetWindowThreadProcessId(window, Some(&mut pid)) != 0 && pid == std::process::id()
    };
    if ours {
        // SAFETY: as above.
        key(unsafe { GetAsyncKeyState(0x78) } as u16 & 0x8000 != 0);
    }
}

/// The time between two readings of F9 by [`poll_key`].
const POLL_EVERY_MS: u64 = 50;

/// The next size: small, medium, off, and small again.
pub fn toggle() {
    toggles();
    // (`painted::sized` takes the record's lock: a panel being painted as it is hidden is not
    // shown after.)
    let now = Size::of(TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1));
    if now == Size::Off {
        super::hide_corner();
    }
    super::painted::sized(now);
}

/// Shows the panel at `size` from now on (the settings menu): as F9 would after enough presses.
pub fn set_size(size: Size) {
    let t = toggles();
    let ahead = (size as u32 + 3 - t % 3) % 3;
    if ahead == 0 {
        return;
    }
    TOGGLES.store(t + ahead, Ordering::Release);
    if size == Size::Off {
        super::hide_corner();
    }
    super::painted::sized(size);
}

/// Frame generation now: frames shown for each of the title's (0: off), its name, and whether it
/// is AMD's (one added to each).
pub(crate) fn generation() -> (u32, &'static str, bool) {
    if crate::slfg::live() {
        let n = crate::slfg::shown_per_frame();
        return if n > 1 { (n, "DLSS", false) } else { (0, "", false) };
    }
    match crate::dlssfg::running() {
        Some(g) => (
            crate::dlssfg::generated_each() + 1,
            g.name(),
            matches!(g, crate::dlssfg::Generator::Fsr | crate::dlssfg::Generator::Ditto),
        ),
        None => (0, "", false),
    }
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// Additional swap chain presents made by a frame generator (such as
/// Streamline DLSS-G) on top of the title's own present.
pub(crate) fn presented_more(count: u64) {
    add_generated(&PRESENTS, count);
}

fn add_generated(counter: &AtomicU64, count: u64) {
    if count > 0 {
        counter.fetch_add(count, Ordering::Relaxed);
    }
}

/// The presents counted so far.
#[cfg(test)]
pub(crate) fn presents() -> u64 {
    PRESENTS.load(Ordering::Relaxed)
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent (NaN too while it is not
/// known), the megabytes of title memory a frame copied, and the draws a
/// frame made.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);
static DRAWS: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: Option<f64>, copied_mb: f64, draws: f64) {
    BUSY.store(
        (busy_percent.unwrap_or(f64::NAN) as f32).to_bits(),
        Ordering::Relaxed,
    );
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
    DRAWS.store((draws as f32).to_bits(), Ordering::Relaxed);
}

/// [`second`]'s figures as last given: the card's busy share in percent, the megabytes a frame
/// copied and the draws a frame made (each `None` before the first, the share also while it is
/// not known).
pub(super) fn last_second() -> [Option<f32>; 3] {
    [&BUSY, &COPIED, &DRAWS].map(|v| Some(f32::from_bits(v.load(Ordering::Relaxed))).filter(|f| !f.is_nan()))
}

/// Frame times (ms) for the 1% low, 0.1% low, and longest frame. Both F9
/// panels use the mean duration of the slowest fraction of title frames.
pub(super) fn frame_lows(times: impl ExactSizeIterator<Item = f32>) -> Option<[f32; 3]> {
    let count = times.len();
    if count < 100 {
        return None;
    }
    let mut samples: Vec<_> = times.collect();
    let one = count.div_ceil(100);
    let tenth = count.div_ceil(1000);
    let descending = |a: &f32, b: &f32| b.total_cmp(a);
    samples.select_nth_unstable_by(one - 1, descending);
    let tail = &mut samples[..one];
    tail.sort_unstable_by(descending);
    Some([tail.iter().sum::<f32>() / one as f32, tail[..tenth].iter().sum::<f32>() / tenth as f32, tail[0]])
}

#[cfg(test)]
#[test]
fn frame_lows_match_the_sorted_tail_across_cutoffs_and_ties() {
    for n in [0usize, 99, 100, 101, 200, 999, 1000, 1001, 3600] {
        let mut times: Vec<_> = (0..n).map(|i| (i * 37 % 53 + 5) as f32).collect();
        let got = frame_lows(times.iter().copied());
        if n < 100 {
            assert_eq!(got, None);
            continue;
        }
        times.sort_by(|a, b| b.total_cmp(a));
        let mean = |k: usize| times[..k].iter().sum::<f32>() / k as f32;
        assert_eq!(got, Some([mean(n.div_ceil(100)), mean(n.div_ceil(1000)), times[0]]));
    }
}

/// The swap chain's presents counted so far: the layer's own count, or the one AMD's frame
/// generation proxy keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PresentCount {
    Layer(u64),
    Proxy(u32),
}

impl PresentCount {
    pub(super) fn sample(proxy_chain: Option<&IDXGISwapChain3>) -> Self {
        // FidelityFX forwards this to the underlying DXGI swap chain,
        // whose count includes the proxy's internally paced presents.
        if let Some(chain) = proxy_chain {
            // SAFETY: the presenter holds the live swap chain.
            if let Ok(count) = unsafe { chain.GetLastPresentCount() } {
                return Self::Proxy(count);
            }
        }
        Self::Layer(PRESENTS.load(Ordering::Relaxed))
    }

    pub(super) fn since(self, previous: Self) -> Option<u64> {
        match (self, previous) {
            (Self::Layer(now), Self::Layer(before)) => now.checked_sub(before),
            (Self::Proxy(now), Self::Proxy(before)) => {
                let delta = now.wrapping_sub(before);
                // Accept a counter wrap, and discard samples across a reset.
                (delta <= i32::MAX as u32).then_some(u64::from(delta))
            }
            _ => None,
        }
    }
}

/// One of the title's frames reached the host's present (on either path).
pub(crate) fn frame(proxy_chain: Option<&IDXGISwapChain3>) {
    poll_key();
    if size() == Size::Off {
        return;
    }
    // (Both sizes are painted: their record is `painted`'s.)
    super::painted::frame(PresentCount::sample(proxy_chain));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_memory_reports_sane_totals() {
        let mem = crate::host::physical_memory()
            .expect("GlobalMemoryStatusEx should report physical memory");
        assert!(mem.total_bytes > 0);
        assert!(mem.available_bytes <= mem.total_bytes);
    }

    #[test]
    fn present_count_handles_wrap_and_source_switch() {
        assert_eq!(PresentCount::Layer(10).since(PresentCount::Layer(4)), Some(6));
        assert_eq!(PresentCount::Layer(4).since(PresentCount::Layer(10)), None);
        assert_eq!(PresentCount::Proxy(2).since(PresentCount::Proxy(u32::MAX - 1)), Some(4));
        assert_eq!(PresentCount::Proxy(5).since(PresentCount::Proxy(10)), None);
        assert_eq!(PresentCount::Proxy(5).since(PresentCount::Layer(5)), None);
        assert_eq!(PresentCount::Layer(5).since(PresentCount::Proxy(5)), None);
    }

    #[test]
    fn presented_more_tracks_generated_swapchain_presents() {
        let counter = AtomicU64::new(1);
        add_generated(&counter, 0);
        assert_eq!(counter.load(Ordering::Relaxed), 1);
        add_generated(&counter, 2);
        assert_eq!(counter.load(Ordering::Relaxed), 1 + 2);
    }
}
