//! The layer's own thread for the raw mouse (`FERVOR_MOUSE_THREAD`, on by default).
//!
//! Raw Input goes to one window a process for the mouse. When that window is the title's,
//! each `WM_INPUT` waits in the queue of the title's window thread until the title reads its
//! messages, at a point of its own in the frame, while it asks for the camera on another
//! thread. A look that came before that read found the newest motion not yet counted: the
//! view stopped for a frame while the mouse moved, then turned twice as far.
//!
//! So the mouse goes to a message-only window on a thread of ours, which reads each packet as
//! it comes. The direct camera's share goes straight to [`crate::mousehook`]; the motion is
//! also added up for the title's window and handed to it as one posted [`FORWARDED`]
//! message, which the window reads as it read `WM_INPUT` (see
//! [`super::handle_window_message`]), so the capture, map and menu handling stay on the
//! window's thread. Without the thread (switched off, or it could not start) the mouse goes
//! to the title's window as before.

// Tests run on the mock of the OS calls in `super` and never start the thread.
#![cfg_attr(test, allow(dead_code))]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::UI::WindowsAndMessaging as wm;

/// The message that hands the window the motion added up since the last one.
pub(super) const FORWARDED: u32 = wm::WM_APP + 0x2F1;

/// The title's window the mouse is for (0: none). Read with `Acquire`: pairs with the
/// `Release` store in [`retarget`], after which a packet may be handed to that window.
static TARGET: AtomicUsize = AtomicUsize::new(0);

/// The motion not yet read by the window, and whether a [`FORWARDED`] message is on its way.
struct Pending {
    dx: i32,
    dy: i32,
    posted: bool,
}

static PENDING: Mutex<Pending> = Mutex::new(Pending {
    dx: 0,
    dy: 0,
    posted: false,
});

/// The thread's window, once it has started (0: switched off or it could not start).
static SINK: OnceLock<usize> = OnceLock::new();

/// Starts the thread the first time; whether it runs.
pub(super) fn ready() -> bool {
    *SINK.get_or_init(start) != 0
}

/// Sends the mouse to the layer's thread for `target` (starting the thread the first time).
/// False when the thread is switched off or could not start: the caller registers the
/// mouse to `target` itself.
pub(super) fn retarget(target: usize) -> bool {
    if !ready() {
        return false;
    }
    {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        // A message posted to the window left behind is never read: start afresh.
        *pending = Pending {
            dx: 0,
            dy: 0,
            posted: false,
        };
    }
    // Release: pairs with the Acquire load in `on_packet`, which then hands motion to it.
    TARGET.store(target, Ordering::Release);
    true
}

/// Stops handing motion to `window` when it goes away.
pub(super) fn forget(window: usize) {
    let _ = TARGET.compare_exchange(window, 0, Ordering::Relaxed, Ordering::Relaxed);
}

/// Whether the mouse is read on the layer's thread.
pub(crate) fn running() -> bool {
    SINK.get().is_some_and(|&w| w != 0)
}

/// The motion added up for the window since its last [`FORWARDED`] message.
pub(super) fn take_forwarded() -> (i32, i32) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    pending.posted = false;
    (
        std::mem::take(&mut pending.dx),
        std::mem::take(&mut pending.dy),
    )
}

/// Adds motion for the window as a packet would, without the thread.
#[cfg(test)]
pub(super) fn pend_for_test(dx: i32, dy: i32) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    pending.dx = pending.dx.saturating_add(dx);
    pending.dy = pending.dy.saturating_add(dy);
    pending.posted = true;
}

fn start() -> usize {
    if !fervor_core::switch::asked("FERVOR_MOUSE_THREAD").unwrap_or(true) {
        tracing::info!(
            "mouse: read on the game window's thread (FERVOR_MOUSE_THREAD=0); the camera gets the motion the game has read"
        );
        return 0;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("fervor-raw-mouse".into())
        .spawn(move || run(&tx));
    if let Err(error) = spawned {
        tracing::warn!(%error, "mouse: its own thread did not start; read on the game window's thread");
        return 0;
    }
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(window)) => {
            tracing::info!(
                "mouse: read on its own thread as it comes (FERVOR_MOUSE_THREAD=0 reads it on the game window's thread)"
            );
            window
        }
        Ok(Err(what)) => {
            tracing::warn!(
                "mouse: its own thread could not {what}; read on the game window's thread"
            );
            0
        }
        Err(_) => {
            tracing::warn!(
                "mouse: its own thread did not say it was ready within 2 s; read on the game window's thread"
            );
            0
        }
    }
}

