//! What the F9 card says of the PC, read on the painting thread: the processor's name and each of
//! its cores' load, the game's share of the processor and its memory, the system's memory, the
//! card's name and its memory by the layer's pools. Each figure is a counter the system keeps (no
//! walk of the working set, nothing on the present thread).

use std::time::Instant;

/// The PC's figures at one paint.
#[derive(Clone, Default)]
pub(super) struct Machine {
    /// The processor's name, short ("Intel Core i7-14700HX"), if the processor says it.
    pub cpu: Option<String>,
    /// Each logical processor's load since the last reading, 0 to 1, smoothed.
    pub cores: Vec<f32>,
    /// The game's share of the whole processor since the last reading, percent.
    pub game_cpu: Option<f32>,
    /// The game's working set, and the system's memory in use and installed, bytes.
    pub game_ram: u64,
    pub ram: Option<(u64, u64)>,
    /// The card's name, short ("GeForce RTX 5070 Laptop GPU").
    pub gpu: Option<String>,
    /// The card's own memory: the system's budget for the game and what it uses (bytes), and
    /// the layer's pools on the card, largest first, with the free room of its heaps.
    pub vram: Option<(u64, u64)>,
    pub pools: Vec<(crate::hostmem::Pool, u64)>,
    pub heaps_free: u64,
}

/// What the readings are taken against: the last reading's counters.
pub(super) struct Sampler {
    cpu: Option<String>,
    /// Each logical processor's idle and whole time at the last reading (100 ns units).
    cores: Vec<(i64, i64)>,
    load: Vec<f32>,
    /// The game's processor time (µs) and when it was read.
    game: Option<(Instant, u64)>,
}

impl Sampler {
    pub fn new() -> Sampler {
        Sampler {
            cpu: cpu_name().map(|n| short_cpu(&n)),
            cores: Vec::new(),
            load: Vec::new(),
            game: None,
        }
    }

    /// The figures now.
    pub fn read(&mut self) -> Machine {
        let now_cores = core_times();
        if now_cores.len() != self.cores.len() {
            self.load = vec![0.0; now_cores.len()];
        } else {
            for ((load, &before), &now) in self.load.iter_mut().zip(&self.cores).zip(&now_cores) {
                if let Some(busy) = core_load(before, now) {
                    // (Read four times a second: half of each reading, so a core's bar does not
                    // flicker with every scheduling tick.)
                    *load = 0.5 * *load + 0.5 * busy;
                }
            }
        }
        self.cores = now_cores;
        let at = Instant::now();
        let used = process_cpu_us();
        let logical = self.load.len().max(1);
        let game_cpu = self.game.replace((at, used)).and_then(|(then, before)| {
            game_share(used.saturating_sub(before), at.duration_since(then).as_micros() as u64, logical)
        });
        let account = crate::hostmem::now();
        let place = crate::hostmem::Place::Card;
        Machine {
            cpu: self.cpu.clone(),
            cores: self.load.clone(),
            game_cpu,
            game_ram: working_set(),
            ram: crate::host::physical_memory()
                .map(|m| (m.total_bytes.saturating_sub(m.available_bytes), m.total_bytes)),
            gpu: crate::host::card_name().map(short_gpu),
            vram: crate::host::host_if_made()
                .and_then(|h| h.video_memory_groups())
                .map(|g| (g[0][0], g[0][1])),
            pools: account.largest(place),
            heaps_free: account.free[place as usize],
        }
    }
}

/// A logical processor's load between two readings of its (idle, whole) time: the whole counts
/// the idle time too. None when no time passed.
fn core_load((idle0, whole0): (i64, i64), (idle1, whole1): (i64, i64)) -> Option<f32> {
    let whole = whole1.checked_sub(whole0).filter(|&w| w > 0)?;
    let idle = idle1.saturating_sub(idle0).clamp(0, whole);
    Some(1.0 - idle as f32 / whole as f32)
}

/// The game's share of the whole processor, percent: `used` µs of processor time over `wall` µs
/// on `logical` logical processors.
fn game_share(used: u64, wall: u64, logical: usize) -> Option<f32> {
    (wall > 0).then(|| (used as f64 * 100.0 / (wall as f64 * logical as f64)).clamp(0.0, 100.0) as f32)
}

/// Each logical processor's (idle, whole) time so far, 100 ns units: kernel time counts idle
/// time, so the whole is kernel and user. Those of the thread's processor group (up to 64).
fn core_times() -> Vec<(i64, i64)> {
    use windows_sys::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessorPerformanceInformation,
    };
    use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;
    // (The layout the system fills: three times, two reserved ones and a count, 48 bytes.)
    const _: () = assert!(size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>() == 48);
    let mut each = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); 64];
    let size = size_of_val(each.as_slice()) as u32;
    let mut returned = 0u32;
    // SAFETY: a buffer of `size` writable bytes of the structure the class fills, and its
    // length; the count it wrote back.
    let status = unsafe {
        NtQuerySystemInformation(
            SystemProcessorPerformanceInformation,
            each.as_mut_ptr().cast(),
            size,
            &mut returned,
        )
    };
    if status < 0 {
        return Vec::new();
    }
    let n = (returned as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>()).min(each.len());
    each[..n]
        .iter()
        .map(|p| (p.IdleTime, p.KernelTime.saturating_add(p.UserTime)))
        .collect()
}

