//! The layer's memory thread. For the first minutes of a run it wakes once
//! a minute, at idle priority, and:
//!
//! - pages out the NVIDIA driver's shader cache. The driver maps its cache
//!   files (`NVIDIA\DXCache\*.nvph`) into the process, and every page it
//!   read while pipelines were made stays in the working set, often a
//!   gigabyte or more that Windows counts as in use for the whole session,
//!   though the driver reads it again only to make a pipeline. Each view is
//!   paged out once (`VirtualUnlock` on memory that is not locked moves its
//!   pages to the standby list: still cached, and given back by a soft
//!   fault if the driver reads them again). `LARP_DRIVER_CACHE_TRIM=0` turns
//!   it off, `report` only says what is mapped and resident, a number of
//!   seconds of 2 or more sets the time between wakes;
//! - lets go of the translations' shader code once the title is in play
//!   (`crate::pipeline::shed_code`, `LARP_SHED_DXIL=0` keeps it), from the
//!   second wake on;
//! - logs where the process's memory lies, at the fifth wake and the last.
//!
//! Both the cache views and the memory map come from one walk of the
//! process's address space ([`regions`]): some twenty thousand regions in
//! a quarter of a second, with pauses.

use std::collections::HashMap;
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_FREE, MEM_IMAGE, MEM_MAPPED, MEMORY_BASIC_INFORMATION, PAGE_WRITECOMBINE, VirtualQuery,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetMappedFileNameW, K32GetProcessMemoryInfo, K32QueryWorkingSetEx, PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// Bytes of the title's `XMemAllocDefault` blocks, which come from the
/// process's own allocator (mimalloc) as ours do: told by `larp-hle`.
static TITLE_HEAP: OnceLock<fn() -> usize> = OnceLock::new();

/// Where the memory lines read the bytes of the title's blocks in our
/// allocator from (`larp-hle`'s `xmem`).
pub fn title_heap_from(bytes: fn() -> usize) {
    let _ = TITLE_HEAP.set(bytes);
}

/// Wakes of the thread, which then ends.
const WAKES: u32 = 10;
const PAGE: usize = 4096;
/// A cache view is paged out this much at a time, with a pause between.
const STEP: usize = 64 << 20;
/// Mapped allocations smaller than this are never the driver's cache.
const SMALLEST_VIEW: usize = 4 << 20;

/// What `LARP_DRIVER_CACHE_TRIM` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trim {
    Off,
    /// Say what is mapped and resident; page nothing out.
    Report,
    /// Page out, waking this many seconds apart.
    Every(u64),
}

fn trim_asked(value: Option<&str>) -> Trim {
    match value.map(str::trim) {
        None | Some("" | "1" | "on") => Trim::Every(60),
        Some("0" | "off") => Trim::Off,
        Some("report") => Trim::Report,
        Some(seconds) => seconds.parse().ok().filter(|&n| n >= 2).map_or(Trim::Every(60), Trim::Every),
    }
}

/// Whether a mapped file is the driver's shader cache, by its path as the
/// system names it (`\Device\HarddiskVolumeN\...\NVIDIA\DXCache\x.nvph`).
fn is_driver_cache(path: &str) -> bool {
    path.to_ascii_lowercase().contains("\\nvidia\\dxcache\\")
}

/// Starts the memory thread once, from the host's periodic upkeep, unless
/// it has nothing to do.
pub(crate) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let trim = trim_asked(std::env::var("LARP_DRIVER_CACHE_TRIM").ok().as_deref());
        if trim == Trim::Off && !crate::pipeline::shed_wanted() {
            return;
        }
        if let Err(error) = std::thread::Builder::new().name("larp-memory".into()).spawn(move || run(trim)) {
            tracing::warn!(%error, "the memory thread did not start: the driver's shader cache stays in the working set");
        }
    });
}

