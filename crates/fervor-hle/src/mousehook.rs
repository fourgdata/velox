//! Direct 1:1 mouse camera (`FERVOR_MOUSE_CAMERA=direct`, default on when MnK is
//! active), for build 1.0.2.1 (RVAs from the preferred base `0x140000000`). Set
//! `FERVOR_MOUSE_CAMERA=stick` (or `0`/`off`) to restore emulated right-stick
//! camera control (`gameinput::mouse`).
//!
//! Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0,
//! TrustNo1, git.gtahub.st/trustno1/Darner): the look hook and the radial
//! wheel check.
//!
//! Hooks `look_pull` (`0x140e4e3d0`), the one consumer that fills the
//! `LookInputBlock` `(dHeading, dPitch)` radian deltas for both of the
//! title's look cameras. When it returns, the raw mouse motion since the last
//! call, times the sensitivity and the title's own zoom scale (`[block +
//! 0x30]`, `[block + 0x34]`), is added to the deltas `[block + 0x00]`
//! (heading) and `[block + 0x04]` (pitch): no stick, no dead zone, no
//! smoothing, no acceleration. While the weapon / radio wheel is open, or
//! the title has not asked for the camera lately (menus, the map), the mouse
//! goes to the right stick as before. Nothing is hooked unless the hook's
//! prologue matches that build's bytes.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use fervor_loader::callhook::{self, Regs};

use crate::modules::gameinput::mouse;

const PREFERRED: usize = 0x1_4000_0000;
const LOOK_PULL: usize = 0x00e4_e3d0;
const LOOK_PULL_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53];

const ENGINE_TIME_MS: usize = 0x0abb_ef40;
const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;

/// The weapon / equipment / radio wheel.
const HUD_QUICK_SELECT: u32 = crate::namehash::joaat("hud_quick_select");
const HUD_PAUSE_MENU: u32 = crate::namehash::joaat("pause_menu");
const HUD_SHOP_MENU: u32 = crate::namehash::joaat("shop_menu");

/// Radians per mouse count at `sensitivity = 1.0` (Darner's default).
const DEFAULT_CAMERA_SENS: f32 = 0.0015;
/// The camera counts as live while the title asked for it this recently.
const LIVE_US: u64 = 100_000;
/// A second look camera that asks within this time gets the same motion (and any that asks in
/// the same title frame, [`ENGINE_TIME_MS`]).
const BLEND_US: u64 = 1_500;
/// How often the look report is written, while the mouse turned the camera.
const REPORT_US: u64 = 10_000_000;
/// The mouse counts as moving this long after its last motion.
const MOVING_US: u64 = 40_000;
/// Maximum age of the cached radial-wheel hint before falling back to a live HUD check.
const RADIAL_HINT_MAX_AGE_US: u64 = 50_000;

/// The mapped title image once its build-1.0.2.1 prologue matched (0: not matched).
/// Populated whenever MnK is enabled so HUD/wheel queries work under both
/// `FERVOR_MOUSE_CAMERA=direct` and `FERVOR_MOUSE_CAMERA=stick`.
static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
/// The image, once the look hook is in (0: not hooked).
static BASE: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
/// Cached radial-wheel flag refreshed on the 8 ms poll so `look_returned` avoids
/// walking the HUD table on the camera thread.
static RADIAL_WHEEL_CACHED: AtomicBool = AtomicBool::new(false);
static RADIAL_WHEEL_CACHED_US: AtomicU64 = AtomicU64::new(0);
/// Mouse counts not yet given to the camera.
static CAM_DX: AtomicI32 = AtomicI32::new(0);
static CAM_DY: AtomicI32 = AtomicI32::new(0);
/// When the title last asked for the camera (µs since [`START`]; 0: never).
static LAST_LOOK_US: AtomicU64 = AtomicU64::new(0);
/// The last hand-out, for the other cameras that ask in the same frame.
static BLEND_LATCH: Mutex<Latch> = Mutex::new(Latch::EMPTY);
/// When the mouse last moved (µs since [`START`]; 0: never).
static LAST_MOTION_US: AtomicU64 = AtomicU64::new(0);
/// Since the last look report: hand-outs of new motion, those that found none while the mouse
/// moved, and cameras given a frame's motion only by the frame (later than [`BLEND_US`]).
static TAKES: AtomicU64 = AtomicU64::new(0);
static EMPTY_WHILE_MOVING: AtomicU64 = AtomicU64::new(0);
static LATE_SAME_FRAME: AtomicU64 = AtomicU64::new(0);
/// Raw mouse packets read from the window's queue just before a look, since the last report.
static READ_BEFORE_LOOK: AtomicU64 = AtomicU64::new(0);
/// Whether the look's thread and the window's were said in the log.
static THREADS_SAID: AtomicBool = AtomicBool::new(false);
static LAST_REPORT_US: AtomicU64 = AtomicU64::new(0);

/// A hand-out of motion: the title frame and time it was taken at, the counts, and the cameras
/// (look blocks) given it so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Latch {
    frame_ms: u32,
    us: u64,
    dx: i32,
    dy: i32,
    served: [usize; 4],
}

impl Latch {
    const EMPTY: Latch = Latch { frame_ms: 0, us: 0, dx: 0, dy: 0, served: [0; 4] };

    /// Whether `block` gets this hand-out's motion again: it is another camera, not yet given
    /// it, asking in the same title frame or within [`BLEND_US`]; and, if so, whether only the
    /// frame said so.
    fn shares_with(&self, block: usize, frame_ms: u32, now: u64) -> Option<bool> {
        if self.served[0] == 0 || self.served.contains(&block) {
            return None;
        }
        let soon = now.saturating_sub(self.us) < BLEND_US;
        (soon || frame_ms == self.frame_ms).then_some(!soon)
    }