/// The game's processor time so far (user and kernel), µs.
fn process_cpu_us() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: our own process and four valid out pointers.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) };
    let micros = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) / 10;
    micros(kernel) + micros(user)
}

/// The game's working set: its memory in the PC's physical memory (a counter, no walk).
fn working_set() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.WorkingSetSize as u64
}

/// The processor's brand string, as it gives it.
fn cpu_name() -> Option<String> {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        if __cpuid(0x8000_0000).eax < 0x8000_0004 {
            return None;
        }
        let mut bytes = Vec::with_capacity(48);
        for leaf in 0x8000_0002u32..=0x8000_0004 {
            let r = __cpuid(leaf);
            for word in [r.eax, r.ebx, r.ecx, r.edx] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        let name = String::from_utf8_lossy(&bytes[..end]).trim().to_owned();
        (!name.is_empty()).then_some(name)
    }
    #[cfg(not(target_arch = "x86_64"))]
    None
}

/// A processor's name without its marks and clock: "Intel(R) Core(TM) i7-14700HX" as "Intel Core
/// i7-14700HX", "AMD Ryzen 7 7840HS w/ Radeon 780M Graphics" as "AMD Ryzen 7 7840HS".
fn short_cpu(name: &str) -> String {
    let mut s = name.replace("(R)", "").replace("(r)", "").replace("(TM)", "").replace("(tm)", "");
    for cut in [" w/ ", " with ", " @ "] {
        if let Some(at) = s.find(cut) {
            s.truncate(at);
        }
    }
    let words: Vec<&str> = s
        .split_whitespace()
        .filter(|w| !matches!(*w, "CPU" | "Processor") && !w.ends_with("-Core"))
        .collect();
    words.join(" ")
}

/// A card's name without its maker's: "NVIDIA GeForce RTX 5070 Laptop GPU" as "GeForce RTX 5070
/// Laptop GPU".
fn short_gpu(name: &str) -> String {
    name.trim().strip_prefix("NVIDIA ").unwrap_or(name.trim()).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_core_s_load_is_its_busy_share_of_the_time_between_readings() {
        assert_eq!(core_load((100, 1000), (150, 1100)), Some(0.5));
        assert_eq!(core_load((100, 1000), (200, 1100)), Some(0.0));
        assert_eq!(core_load((100, 1000), (100, 1100)), Some(1.0));
        // No time passed, or a counter went back: no reading.
        assert_eq!(core_load((100, 1000), (100, 1000)), None);
        assert_eq!(core_load((100, 1000), (90, 900)), None);
        // More idle than time (counters read apart): an idle core, not a negative load.
        assert_eq!(core_load((100, 1000), (400, 1100)), Some(0.0));
    }

    #[test]
    fn the_game_s_share_is_of_every_logical_processor() {
        assert_eq!(game_share(500_000, 1_000_000, 1), Some(50.0));
        assert_eq!(game_share(4_000_000, 1_000_000, 8), Some(50.0));
        assert_eq!(game_share(9_000_000, 1_000_000, 8), Some(100.0));
        assert_eq!(game_share(1, 0, 8), None);
    }

    #[test]
    fn names_lose_their_marks_and_clocks() {
        assert_eq!(short_cpu("Intel(R) Core(TM) i7-14700HX"), "Intel Core i7-14700HX");
        assert_eq!(short_cpu("Intel(R) Core(TM) Ultra 9 275HX"), "Intel Core Ultra 9 275HX");
        assert_eq!(short_cpu("Intel(R) Core(TM) i5-8400 CPU @ 2.80GHz"), "Intel Core i5-8400");
        assert_eq!(short_cpu("AMD Ryzen 7 7840HS w/ Radeon 780M Graphics"), "AMD Ryzen 7 7840HS");
        assert_eq!(short_cpu("AMD Ryzen 9 7950X 16-Core Processor"), "AMD Ryzen 9 7950X");
        assert_eq!(short_gpu("NVIDIA GeForce RTX 5070 Laptop GPU"), "GeForce RTX 5070 Laptop GPU");
        assert_eq!(short_gpu("AMD Radeon RX 7800 XT"), "AMD Radeon RX 7800 XT");
    }

    #[test]
    fn the_pc_is_read() {
        let mut s = Sampler::new();
        let first = s.read();
        assert!(!first.cores.is_empty());
        assert!(first.game_cpu.is_none());
        std::thread::sleep(std::time::Duration::from_millis(30));
        let second = s.read();
        assert_eq!(second.cores.len(), first.cores.len());
        assert!(second.cores.iter().all(|l| (0.0..=1.0).contains(l)));
        assert!(second.game_ram > 0);
    }
}