fn run(trim: Trim) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_IDLE};
    // SAFETY: this thread's own pseudo-handle. At idle priority its walks
    // never take a processor from the title's threads or the driver's.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE) };
    let every = match trim {
        Trim::Every(seconds) => seconds,
        Trim::Off | Trim::Report => 60,
    };
    // Views paged out, by their start and length.
    let mut paged_out: Vec<(usize, usize)> = Vec::new();
    for wake in 1..=WAKES {
        std::thread::sleep(Duration::from_secs(every));
        if wake >= 2 {
            let before = working_set();
            if crate::pipeline::shed_code_in_play() {
                tracing::info!(
                    "shader code let go: the process's working set {} MB, {} MB after",
                    before >> 20,
                    working_set() >> 20
                );
            }
        }
        let map = wake == 5 || wake == WAKES;
        if trim == Trim::Off && !map {
            continue;
        }
        let started = Instant::now();
        let regions = regions();
        if map {
            memory_kept();
            log_memory_map(&regions, started.elapsed());
        }
        if trim != Trim::Off {
            driver_cache(&regions, trim, &mut paged_out, wake);
        }
    }
}

/// Pages out the driver's cache views not paged out before (`Report`: says
/// how much of each is resident instead), and logs what it did.
fn driver_cache(regions: &[Region], trim: Trim, paged_out: &mut Vec<(usize, usize)>, wake: u32) {
    let started = Instant::now();
    let views = cache_views(regions);
    // A view no longer mapped (or mapped again elsewhere) is forgotten.
    paged_out.retain(|done| views.iter().any(|v| (v.start, v.bytes) == *done));
    let new: Vec<&View> = views.iter().filter(|v| !paged_out.contains(&(v.start, v.bytes))).collect();
    let mapped: usize = views.iter().map(|v| v.bytes).sum();
    let set_before = working_set();
    let done = match trim {
        Trim::Report => {
            let resident: u64 = views.iter().map(|v| resident(v.start, v.bytes)).sum();
            format!("{} MB of them resident (report: nothing paged out)", resident >> 20)
        }
        Trim::Off | Trim::Every(_) => {
            let mut cut_short = 0;
            for view in &new {
                if page_out(view) {
                    paged_out.push((view.start, view.bytes));
                } else {
                    cut_short += 1;
                }
            }
            format!("{} new views paged out, {cut_short} cut short as the memory was no longer that view", new.len() - cut_short)
        }
    };
    tracing::info!(
        "driver shader cache (LARP_DRIVER_CACHE_TRIM), wake {wake} of {WAKES}: {} views of {} MB mapped, {done}; \
         the process's working set {} MB, {} MB after; {} ms",
        views.len(),
        mapped >> 20,
        set_before >> 20,
        working_set() >> 20,
        started.elapsed().as_millis(),
    );
}

/// The process's working set in bytes (one counter, no walk); 0 where the
/// system does not answer.
fn working_set() -> u64 {
    let mut counters = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: this process and a structure of the size it is told.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) } == 0 {
        return 0;
    }
    counters.WorkingSetSize as u64
}

/// One region of the address space that is not free: pages alike in state,
/// type and protection.
#[derive(Clone, Copy)]
struct Region {
    /// The allocation it belongs to (its base).
    allocation: usize,
    start: usize,
    bytes: usize,
    committed: bool,
    /// `MEM_PRIVATE`, `MEM_MAPPED` or `MEM_IMAGE`.
    kind: u32,
    protection: u32,
}

fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: plain data, filled in by the query.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: an out pointer to a structure of the size given.
    (unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } != 0).then_some(info)
}