    /// Notes `block` as given this hand-out (a fifth camera is not noted: it shares again).
    fn serve(&mut self, block: usize) {
        if let Some(slot) = self.served.iter_mut().find(|b| **b == 0) {
            *slot = block;
        }
    }
}
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn parse_direct_camera(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        None => true,
        Some(v) if v.is_empty() => true,
        Some(v) => !matches!(v.as_str(), "0" | "off" | "false" | "no" | "stick" | "emulated"),
    }
}

/// Direct 1:1 mouse camera is on by default when mouse and keyboard are active,
/// unless opted out via `FERVOR_MOUSE_CAMERA=stick|0|off|false|emulated`.
static WANTED: LazyLock<bool> = LazyLock::new(|| {
    mouse::mnk_enabled() && parse_direct_camera(std::env::var("FERVOR_MOUSE_CAMERA").ok().as_deref())
});
/// Radians per count at `sensitivity = 1.0` (`FERVOR_MOUSE_CAMERA_SENS`).
static CAMERA_SENS: LazyLock<f32> = LazyLock::new(|| {
    std::env::var("FERVOR_MOUSE_CAMERA_SENS")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && (0.00005..=0.05).contains(v))
        .unwrap_or(DEFAULT_CAMERA_SENS)
});

thread_local! {
    /// Calls of `look_pull` under way on this thread: `(real_ret, block)`.
    static LOOK_CALLS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
}

fn now_us() -> u64 {
    START.elapsed().as_micros() as u64 + 1
}

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

/// The mapped image's size, from its headers.
fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

fn bytes(base: usize, rva: usize, n: usize) -> Vec<u8> {
    if rva.saturating_add(n) > image_size(base) {
        return Vec::new();
    }
    // SAFETY: inside the mapped image, whose headers gave its size.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, n) }.to_vec()
}

/// Whether the direct 1:1 mouse camera hook is installed (`FERVOR_MOUSE_CAMERA=direct`).
pub fn active() -> bool {
    BASE.load(Ordering::Acquire) != 0
}

/// Result of probing the title's pause/shop HUD state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudMenuState {
    /// Title HUD probe is not available (e.g. another build or uninitialized image base):
    /// do not suppress vehicle overrides.
    Unavailable,
    /// HUD table resolved and no pause/shop menu is open.
    Closed,
    /// Frontend/pause flag or `pause_menu` / `shop_menu` component is visible.
    Open,
    /// HUD probe is active on build 1.0.2.1, but the local player pointer is
    /// null or `hud_table()` could not resolve: fail closed for vehicle overrides.
    Unknown,
}

impl HudMenuState {
    /// Whether vehicle keyboard overrides (`driving` / `flying`) must yield.
    pub fn blocks_vehicle_overrides(self) -> bool {
        matches!(self, Self::Open | Self::Unknown)
    }
}

/// Refreshes the cached HUD state `(radial_wheel, hud_menu)` from the 8 ms input poll thread.
pub fn refresh_hud_state_cache() -> (bool, HudMenuState) {
    let (wheel, hud_menu) = query_hud_state();
    RADIAL_WHEEL_CACHED.store(wheel, Ordering::Relaxed);
    RADIAL_WHEEL_CACHED_US.store(now_us(), Ordering::Release);
    static LAST_HUD_MENU: AtomicU8 = AtomicU8::new(u8::MAX);
    note_hud_menu(&LAST_HUD_MENU, hud_menu);
    (wheel, hud_menu)
}

/// Logs `state` when it differs from the last one noted in `last`, and says
/// whether it did. The state decides whether the vehicle keys drive, and a
/// release build's log shows info lines only.
fn note_hud_menu(last: &AtomicU8, state: HudMenuState) -> bool {
    let changed = last.swap(state as u8, Ordering::Relaxed) != state as u8;
    if changed {
        tracing::info!(
            ?state,
            vehicle_keys_yield = state.blocks_vehicle_overrides(),
            "vehicle controls: pause / shop menu state changed"
        );
    }
    changed
}

fn cached_radial_wheel_active() -> bool {
    let last = RADIAL_WHEEL_CACHED_US.load(Ordering::Acquire);
    if last != 0 && now_us().saturating_sub(last) <= RADIAL_HINT_MAX_AGE_US {
        RADIAL_WHEEL_CACHED.load(Ordering::Relaxed)
    } else {
        is_radial_wheel_active()
    }
}

/// Raw mouse motion (counts), from `WM_INPUT` while the mouse is captured.
pub fn add_motion(dx: i32, dy: i32) {
    if BASE.load(Ordering::Relaxed) != 0 {
        CAM_DX.fetch_add(dx, Ordering::Relaxed);
        CAM_DY.fetch_add(dy, Ordering::Relaxed);
        if dx != 0 || dy != 0 {
            LAST_MOTION_US.store(now_us(), Ordering::Relaxed);
        }
    }
}

/// Drops motion not yet given to the camera (the mouse was let go).
pub fn clear_motion() {
    CAM_DX.store(0, Ordering::Relaxed);
    CAM_DY.store(0, Ordering::Relaxed);
}

