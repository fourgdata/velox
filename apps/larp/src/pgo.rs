//! The training build for profile-guided optimization (`--features
//! pgo-train`, compiled with `-Cprofile-generate`): it writes the counts
//! LLVM's instrumentation keeps while the game is played, for the next
//! build to be optimized by (`-Cprofile-use`).
//!
//! The profiler runtime writes them only at a normal exit, and the title
//! ends the process with `TerminateProcess`. So they are written here every
//! half minute, and once more when the title's orderly shutdown begins.
//! `LLVM_PROFILE_FILE` names the file (`%p` is the process id); each write
//! replaces the last with every count so far.

use std::time::Duration;

unsafe extern "C" {
    /// The profiler runtime's writer (compiler-rt, `InstrProfiling.h`):
    /// zero when the file was written.
    fn __llvm_profile_write_file() -> std::ffi::c_int;
}

fn write() {
    // SAFETY: the runtime's own entry point, linked by `-Cprofile-generate`.
    // Other threads go on adding to the counts it reads, which at most
    // leaves one of them a step behind.
    if unsafe { __llvm_profile_write_file() } != 0 {
        tracing::warn!("pgo: the profile was not written (LLVM_PROFILE_FILE names a folder that must exist)");
    }
}

/// Starts the writes, for a run that executes the title.
pub fn start() {
    #[cfg(windows)]
    larp_hle::modules::lifecycle::on_orderly_shutdown(Box::new(write));
    let writer = std::thread::Builder::new().name("larp-pgo".into()).spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(30));
            write();
        }
    });
    match writer {
        Ok(_) => tracing::info!("pgo: training build; the profile is written every 30 s to LLVM_PROFILE_FILE"),
        Err(error) => tracing::warn!(%error, "pgo: the profile writer did not start"),
    }
}