/// Every region of the process's address space that is not free, in order,
/// with a pause of a millisecond every 512 so the walk stays gentle.
fn regions() -> Vec<Region> {
    let mut regions = Vec::with_capacity(32 << 10);
    let mut at = 0usize;
    while let Some(info) = query(at) {
        if info.State != MEM_FREE {
            regions.push(Region {
                allocation: info.AllocationBase as usize,
                start: info.BaseAddress as usize,
                bytes: info.RegionSize,
                committed: info.State == MEM_COMMIT,
                kind: info.Type,
                protection: info.Protect,
            });
            if regions.len().is_multiple_of(512) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        match (info.BaseAddress as usize).checked_add(info.RegionSize) {
            Some(next) if next > at => at = next,
            _ => break,
        }
    }
    regions
}

/// A mapped view: one allocation of `MEM_MAPPED` regions.
#[derive(Debug, PartialEq, Eq)]
struct View {
    start: usize,
    bytes: usize,
}

/// The mapped allocations among `regions`, whole: the regions of one
/// allocation lie one after another.
fn mapped_allocations(regions: &[Region]) -> Vec<View> {
    let mut views: Vec<View> = Vec::new();
    for r in regions.iter().filter(|r| r.kind == MEM_MAPPED) {
        match views.last_mut() {
            Some(view) if view.start == r.allocation && view.start + view.bytes == r.start => view.bytes += r.bytes,
            _ if r.allocation == r.start => views.push(View { start: r.start, bytes: r.bytes }),
            // A region whose allocation began before the walk saw it.
            _ => {}
        }
    }
    views
}

/// The file a mapped address shows, as the system names it.
fn mapped_file(at: usize) -> Option<String> {
    let mut name = [0u16; 1024];
    // SAFETY: an address of this process; at most `name.len()` characters
    // are written.
    let n = unsafe { K32GetMappedFileNameW(GetCurrentProcess(), at as *const _, name.as_mut_ptr(), name.len() as u32) };
    let n = n as usize;
    (n > 0 && n < name.len()).then(|| String::from_utf16_lossy(&name[..n]))
}

/// The driver's shader cache views among `regions`.
fn cache_views(regions: &[Region]) -> Vec<View> {
    mapped_allocations(regions)
        .into_iter()
        .filter(|v| v.bytes >= SMALLEST_VIEW && mapped_file(v.start).is_some_and(|path| is_driver_cache(&path)))
        .collect()
}

/// Whether the page at `at` still belongs to the mapped view at `start`.
fn in_view(start: usize, at: usize) -> bool {
    query(at).is_some_and(|info| info.Type == MEM_MAPPED && info.AllocationBase as usize == start)
}

/// Pages a view out, [`STEP`] bytes at a time with 2 ms between, each step
/// only while both its ends still lie in that view. False if it stopped
/// early because the view went away.
fn page_out(view: &View) -> bool {
    use windows_sys::Win32::System::Memory::VirtualUnlock;
    let end = view.start + view.bytes;
    let mut at = view.start;
    while at < end {
        let bytes = STEP.min(end - at);
        if !(in_view(view.start, at) && in_view(view.start, at + bytes - 1)) {
            return false;
        }
        // SAFETY: part of a view of this process, checked just above. On
        // memory that is not locked the call fails (ERROR_NOT_LOCKED) having
        // moved the pages out of the working set, which is all it is for.
        unsafe { VirtualUnlock(at as *const _, bytes) };
        at += bytes;
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

/// Asks the system which of `pages` (an address each, the second word for
/// the answer) are in the process's working set, and counts what each
/// stands for (`counts`: an index into `resident` and bytes) by bit 0 of its
/// answer. Empties both lists.
fn count_resident(pages: &mut Vec<[usize; 2]>, counts: &mut Vec<(usize, u64)>, resident: &mut [u64]) {
    // SAFETY: this process; `pages` holds that many entries of two words,
    // address and attributes, as the call reads and fills them.
    let answered = unsafe {
        K32QueryWorkingSetEx(GetCurrentProcess(), pages.as_mut_ptr().cast(), size_of_val(&pages[..]) as u32)
    } != 0;
    if answered {
        for (page, &(index, bytes)) in pages.iter().zip(counts.iter()) {
            if page[1] & 1 != 0 {
                resident[index] += bytes;
            }
        }
    }
    pages.clear();
    counts.clear();
}

/// Bytes of `[start, start + bytes)` in the working set, from one page in
/// sixteen, 4096 pages a question with a millisecond between.
fn resident(start: usize, bytes: usize) -> u64 {
    let mut pages = Vec::with_capacity(4096);
    let mut counts = Vec::with_capacity(4096);
    let mut resident = [0u64];
    let mut offset = 0;
    while offset < bytes {
        pages.push([start + offset, 0]);
        counts.push((0, (16 * PAGE).min(bytes - offset) as u64));
        if pages.len() == 4096 {
            count_resident(&mut pages, &mut counts, &mut resident);
            std::thread::sleep(Duration::from_millis(1));
        }
        offset += 16 * PAGE;
    }
    if !pages.is_empty() {
        count_resident(&mut pages, &mut counts, &mut resident);
    }
    resident[0]
}

/// What the shader table keeps, the working set and the title's blocks in
/// our allocator, in one line.
fn memory_kept() {
    let kept = crate::pipeline::kept();
    let title = TITLE_HEAP.get().map_or(0, |bytes| bytes());
    tracing::info!(
        "memory kept by the shader table: {} shader containers {} MB, {} translations with their code held {} MB; \
         the process's working set {} MB; the title's blocks in our allocator (XMemAllocDefault, inside its 1 GB \
         arenas) {} MB",
        kept[0],
        kept[1] >> 20,
        kept[2],
        kept[3] >> 20,
        working_set() >> 20,
        title >> 20,
    );
}

/// Logs what the process has committed by kind, and how much of each kind
/// is in physical memory (one page in sixteen is asked about), as the
/// diagnostics build's `crate::copystat` does. The kinds tell the title's
/// memory from ours: the title's heaps and page views lie at console
/// addresses (below 1 TiB), what the host allocates far above.
fn log_memory_map(regions: &[Region], walk: Duration) {
    const KINDS: [&str; 10] = [
        "the title's heaps (private, console addresses)",
        "views of the title's pages (mapped, console addresses)",
        "the title's page pool (mapped, 1 GB and more)",
        "process heap segments (private, 15.8 MB each)",
        "windows of title memory and other 4 MiB allocations",
        "write-combined (buffers shared with the card)",
        "other private allocations of 1 MB and more",
        "other private allocations under 1 MB",
        "files and other mappings at host addresses",
        "programs and libraries",
    ];
    /// Console addresses lie below this.
    const HOST: usize = 1 << 40;
    let started = Instant::now();
    // Each allocation's whole size, reserved parts included.
    let mut whole: HashMap<usize, usize> = HashMap::new();
    for r in regions {
        *whole.entry(r.allocation).or_default() += r.bytes;
    }
    let kind = |r: &Region| -> usize {
        let size = whole.get(&r.allocation).copied().unwrap_or(0);
        let console = r.allocation < HOST;
        if r.kind == MEM_IMAGE {
            9
        } else if r.kind == MEM_MAPPED {
            match (console, size >= 1 << 30) {
                (false, _) => 8,
                (true, true) => 2,
                (true, false) => 1,
            }
        } else if console {
            0
        } else if size == 0xfd_0000 {
            3
        } else if size == 4 << 20 {
            4
        } else if r.protection & PAGE_WRITECOMBINE != 0 {
            5
        } else if size >= 1 << 20 {
            6
        } else {
            7
        }
    };
    let mut committed = [0u64; 10];
    let mut present = [0u64; 10];
    let mut pages: Vec<[usize; 2]> = Vec::with_capacity(4096);
    let mut counts: Vec<(usize, u64)> = Vec::with_capacity(4096);
    for r in regions.iter().filter(|r| r.committed) {
        let k = kind(r);
        committed[k] += r.bytes as u64;
        let mut offset = 0;
        while offset < r.bytes {
            pages.push([r.start + offset, 0]);
            counts.push((k, (16 * PAGE).min(r.bytes - offset) as u64));
            if pages.len() == 4096 {
                count_resident(&mut pages, &mut counts, &mut present);
            }
            offset += 16 * PAGE;
        }
    }
    if !pages.is_empty() {
        count_resident(&mut pages, &mut counts, &mut present);
    }
    let text: Vec<String> = (0..KINDS.len())
        .filter(|&k| committed[k] > 0)
        .map(|k| format!("{} {} MB ({} MB in memory)", KINDS[k], committed[k] >> 20, present[k] >> 20))
        .collect();
    tracing::info!(
        "memory map ({} regions, {} ms): {}",
        regions.len(),
        (walk + started.elapsed()).as_millis(),
        text.join("; ")
    );
    // The private allocations the kinds above leave as "other" (and the
    // write-combined ones), grouped by their size, which names their owners
    // (the pipeline library's file to the byte, a snapshot buffer of a
    // title heap's size, the driver's blocks).
    let mut by_allocation: HashMap<usize, (usize, u64)> = HashMap::new();
    for r in regions.iter().filter(|r| r.committed) {
        let k = kind(r);
        if k == 5 || k == 6 {
            by_allocation.entry(r.allocation).or_insert((k, 0)).1 += r.bytes as u64;
        }
    }
    let mut groups: HashMap<(usize, usize), (u64, u64)> = HashMap::new();
    for (base, &(k, bytes)) in &by_allocation {
        let group = groups.entry((k, whole.get(base).copied().unwrap_or(0))).or_default();
        group.0 += 1;
        group.1 += bytes;
    }
    let mut groups: Vec<((usize, usize), (u64, u64))> = groups.into_iter().collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.1.1));
    let biggest: Vec<String> = groups
        .iter()
        .take(20)
        .map(|&((k, size), (n, bytes))| {
            format!(
                "{n} of {:.2} MB{}: {} MB",
                size as f64 / (1 << 20) as f64,
                if k == 5 { " write-combined" } else { "" },
                bytes >> 20
            )
        })
        .collect();
    tracing::info!(
        "memory map, other private allocations by size, the {} biggest groups of {} (committed): {}",
        biggest.len(),
        groups.len(),
        biggest.join("; ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_driver_cache() {
        assert!(is_driver_cache(r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DXCache\408da91c99a368bd.nvph"));
        assert!(is_driver_cache(r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DxCache\0002a91c.nvph"));
        assert!(!is_driver_cache(r"\Device\HarddiskVolume3\Users\x\AppData\Local\D3DSCache\31ef\a.dxcache-shm"));
    }

    #[test]
    fn the_switch_reads_off_report_and_seconds() {
        assert_eq!(trim_asked(None), Trim::Every(60));
        assert_eq!(trim_asked(Some("1")), Trim::Every(60));
        assert_eq!(trim_asked(Some(" off ")), Trim::Off);
        assert_eq!(trim_asked(Some("0")), Trim::Off);
        assert_eq!(trim_asked(Some("report")), Trim::Report);
        assert_eq!(trim_asked(Some("30")), Trim::Every(30));
        assert_eq!(trim_asked(Some("1.5")), Trim::Every(60));
    }

    #[test]
    fn a_mapped_allocation_is_its_regions_together() {
        let region = |allocation, start, bytes, kind| Region { allocation, start, bytes, committed: true, kind, protection: 0 };
        let regions = [
            region(0x1000_0000, 0x1000_0000, 0x1000, MEM_MAPPED),
            region(0x1000_0000, 0x1000_1000, 0x7f_f000, MEM_MAPPED),
            region(0x2000_0000, 0x2000_0000, 0x10_0000, MEM_IMAGE),
            // Begun before the walk saw it: left out.
            region(0x3000_0000, 0x3000_2000, 0x1000, MEM_MAPPED),
            region(0x4000_0000, 0x4000_0000, 0x40_0000, MEM_MAPPED),
        ];
        assert_eq!(
            mapped_allocations(&regions),
            [View { start: 0x1000_0000, bytes: 0x80_0000 }, View { start: 0x4000_0000, bytes: 0x40_0000 }]
        );
    }
}