/// Whether the mouse turns the camera directly now: the hook is in, the
/// title asked for the camera lately, and no weapon / radio wheel is open.
/// Otherwise the mouse goes to the right stick.
pub fn camera_live() -> bool {
    if BASE.load(Ordering::Relaxed) == 0 || mouse::right_stick_mouse_active() {
        return false;
    }
    let last = LAST_LOOK_US.load(Ordering::Relaxed);
    last != 0 && now_us().saturating_sub(last) < LIVE_US && !cached_radial_wheel_active()
}

/// The motion since the last hand-out; repeated for each other camera (look block) that asks in
/// the same title frame `frame_ms`, or within [`BLEND_US`]. (At a low frame rate the title's
/// second camera can ask a few milliseconds after the first: by time alone it then got the
/// motion of those milliseconds, nearly none, and the view stopped turning for that frame.)
/// Motion gathered while the camera was not asked for (menus, the map) is dropped, so the view
/// does not jump afterwards.
fn take_motion(block: usize, frame_ms: u32) -> (i32, i32) {
    let now = now_us();
    let last = LAST_LOOK_US.swap(now, Ordering::Relaxed);
    let mut latch = BLEND_LATCH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(by_frame_only) = latch.shares_with(block, frame_ms, now) {
        latch.serve(block);
        if by_frame_only {
            LATE_SAME_FRAME.fetch_add(1, Ordering::Relaxed);
        }
        return (latch.dx, latch.dy);
    }
    let dx = CAM_DX.swap(0, Ordering::AcqRel);
    let dy = CAM_DY.swap(0, Ordering::AcqRel);
    let (dx, dy) = if last == 0 || now.saturating_sub(last) >= LIVE_US { (0, 0) } else { (dx, dy) };
    TAKES.fetch_add(1, Ordering::Relaxed);
    if dx == 0 && dy == 0 && now.saturating_sub(LAST_MOTION_US.load(Ordering::Relaxed)) < MOVING_US {
        EMPTY_WHILE_MOVING.fetch_add(1, Ordering::Relaxed);
    }
    *latch = Latch { frame_ms, us: now, dx, dy, served: [block, 0, 0, 0] };
    (dx, dy)
}

/// Every [`REPORT_US`] while the mouse turns the camera: how the motion was handed out.
fn report_looks(now: u64) {
    let last = LAST_REPORT_US.load(Ordering::Relaxed);
    if now.saturating_sub(last) < REPORT_US
        || now.saturating_sub(LAST_MOTION_US.load(Ordering::Relaxed)) >= REPORT_US
        || LAST_REPORT_US.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err()
    {
        return;
    }
    let takes = TAKES.swap(0, Ordering::Relaxed);
    let empty = EMPTY_WHILE_MOVING.swap(0, Ordering::Relaxed);
    let late = LATE_SAME_FRAME.swap(0, Ordering::Relaxed);
    let read = READ_BEFORE_LOOK.swap(0, Ordering::Relaxed);
    if last != 0 {
        tracing::info!(
            "mouse camera: since the last line {takes} hand-outs of motion, {empty} of them found none while the mouse moved; {late} cameras asked later than {} ms in the same frame and were given the frame's motion; {read} mouse packets read from the window's queue just before a look",
            BLEND_US as f64 / 1000.0
        );
    }
}

/// Reads the raw mouse input still queued for the game's window, when the title asks for the
/// look on the thread that owns that window. The title reads its messages at a point of its own
/// in the frame: a look that came before that read found the newest motion not yet counted, and
/// the view stopped for a frame while the mouse moved, then turned twice as far. A look on
/// another thread cannot read that queue; the log says which it is, once. With the mouse read
/// on the layer's own thread (`FERVOR_MOUSE_THREAD`, the default) nothing waits in that queue.
fn read_queued_input() {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetWindowThreadProcessId, MSG, PM_REMOVE, PeekMessageW, WM_INPUT,
    };
    /// At most this many packets a look (a 1000 Hz mouse sends about 40 in a 25 fps frame).
    const MOST: u64 = 512;
    let hwnd = mouse::raw_input_window();
    if hwnd == 0 {
        return;
    }
    if mouse::reads_mouse_on_own_thread() {
        if !THREADS_SAID.swap(true, Ordering::Relaxed) {
            // SAFETY: plain calls on a window handle (a stale one makes the first return 0).
            let (owner, here) =
                unsafe { (GetWindowThreadProcessId(hwnd as _, std::ptr::null_mut()), GetCurrentThreadId()) };
            tracing::info!(
                "mouse camera: the title asks for the look on thread {here} and reads its window's messages on thread {owner}; the mouse is read on the layer's own thread as it comes"
            );
        }
        return;
    }
    // SAFETY: plain calls on a window handle (a stale one makes them fail) and a local message;
    // the message is dispatched on the thread that owns the window, as its own pump would.
    unsafe {
        let owner = GetWindowThreadProcessId(hwnd as _, std::ptr::null_mut());
        let here = GetCurrentThreadId();
        if !THREADS_SAID.swap(true, Ordering::Relaxed) {
            if owner == here {
                tracing::info!(
                    "mouse camera: the title asks for the look on its window's thread ({here}): the mouse input queued for the window is read just before each look"
                );
            } else {
                tracing::info!(
                    "mouse camera: the title asks for the look on thread {here} and reads its window's messages on thread {owner}: a look gets the motion that thread has read"
                );
            }
        }
        if owner != here {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        let mut read = 0u64;
        while read < MOST && PeekMessageW(&mut msg, hwnd as _, WM_INPUT, WM_INPUT, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
            read += 1;
        }
        if read > 0 {
            READ_BEFORE_LOOK.fetch_add(read, Ordering::Relaxed);
        }
    }
}