/// The thread: a message-only window that the mouse is registered to, and its message loop.
fn run(ready: &std::sync::mpsc::Sender<Result<usize, String>>) {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};

    let class: Vec<u16> = "Message\0".encode_utf16().collect();
    // SAFETY: the system's message-only window class by a NUL-ended name that outlives the call;
    // no parent but HWND_MESSAGE, no menu, no creation data.
    let window = unsafe {
        wm::CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            wm::HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if window.is_null() {
        // SAFETY: reads this thread's last error, set by the failed call above.
        let code = unsafe { GetLastError() };
        let _ = ready.send(Err(format!("make its window (error {code})")));
        return;
    }
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
        usUsage: 0x02,     // HID_USAGE_GENERIC_MOUSE
        // A message-only window is never in the foreground: the packets come whichever
        // window is, and `on_packet` keeps only those that come while one of ours is.
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: window,
    };
    // SAFETY: one device entry on the stack, with its size.
    if unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
        // SAFETY: as above.
        let code = unsafe { GetLastError() };
        // SAFETY: our own window, on the thread that made it.
        unsafe { wm::DestroyWindow(window) };
        let _ = ready.send(Err(format!("register the mouse (error {code})")));
        return;
    }
    // The thread only waits for packets; it runs at once when one comes, though the title
    // keeps every core busy.
    // SAFETY: this thread's own pseudo handle.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let _ = ready.send(Ok(window as usize));

    // SAFETY: a zeroed MSG is a valid value for GetMessageW to fill.
    let mut msg: wm::MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: this thread's own queue, into a local MSG.
        let got = unsafe { wm::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if got == 0 || got == -1 {
            tracing::warn!(
                result = got,
                "mouse: its own thread stopped reading the mouse"
            );
            return;
        }
        if msg.message == wm::WM_INPUT {
            on_packet(msg.lParam);
        }
        // SAFETY: a message this thread's queue just gave; for WM_INPUT the window's
        // procedure (DefWindowProc) lets the packet go.
        unsafe { wm::DispatchMessageW(&msg) };
    }
}

/// One packet: the camera's share now, and the rest added up for the window.
fn on_packet(lparam: isize) {
    let Some((dx, dy)) = super::os_raw_mouse_delta(lparam) else {
        return;
    };
    if dx == 0 && dy == 0 {
        // Buttons and the wheel reach the window as their own messages.
        return;
    }
    // Acquire: pairs with the Release store in `retarget`.
    let target = TARGET.load(Ordering::Acquire);
    if target == 0 || !foreground_is_ours() {
        return;
    }
    if super::owns_capture(target) && !super::right_stick_mouse_active() {
        crate::mousehook::add_motion(dx, dy);
    }
    let post = {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        pending.dx = pending.dx.saturating_add(dx);
        pending.dy = pending.dy.saturating_add(dy);
        !std::mem::replace(&mut pending.posted, true)
    };
    // SAFETY: a plain post to a window handle; a stale one makes it fail.
    if post && unsafe { wm::PostMessageW(target as _, FORWARDED, 0, 0) } == 0 {
        // Not posted (the window is gone, or its queue is full): the next packet tries again.
        PENDING.lock().unwrap_or_else(|e| e.into_inner()).posted = false;
    }
}

/// Whether the window in the foreground is one of this process's, as the mouse was only
/// given to the title's window then.
fn foreground_is_ours() -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    // SAFETY: plain calls; a null or stale window makes the second one return 0.
    unsafe {
        let window = wm::GetForegroundWindow();
        if window.is_null() {
            return false;
        }
        let mut process = 0u32;
        wm::GetWindowThreadProcessId(window, &mut process);
        process == GetCurrentProcessId()
    }
}