unsafe extern "C" fn look_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved volatile registers and stack return slot.
    let regs = unsafe { &mut *regs };
    let block = regs.rcx;
    if !ptr_ok(block) {
        return;
    }
    LOOK_CALLS.with(|c| c.borrow_mut().push((regs.ret, block)));
    regs.ret = AFTER.load(Ordering::Relaxed) as u64;
}

unsafe extern "C" fn look_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, block)) = LOOK_CALLS.with(|c| c.borrow_mut().pop()) else {
        crate::hook_return_lost("the mouse look hook (mousehook)");
    };
    // SAFETY: `after_code`'s return-address slot on the stack.
    unsafe { *slot = ret };

    if !mouse::mouse_captured() {
        clear_motion();
        LAST_LOOK_US.store(now_us(), Ordering::Relaxed);
        return;
    }
    if cached_radial_wheel_active() || mouse::right_stick_mouse_active() {
        clear_motion();
        // Keep `LAST_LOOK_US` fresh while the title is actively calling `look_pull`
        // so releasing Alt / drag / radial wheel hands back directly to `camera_live()`
        // without a 1-poll fallback into `smooth_mouse_stick`.
        LAST_LOOK_US.store(now_us(), Ordering::Relaxed);
        return;
    }
    read_queued_input();
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the hook is in only with `BASE` the mapped image; `base + ENGINE_TIME_MS` lies inside
    // its mapped `.data` (the title's frame time, set once a frame).
    let frame_ms = unsafe { ((base + ENGINE_TIME_MS) as *const u32).read_unaligned() };
    let (dx, dy) = take_motion(block as usize, frame_ms);
    report_looks(now_us());
    if dx == 0 && dy == 0 {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        let sens = *CAMERA_SENS * mouse::camera_look_sensitivity();
        let invert_y = mouse::look_invert_y();
        // SAFETY: `block` is the live `LookInputBlock` whose callee just
        // filled `+0x00..+0x38`; `base + ENGINE_TIME_MS` lies inside mapped `.data`.
        unsafe {
            let zoom_x = (block as *const u8).add(0x30).cast::<f32>().read_unaligned();
            let zoom_y = (block as *const u8).add(0x34).cast::<f32>().read_unaligned();
            let sx = if zoom_x.is_finite() && (0.02..=2.0).contains(&zoom_x) { zoom_x } else { 1.0 };
            let sy = if zoom_y.is_finite() && (0.02..=2.0).contains(&zoom_y) { zoom_y } else { 1.0 };
            // Z up, right handed: the mouse right (+dx) turns clockwise
            // (-heading), the mouse up (-dy) raises the pitch.
            let dh = -(dx as f32) * sens * sx;
            let dp = if invert_y { dy as f32 } else { -(dy as f32) } * sens * sy;
            let heading_ptr = (block as *mut u8).cast::<f32>();
            let pitch_ptr = (block as *mut u8).add(0x04).cast::<f32>();
            let cur_h = heading_ptr.read_unaligned();
            let cur_p = pitch_ptr.read_unaligned();
            heading_ptr.write_unaligned(if cur_h.is_finite() { cur_h + dh } else { dh });
            pitch_ptr.write_unaligned(if cur_p.is_finite() { cur_p + dp } else { dp });
            // The block's "looked lately" fields, as a stick that moved.
            let now_ms = ((base + ENGINE_TIME_MS) as *const u32).read_unaligned();
            (block as *mut u8).add(0x8c).cast::<f32>().write_unaligned(1.0);
            (block as *mut u8).add(0x90).cast::<u32>().write_unaligned(now_ms);
            (block as *mut u8).add(0x94).write(1);
        }
    });
}

/// Whether the HUD component `hash` is shown, from the HUD manager's sorted
/// table (`count` entries at `entries`).
unsafe fn hud_comp_visible(base: usize, entries: u64, count: usize, hash: u32) -> bool {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = entries + (mid * 16) as u64;
        // SAFETY: the caller checked `entries` points at a table of `count` entries.
        let entry_hash = unsafe { (entry as *const u32).read_unaligned() };
        match entry_hash.cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            // SAFETY: `entry` is one of the table's entries.
            std::cmp::Ordering::Equal => return unsafe { hud_entry_visible(base, entry) },
        }
    }
    false
}

/// Whether the HUD table entry at `entry` is a standard component that is shown.
unsafe fn hud_entry_visible(base: usize, entry: u64) -> bool {
    // SAFETY: each pointer is checked before it is read through.
    unsafe {
        let comp = ((entry + 8) as *const u64).read_unaligned();
        if !ptr_ok(comp) {
            return false;
        }
        let vtbl = (comp as *const u64).read_unaligned();
        if !ptr_ok(vtbl) || ((vtbl + 0x28) as *const u64).read_unaligned() != (base + HUD_STD_STATE_VFN) as u64 {
            return false;
        }
        if ((comp + 0x3a) as *const u8).read() != 2 || ((comp + 0x38) as *const u16).read_unaligned() != 0 {
            return false;
        }
        let vis = ((comp + 0x34) as *const u32).read_unaligned();
        (vis & 2) != 0 || (vis & 1) == 0
    }
}

/// The title is in a menu or paused, or has no player yet.
unsafe fn hud_paused(base: usize) -> bool {
    // SAFETY: the caller's base is the known build; the RVAs lie in its `.data`.
    unsafe {
        *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0
    }
}

/// The HUD table, when it is there: `(entries, count)`.
unsafe fn hud_table(base: usize) -> Option<(u64, usize)> {
    // SAFETY: `base + UI_HUD_MGR` lies in the known build's `.data`; the
    // manager is checked before it is read through.
    unsafe {
        let mgr = ((base + UI_HUD_MGR) as *const u64).read_unaligned();
        if !ptr_ok(mgr) {
            return None;
        }
        let entries = ((mgr + 0x20) as *const u64).read_unaligned();
        let count = ((mgr + 0x28) as *const u16).read_unaligned() as usize;
        ((1..=4096).contains(&count) && ptr_ok(entries)).then_some((entries, count))
    }
}

/// Returns the verified build-1.0.2.1 title image base for read-only HUD queries,
/// independent of whether the direct look hook (`BASE`) is installed.
fn hud_query_base() -> usize {
    IMAGE_BASE.load(Ordering::Acquire)
}

/// Classifies `(radial_wheel_active, HudMenuState)` from probe inputs so unit
/// tests can cover every fallback path without live title memory.
fn resolve_hud_state(
    hook_active: bool,
    pause_flag: bool,
    has_local_player: bool,
    table_result: Option<(bool, bool)>,
) -> (bool, HudMenuState) {
    if !hook_active {
        return (false, HudMenuState::Unavailable);
    }
    if pause_flag {
        return (false, HudMenuState::Open);
    }
    if !has_local_player {
        return (false, HudMenuState::Unknown);
    }
    match table_result {
        Some((_, true)) => (false, HudMenuState::Open),
        Some((wheel, false)) => (wheel, HudMenuState::Closed),
        None => (false, HudMenuState::Unknown),
    }
}

/// Queries `(radial_wheel_active, hud_menu_state)` from the title's HUD flags and table.
fn query_hud_state() -> (bool, HudMenuState) {
    let base = hud_query_base();
    if base == 0 {
        return resolve_hud_state(false, false, false, None);
    }
    // SAFETY: `IMAGE_BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if hud_paused(base) {
            return resolve_hud_state(true, true, false, None);
        }
        let has_local_player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned() != 0;
        if !has_local_player {
            return resolve_hud_state(true, false, false, None);
        }
        let table_result = hud_table(base).map(|(entries, count)| {
            let menu_or_shop = hud_comp_visible(base, entries, count, HUD_PAUSE_MENU)
                || hud_comp_visible(base, entries, count, HUD_SHOP_MENU);
            let wheel = !menu_or_shop && hud_comp_visible(base, entries, count, HUD_QUICK_SELECT);
            (wheel, menu_or_shop)
        });
        resolve_hud_state(true, false, true, table_result)
    }
}

/// Whether the title shows its weapon / equipment / radio wheel
/// (`hud_quick_select`), and no pause or shop menu.
pub fn is_radial_wheel_active() -> bool {
    query_hud_state().0
}

/// HUD components of the stick puzzles: while one is shown the mouse places the
/// right stick, as a held `right_stick_drag` key does, instead of turning the
/// camera. `FERVOR_PUZZLE_HUD` names more (comma-separated hashes such as
/// `0x1234abcd`, or names); `FERVOR_HUD_LOG=1` logs the components the title
/// shows and hides, to find a puzzle's. The car door's lock is no HUD component:
/// it is found by its icons ([`STICK_PUZZLE`]).
const PUZZLE_HUDS: &[u32] = &[];
static PUZZLE_HUD_EXTRA: LazyLock<Vec<u32>> =
    LazyLock::new(|| parse_hud_list(std::env::var("FERVOR_PUZZLE_HUD").ok().as_deref().unwrap_or("")));
static HUD_LOG: LazyLock<bool> = LazyLock::new(|| {
    std::env::var("FERVOR_HUD_LOG")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
});
/// A puzzle played with both sticks (the car door's lock shows a dial for each,
/// with the left stick's and the right stick's icons) counts as a stick puzzle
/// while icons of both sticks' moves are on screen
/// ([`fervor_game::prompts::stick_icons_shown`]); one played with the right stick
/// alone (the other car door lock) once the right stick's icons alone have been on
/// screen for [`RIGHT_ALONE_US`]. `FERVOR_STICK_PUZZLE=0` turns that off.
static STICK_PUZZLE: LazyLock<bool> = LazyLock::new(|| {
    !std::env::var("FERVOR_STICK_PUZZLE")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
});
/// The stick icons on screen at the last check, for the HUD log: bit 0 the
/// left stick's, bit 1 the right stick's.
static STICKS_LOGGED: AtomicU8 = AtomicU8::new(0);
/// A puzzle's HUD component was shown at the last check.
static PUZZLE_SHOWN: AtomicBool = AtomicBool::new(false);
/// When the right stick's icons came on screen with none of the left stick's (µs since
/// [`START`]; 0: not so at the last check).
static RIGHT_ALONE_SINCE_US: AtomicU64 = AtomicU64::new(0);
/// How long the right stick's icons alone are on screen before they count as a puzzle: a
/// prompt that names the right stick for a moment leaves the mouse on the camera.
const RIGHT_ALONE_US: u64 = 300_000;
/// When the HUD was last checked (µs since [`START`]).
static HUD_CHECKED_US: AtomicU64 = AtomicU64::new(0);
const HUD_CHECK_US: u64 = 50_000;
/// What the HUD log saw last: the table's hashes with whether each was shown,
/// and whether the look camera was asked for.
static HUD_SEEN: Mutex<(Vec<(u32, bool)>, bool)> = Mutex::new((Vec::new(), false));

/// Names the HUD log prints beside a hash, where one is known or guessed.
const HUD_NAMES: &[&str] = &[
    "hud_quick_select", "pause_menu", "shop_menu", "hud_minimap", "minimap", "hud_radar", "radar",
    "hud_reticle", "reticle", "hud_help_text", "help_text", "hud_subtitles", "subtitles", "hud_wanted",
    "hud_weapon", "hud_ammo", "hud_phone", "phone", "hud_notifications", "notifications", "hud_prompts",
    "prompts", "hud_lockpick", "lockpick", "lock_pick", "hud_lock_pick", "minigame", "hud_minigame",
    "minigames", "slim_jim", "hud_slim_jim", "slimjim", "hud_vehicle_entry", "vehicle_entry",
    "hud_car_theft", "car_theft", "hud_break_in", "break_in", "hud_hotwire", "hotwire", "hud_meter",
    "hud_progress", "hud_stick", "hud_analog", "hud_interaction", "interaction", "hud_context",
    "hud_big_message", "big_message", "hud_map", "map", "hud_cash", "hud_health",
];

fn hud_name(hash: u32) -> &'static str {
    HUD_NAMES.iter().copied().find(|n| crate::namehash::joaat(n) == hash).unwrap_or("")
}

/// `FERVOR_PUZZLE_HUD`: hashes (`0x1234abcd` or 8 hex digits) and names.
fn parse_hud_list(text: &str) -> Vec<u32> {
    text.split([',', ';', ' '])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"));
            match hex.or((t.len() == 8).then_some(t)).and_then(|h| u32::from_str_radix(h, 16).ok()) {
                Some(hash) => hash,
                None => crate::namehash::joaat(t),
            }
        })
        .collect()
}

/// Whether a stick puzzle is on screen, by its HUD component or by both
/// sticks' icons (checked by [`refresh_hud_watch`] on the input poll).
pub fn puzzle_on_screen() -> bool {
    PUZZLE_SHOWN.load(Ordering::Relaxed)
}

/// Checks the HUD and the stick icons for a puzzle and, with `FERVOR_HUD_LOG=1`,
/// logs what changed (at most every [`HUD_CHECK_US`]). Called from the 8 ms
/// input poll.
pub fn refresh_hud_watch() {
    let log = *HUD_LOG;
    let by_icons = *STICK_PUZZLE;
    if PUZZLE_HUDS.is_empty() && PUZZLE_HUD_EXTRA.is_empty() && !by_icons && !log {
        return;
    }
    let now = now_us();
    if now.saturating_sub(HUD_CHECKED_US.load(Ordering::Relaxed)) < HUD_CHECK_US {
        return;
    }
    HUD_CHECKED_US.store(now, Ordering::Relaxed);
    let base = hud_query_base();
    if base == 0 {
        PUZZLE_SHOWN.store(false, Ordering::Relaxed);
        return;
    }
    let sticks = fervor_game::prompts::stick_icons_shown();
    let right_alone = right_alone_long_enough(sticks, now);
    // SAFETY: `IMAGE_BASE` is set only for the known build; `hud_table` checks the
    // manager and the table before anything is read through them.
    let shown = unsafe {
        !hud_paused(base)
            && ((by_icons && (sticks == [true, true] || right_alone))
                || hud_table(base).is_some_and(|(entries, count)| {
                    PUZZLE_HUDS
                        .iter()
                        .chain(PUZZLE_HUD_EXTRA.iter())
                        .any(|&hash| hud_comp_visible(base, entries, count, hash))
                }))
    };
    if PUZZLE_SHOWN.swap(shown, Ordering::Relaxed) != shown {
        tracing::info!(
            shown,
            left_stick_icons = sticks[0],
            right_stick_icons = sticks[1],
            "mouse: a stick puzzle is {}",
            if shown { "on screen: the mouse places the right stick, the camera stays" } else { "gone" }
        );
    }
    if log {
        let bits = u8::from(sticks[0]) | u8::from(sticks[1]) << 1;
        if STICKS_LOGGED.swap(bits, Ordering::Relaxed) != bits {
            tracing::info!(left = sticks[0], right = sticks[1], "hud log: stick icons on screen");
        }
        // SAFETY: as above.
        unsafe { log_hud_changes(base, now) };
    }
}

/// Whether the right stick's icons have been on screen with none of the left stick's for
/// [`RIGHT_ALONE_US`] by `now` (checked by [`refresh_hud_watch`], one thread).
fn right_alone_long_enough(sticks: [bool; 2], now: u64) -> bool {
    if sticks != [false, true] {
        RIGHT_ALONE_SINCE_US.store(0, Ordering::Relaxed);
        return false;
    }
    let since = match RIGHT_ALONE_SINCE_US.load(Ordering::Relaxed) {
        0 => {
            // (`max(1)`: 0 means "not so".)
            RIGHT_ALONE_SINCE_US.store(now.max(1), Ordering::Relaxed);
            now
        }
        since => since,
    };
    now.saturating_sub(since) >= RIGHT_ALONE_US
}

/// `FERVOR_HUD_LOG=1`: one line per HUD component the title adds, removes, shows
/// or hides, and when the look camera stops or starts being asked for.
unsafe fn log_hud_changes(base: usize, now: u64) {
    let last = LAST_LOOK_US.load(Ordering::Relaxed);
    let look = last != 0 && now.saturating_sub(last) < LIVE_US;
    // SAFETY: the caller's promise; every entry lies inside the checked table.
    let table: Vec<(u32, bool)> = unsafe {
        match hud_table(base) {
            Some((entries, count)) => (0..count)
                .map(|i| {
                    let entry = entries + (i * 16) as u64;
                    ((entry as *const u32).read_unaligned(), hud_entry_visible(base, entry))
                })
                .collect(),
            None => Vec::new(),
        }
    };
    let mut seen = HUD_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let (old, old_look) = &mut *seen;
    if *old_look != look {
        tracing::info!(look, "hud log: the title {} the look camera", if look { "asks for" } else { "stopped asking for" });
        *old_look = look;
    }
    for &(hash, visible) in &table {
        let name = hud_name(hash);
        match old.iter().find(|(h, _)| *h == hash) {
            None => tracing::info!(hash = format_args!("{hash:#010x}"), name, visible, "hud log: added"),
            Some(&(_, was)) if was != visible => {
                tracing::info!(hash = format_args!("{hash:#010x}"), name, visible, "hud log: {}", if visible { "shown" } else { "hidden" })
            }
            _ => {}
        }
    }
    for &(hash, _) in old.iter() {
        if !table.iter().any(|(h, _)| *h == hash) {
            tracing::info!(hash = format_args!("{hash:#010x}"), name = hud_name(hash), "hud log: removed");
        }
    }
    *old = table;
}

/// Places the look hook when `FERVOR_MOUSE_CAMERA=direct` and the image is
/// build 1.0.2.1 (its hook's prologue matches).
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(base: usize) {
    if !mouse::mnk_enabled() {
        return;
    }
    let found = bytes(base, LOOK_PULL, LOOK_PULL_PROLOGUE.len());
    if found != LOOK_PULL_PROLOGUE {
        if *WANTED {
            tracing::warn!(
                ?found,
                "mouse camera: the title's look function differs (another build?): the mouse stays on the right stick"
            );
        }
        return;
    }
    IMAGE_BASE.store(base, Ordering::Release);
    if !*WANTED {
        return;
    }
    let stub = match callhook::after_stub(look_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "mouse camera: no direct camera (after_stub failed)");
            return;
        }
    };
    AFTER.store(stub, Ordering::Relaxed);
    BASE.store(base, Ordering::Release);
    // SAFETY: the caller's promise; `hook_entry` checks the 8-byte prologue again.
    match unsafe { callhook::hook_entry(base + LOOK_PULL, &LOOK_PULL_PROLOGUE, look_entered) } {
        Ok(()) => tracing::info!(
            at = format_args!("{:#x}", PREFERRED + LOOK_PULL),
            radians_per_count = *CAMERA_SENS,
            "mouse camera: direct 1:1 camera hook installed (FERVOR_MOUSE_CAMERA=direct)"
        ),
        Err(e) => {
            BASE.store(0, Ordering::Release);
            tracing::warn!(error = %e, "mouse camera: hook not placed; the mouse stays on the right stick");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;

    use super::{
        BASE, BLEND_US, HudMenuState, IMAGE_BASE, Latch, RIGHT_ALONE_SINCE_US, RIGHT_ALONE_US, active, camera_live,
        hud_query_base, note_hud_menu, parse_direct_camera, resolve_hud_state, right_alone_long_enough,
    };

    /// Another camera that asks in the same title frame gets the frame's motion however late it
    /// asks; each camera gets it once; a new frame needs new motion.
    #[test]
    fn a_frame_s_motion_goes_to_each_camera_of_that_frame_once() {
        let mut latch = Latch { frame_ms: 500, us: 1_000, dx: 7, dy: -2, served: [0xa0, 0, 0, 0] };
        // The camera that took it: no second share.
        assert_eq!(latch.shares_with(0xa0, 500, 1_100), None);
        // Another camera soon after: shared, by time.
        assert_eq!(latch.shares_with(0xb0, 500, 1_000 + BLEND_US - 1), Some(false));
        // Another camera 6 ms later in the same frame: shared, by the frame alone.
        assert_eq!(latch.shares_with(0xb0, 500, 7_000), Some(true));
        latch.serve(0xb0);
        assert_eq!(latch.shares_with(0xb0, 500, 7_100), None);
        // A later frame: new motion.
        assert_eq!(latch.shares_with(0xc0, 533, 40_000), None);
        // Nothing handed out yet: nothing to share.
        assert_eq!(Latch::EMPTY.shares_with(0xa0, 0, 0), None);
        // A fifth camera is not noted, and shares again (as before, by time or frame).
        let mut full = Latch { served: [1, 2, 3, 4], ..latch };
        full.serve(5);
        assert_eq!(full.served, [1, 2, 3, 4]);
        assert_eq!(full.shares_with(5, 500, 7_000), Some(true));
    }

    static TEST_STATE_LOCK: Mutex<()> = Mutex::new(());

    /// The HUD names hash to the values the title's HUD manager keys by.
    #[test]
    fn hud_names_hash_to_the_titles_keys() {
        assert_eq!(super::HUD_QUICK_SELECT, 0x2c79_0e9c);
        assert_eq!(super::HUD_PAUSE_MENU, 0x01c4_6ad2);
        assert_eq!(super::HUD_SHOP_MENU, 0x4ce0_2008);
    }

    #[test]
    fn the_right_stick_s_icons_alone_count_as_a_puzzle_after_a_while() {
        RIGHT_ALONE_SINCE_US.store(0, Ordering::Relaxed);
        assert!(!right_alone_long_enough([false, true], 1_000_000));
        assert!(!right_alone_long_enough([false, true], 1_000_000 + RIGHT_ALONE_US - 1));
        assert!(right_alone_long_enough([false, true], 1_000_000 + RIGHT_ALONE_US));
        // Both sticks' icons, or none, start the count again.
        assert!(!right_alone_long_enough([true, true], 1_400_000));
        assert!(!right_alone_long_enough([false, true], 1_500_000));
        assert!(!right_alone_long_enough([false, false], 1_600_000));
        assert!(!right_alone_long_enough([false, true], 1_700_000));
        assert!(right_alone_long_enough([false, true], 1_700_000 + RIGHT_ALONE_US));
        RIGHT_ALONE_SINCE_US.store(0, Ordering::Relaxed);
    }

    #[test]
    fn puzzle_huds_are_named_by_hash_or_by_name() {
        assert_eq!(
            super::parse_hud_list("0x2c790e9c, hud_quick_select;2C790E9C  pause_menu"),
            vec![0x2c79_0e9c, 0x2c79_0e9c, 0x2c79_0e9c, 0x01c4_6ad2]
        );
        assert!(super::parse_hud_list(" , ").is_empty());
        assert_eq!(super::hud_name(0x2c79_0e9c), "hud_quick_select");
        assert_eq!(super::hud_name(0x1234_5678), "");
    }

    #[test]
    fn direct_camera_defaults_on_with_stick_opt_out() {
        assert!(parse_direct_camera(None));
        assert!(parse_direct_camera(Some("")));
        assert!(parse_direct_camera(Some("direct")));
        assert!(parse_direct_camera(Some("1")));
        assert!(parse_direct_camera(Some("native")));
        assert!(!parse_direct_camera(Some("stick")));
        assert!(!parse_direct_camera(Some("emulated")));
        assert!(!parse_direct_camera(Some("0")));
        assert!(!parse_direct_camera(Some("off")));
        assert!(!parse_direct_camera(Some("false")));
        assert!(!parse_direct_camera(Some(" OFF ")));
    }

    #[test]
    fn camera_live_is_true_immediately_after_fresh_last_look() {
        let _guard = TEST_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_base = super::BASE.swap(0x1000, std::sync::atomic::Ordering::SeqCst);
        let prev_last = super::LAST_LOOK_US.swap(super::now_us(), std::sync::atomic::Ordering::SeqCst);
        let prev_wheel = super::RADIAL_WHEEL_CACHED.swap(false, std::sync::atomic::Ordering::SeqCst);
        let prev_wheel_us = super::RADIAL_WHEEL_CACHED_US.swap(super::now_us(), std::sync::atomic::Ordering::SeqCst);
        let live = super::camera_live();
        super::BASE.store(prev_base, std::sync::atomic::Ordering::SeqCst);
        super::LAST_LOOK_US.store(prev_last, std::sync::atomic::Ordering::SeqCst);
        super::RADIAL_WHEEL_CACHED.store(prev_wheel, std::sync::atomic::Ordering::SeqCst);
        super::RADIAL_WHEEL_CACHED_US.store(prev_wheel_us, std::sync::atomic::Ordering::SeqCst);
        assert!(live);
    }

    #[test]
    fn radial_wheel_hud_query_base_is_independent_of_direct_hook() {
        let _guard = TEST_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_base = BASE.swap(0, Ordering::AcqRel);
        let prev_img = IMAGE_BASE.swap(0x14000_0000, Ordering::AcqRel);
        assert_eq!(hud_query_base(), 0x14000_0000);
        assert!(!active(), "direct look hook must still report inactive when BASE == 0");
        assert!(!camera_live(), "direct camera must remain inactive when BASE == 0");
        IMAGE_BASE.store(prev_img, Ordering::Release);
        BASE.store(prev_base, Ordering::Release);
    }

    #[test]
    fn resolve_hud_state_handles_unknown_table_and_uninstalled_hook() {
        assert_eq!(
            resolve_hud_state(false, false, false, None),
            (false, HudMenuState::Unavailable)
        );
        assert!(!HudMenuState::Unavailable.blocks_vehicle_overrides());

        assert_eq!(
            resolve_hud_state(true, true, false, None),
            (false, HudMenuState::Open)
        );
        assert!(HudMenuState::Open.blocks_vehicle_overrides());

        assert_eq!(
            resolve_hud_state(true, false, false, None),
            (false, HudMenuState::Unknown)
        );
        assert!(HudMenuState::Unknown.blocks_vehicle_overrides());

        assert_eq!(
            resolve_hud_state(true, false, true, None),
            (false, HudMenuState::Unknown)
        );

        assert_eq!(
            resolve_hud_state(true, false, true, Some((false, true))),
            (false, HudMenuState::Open)
        );
        assert_eq!(
            resolve_hud_state(true, false, true, Some((true, false))),
            (true, HudMenuState::Closed)
        );
        assert!(!HudMenuState::Closed.blocks_vehicle_overrides());
        assert_eq!(
            resolve_hud_state(true, false, true, Some((false, false))),
            (false, HudMenuState::Closed)
        );
    }

    /// The menu state is logged once per change: the first state, then only a
    /// different one.
    #[test]
    fn hud_menu_state_is_noted_only_when_it_changes() {
        let last = std::sync::atomic::AtomicU8::new(u8::MAX);
        assert!(note_hud_menu(&last, HudMenuState::Closed), "first state");
        assert!(!note_hud_menu(&last, HudMenuState::Closed), "same state");
        assert!(note_hud_menu(&last, HudMenuState::Open), "menu opened");
        assert!(
            note_hud_menu(&last, HudMenuState::Unknown),
            "HUD unreadable"
        );
        assert!(
            !note_hud_menu(&last, HudMenuState::Unknown),
            "still unreadable"
        );
        assert!(note_hud_menu(&last, HudMenuState::Closed), "menu closed");
    }
}
