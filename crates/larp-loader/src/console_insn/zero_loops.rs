//! The title's `clzero` zeroing loops done natively, found when the image is
//! mapped.
//!
//! On a host without `clzero` (every Intel processor) each run of the
//! title's zeroing loop (`clzero`, `add rax, 40h`, `cmp rax, limit`, `jb`
//! back) is an illegal-instruction exception that [`super::emulate`] does
//! whole, and the title runs the loop all through a frame. Here every such
//! loop in the image's executable sections becomes a `call` to a thunk of
//! plain stores (one thunk per limit register), before any title code runs,
//! so the loop raises no exception at all.
//!
//! A thunk is a leaf: it moves no stack pointer and calls nothing, so a stack
//! walk inside one finds the title's frame by the return address at `rsp`,
//! as for any leaf without unwind data. It keeps the loop's meaning: the
//! line `rax` falls in is zeroed, `rax` steps by 64 until it is not below
//! the limit, and the flags are those of the last compare. Only a start
//! aligned to a line takes the stores; any other runs the original loop in
//! the thunk, which faults and is emulated as before.
//!
//! Adapted from VODKA (skuza-oss/vodka, GPL-3.0-or-later), after
//! `larpcity/larp#4648`. `LARP_PATCH_CLZERO=0` leaves the loops to be
//! emulated; `LARP_CLZERO_STATS=1` counts the thunks' runs and logs them
//! every 10 s.

use super::{Op, WINDOW, classify};

/// Bytes of the thunk block one thunk takes; thunk `r` (the limit register's
/// number) starts at `r * ZERO_THUNK_SIZE`.
pub(super) const ZERO_THUNK_SIZE: usize = 128;
/// Where the counters' page starts in a block made with them.
pub(super) const THUNK_STATS_PAGE_OFFSET: usize = 4096;
/// The counter of aligned starts in the counters' page.
pub(super) const THUNK_ALIGNED_HITS_OFFSET: usize = 0;
/// The counter of unaligned starts (left to the emulation).
pub(super) const THUNK_UNALIGNED_FALLBACKS_OFFSET: usize = 64;
/// `IMAGE_SCN_MEM_EXECUTE`.
#[cfg(windows)]
const SCN_MEM_EXECUTE: u32 = 0x2000_0000;

/// NOPs filling `buf`, the longest first.
pub(super) fn fill_nops(mut buf: &mut [u8]) {
    const NOPS: [&[u8]; 9] = [
        &[0x90],
        &[0x66, 0x90],
        &[0x0F, 0x1F, 0x00],
        &[0x0F, 0x1F, 0x40, 0x00],
        &[0x0F, 0x1F, 0x44, 0x00, 0x00],
        &[0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
        &[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00],
        &[0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
        &[0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    ];
    while !buf.is_empty() {
        let n = buf.len().min(NOPS.len());
        buf[..n].copy_from_slice(NOPS[n - 1]);
        buf = &mut buf[n..];
    }
}

/// `lock inc qword [rip + disp32]` of the counter at `counter_off` in the
/// block, appended to the thunk at `thunk_offset`.
fn emit_lock_inc_rip(code: &mut Vec<u8>, thunk_offset: usize, counter_off: usize) {
    let next_rip = thunk_offset + code.len() + 8;
    let disp = i32::try_from(counter_off as i64 - next_rip as i64)
        .expect("clzero thunk counter within rip-rel32 reach");
    code.extend_from_slice(&[0xF0, 0x48, 0xFF, 0x05]);
    code.extend_from_slice(&disp.to_le_bytes());
}

/// The thunk for a zeroing loop whose limit is in register `limit` (not
/// `rax` or `rsp`), placed at `thunk_offset` in the block; with
/// `stats_page_offset`, it counts its runs there.
pub(super) fn build_zero_loop_thunk(
    limit: u8,
    thunk_offset: usize,
    stats_page_offset: Option<usize>,
) -> Vec<u8> {
    debug_assert!(limit != 0 && limit != 4 && limit < 16);
    let cmp_rex = 0x48u8 | ((limit >> 3) << 2);
    let cmp_modrm = 0xC0u8 | ((limit & 7) << 3);

    let mut code = Vec::with_capacity(112);
    // test al, 3Fh; jnz .unaligned
    code.extend_from_slice(&[0xA8, 0x3F, 0x75, 0x00]);
    let jnz_disp_at = code.len() - 1;

    if let Some(stats_off) = stats_page_offset {
        emit_lock_inc_rip(
            &mut code,
            thunk_offset,
            stats_off + THUNK_ALIGNED_HITS_OFFSET,
        );
    }

    // .aligned: mov qword [rax + 8k], 0 for the line's eight quadwords;
    // add rax, 40h; cmp rax, limit; jb .aligned; ret
    let aligned_start = code.len();
    code.extend_from_slice(&[0x48, 0xC7, 0x00, 0, 0, 0, 0]);
    for off in [8u8, 16, 24, 32, 40, 48, 56] {
        code.extend_from_slice(&[0x48, 0xC7, 0x40, off, 0, 0, 0, 0]);
    }
    code.extend_from_slice(&[0x48, 0x83, 0xC0, 0x40]);
    code.extend_from_slice(&[cmp_rex, 0x39, cmp_modrm]);
    let aligned_rel = (aligned_start as isize) - ((code.len() as isize) + 2);
    code.extend_from_slice(&[0x72, aligned_rel as i8 as u8]);
    code.push(0xC3);

    // .unaligned: the title's own loop, emulated as before; ret
    let unaligned_entry = code.len();
    let jnz_rel = (unaligned_entry as isize) - ((jnz_disp_at as isize) + 1);
    code[jnz_disp_at] = jnz_rel as i8 as u8;
    if let Some(stats_off) = stats_page_offset {
        emit_lock_inc_rip(
            &mut code,
            thunk_offset,
            stats_off + THUNK_UNALIGNED_FALLBACKS_OFFSET,
        );
    }
    let unaligned_loop_start = code.len();
    code.extend_from_slice(&[0x0F, 0x01, 0xFC]);
    code.extend_from_slice(&[0x48, 0x83, 0xC0, 0x40]);
    code.extend_from_slice(&[cmp_rex, 0x39, cmp_modrm]);
    let unaligned_rel = (unaligned_loop_start as isize) - ((code.len() as isize) + 2);
    code.extend_from_slice(&[0x72, unaligned_rel as i8 as u8]);
    code.push(0xC3);

    debug_assert!(code.len() <= ZERO_THUNK_SIZE);
    code
}

/// The zeroing loops in `code` (mapped at `at`): each one's offset, length
/// and limit register. A `clzero` with an address-size prefix (EAX's
/// address) is left alone, as is a loop whose limit is `rax` or `rsp`.
pub(super) fn find_zero_loops(code: &[u8], at: usize) -> Vec<(usize, usize, u8)> {
    let mut sites = Vec::new();
    let mut i = 0;
    while i + 12 <= code.len() {
        if code[i] == 0x0F && code[i + 1] == 0x01 && code[i + 2] == 0xFC {
            if i > 0 && code[i - 1] == 0x67 {
                i += 3;
                continue;
            }
            let end = (i + WINDOW).min(code.len());
            let ip = (at + i) as u64;
            let decoded = classify(&code[i..end], ip);
            if let Some(Op::ZeroLoop { limit }) = decoded.op {
                let len = (decoded.next - ip) as usize;
                if limit != 0 && limit != 4 && limit < 16 && len >= 5 && i + len <= code.len() {
                    sites.push((i, len, limit as u8));
                    i += len;
                    continue;
                }
            }
        }
        i += 1;
    }
    sites
}

/// Writes over each site in `code` (mapped at `at`) a `call` to its limit
/// register's thunk in the block at `thunks`, NOPs after it.
pub(super) fn patch_zero_loop_sites(
    code: &mut [u8],
    at: usize,
    thunks: usize,
    sites: &[(usize, usize, u8)],
) -> anyhow::Result<usize> {
    for &(off, len, limit) in sites {
        let target = thunks + usize::from(limit) * ZERO_THUNK_SIZE;
        let rel = target as i64 - (at + off + 5) as i64;
        let Ok(rel) = i32::try_from(rel) else {
            anyhow::bail!("clzero thunk out of rel32 reach");
        };
        code[off] = 0xE8;
        code[off + 1..off + 5].copy_from_slice(&rel.to_le_bytes());
        fill_nops(&mut code[off + 5..off + len]);
    }
    Ok(sites.len())
}

#[cfg(windows)]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[cfg(windows)]
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{
    PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualProtect,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The counters' pages of the blocks made with them.
#[cfg(windows)]
static THUNK_STATS_PAGES: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// Runs of the thunks from an aligned start, and from an unaligned one
/// (left to the emulation), when the counters are on; else `(0, 0)`.
#[cfg(windows)]
pub(crate) fn clzero_thunk_stats() -> (u64, u64) {
    let pages = THUNK_STATS_PAGES.lock().unwrap_or_else(|e| e.into_inner());
    let mut aligned = 0u64;
    let mut unaligned = 0u64;
    for &page in pages.iter() {
        // SAFETY: a counters' page this module made and leaked; the
        // counters are aligned quadwords the thunks add to atomically.
        unsafe {
            aligned = aligned.saturating_add(
                AtomicU64::from_ptr((page + THUNK_ALIGNED_HITS_OFFSET) as *mut u64).load(Relaxed),
            );
            unaligned = unaligned.saturating_add(
                AtomicU64::from_ptr((page + THUNK_UNALIGNED_FALLBACKS_OFFSET) as *mut u64)
                    .load(Relaxed),
            );
        }
    }
    (aligned, unaligned)
}

/// Whether the host has `clzero` (CPUID 8000_0008h EBX bit 0).
#[cfg(windows)]
fn host_has_clzero() -> bool {
    let max_ext = std::arch::x86_64::__cpuid(0x8000_0000).eax;
    if max_ext < 0x8000_0008 {
        return false;
    }
    std::arch::x86_64::__cpuid(0x8000_0008).ebx & 1 != 0
}

/// `LARP_PATCH_CLZERO`: on unless `0` or `off`.
#[cfg(windows)]
fn patch_enabled() -> bool {
    std::env::var_os("LARP_PATCH_CLZERO")
        .and_then(|v| v.into_string().ok())
        .is_none_or(|v| {
            let v = v.trim();
            v != "0" && !v.eq_ignore_ascii_case("off")
        })
}

/// `LARP_CLZERO_STATS`: off unless `1`, `on`, `true` or `yes`.
#[cfg(windows)]
fn stats_enabled() -> bool {
    std::env::var_os("LARP_CLZERO_STATS")
        .and_then(|v| v.into_string().ok())
        .is_some_and(|v| {
            let v = v.trim();
            v == "1"
                || v.eq_ignore_ascii_case("on")
                || v.eq_ignore_ascii_case("true")
                || v.eq_ignore_ascii_case("yes")
        })
}

#[cfg(windows)]
fn start_stats_reporter() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("clzero-stats".into())
            .spawn(|| {
                let mut last = (0u64, 0u64, 0u64);
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(10));
                    let (aligned, unaligned) = clzero_thunk_stats();
                    let emulated = super::EMULATED.load(Relaxed);
                    if (aligned, unaligned, emulated) == last {
                        continue;
                    }
                    last = (aligned, unaligned, emulated);
                    tracing::info!(
                        aligned_hits = aligned,
                        unaligned_fallbacks = unaligned,
                        exceptions_emulated = emulated,
                        "clzero thunk stats"
                    );
                }
            });
    });
}

/// Writes the thunks (and, with `with_stats`, zeroes the counters' page
/// after them) into `block`, then makes the thunks' page executable.
#[cfg(windows)]
pub(super) fn emit_zero_thunks(block: *mut u8, with_stats: bool) -> anyhow::Result<usize> {
    let stats_off = with_stats.then_some(THUNK_STATS_PAGE_OFFSET);
    // SAFETY: `block` is a fresh writable allocation of 4096 bytes, 8192
    // with the counters.
    unsafe {
        std::ptr::write_bytes(block, 0xCC, 4096);
        if with_stats {
            std::ptr::write_bytes(block.add(THUNK_STATS_PAGE_OFFSET), 0, 4096);
        }
    }
    for reg in 1..16u8 {
        if reg == 4 {
            continue;
        }
        let thunk_offset = usize::from(reg) * ZERO_THUNK_SIZE;
        let code = build_zero_loop_thunk(reg, thunk_offset, stats_off);
        // SAFETY: the thunk fits its slot of the block's first page.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), block.add(thunk_offset), code.len())
        };
    }
    let mut old = 0;
    // SAFETY: the block's first page, which this module owns.
    if unsafe { VirtualProtect(block as _, 4096, PAGE_EXECUTE_READ, &mut old) } == 0 {
        anyhow::bail!(
            "VirtualProtect(clzero thunks) failed: {}",
            std::io::Error::last_os_error()
        );
    }
    // SAFETY: as above.
    unsafe { FlushInstructionCache(GetCurrentProcess(), block as _, 4096) };
    Ok(block as usize)
}

/// On a host without `clzero`, makes every zeroing loop in the executable
/// sections of the image just mapped at `base` a call to a native thunk.
/// Returns the loops patched.
///
/// # Safety
/// `base` is the mapped image `info` describes, and no title code runs in
/// it yet.
#[cfg(windows)]
pub(crate) unsafe fn patch_clzero_loops(
    base: usize,
    info: &larp_pe::ImageInfo,
) -> anyhow::Result<usize> {
    if host_has_clzero() {
        return Ok(0);
    }
    if !patch_enabled() {
        tracing::info!("clzero: zeroing loops emulated at each run (LARP_PATCH_CLZERO=0)");
        return Ok(0);
    }
    let mut section_sites: Vec<(usize, usize, Vec<(usize, usize, u8)>)> = Vec::new();
    for section in info
        .sections
        .iter()
        .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
    {
        let start = base + section.rva as usize;
        let len = section.virtual_size as usize;
        if len < 12 {
            continue;
        }
        // SAFETY: a section of the image just mapped, readable.
        let code = unsafe { std::slice::from_raw_parts(start as *const u8, len) };
        let sites = find_zero_loops(code, start);
        if !sites.is_empty() {
            section_sites.push((start, len, sites));
        }
    }
    if section_sites.is_empty() {
        return Ok(0);
    }
    let with_stats = stats_enabled();
    let block_len = if with_stats { 8192 } else { 4096 };
    let block = crate::tls::near_block(base, info.size_of_image as usize, block_len)?;
    let thunks = emit_zero_thunks(block, with_stats)?;
    if with_stats {
        THUNK_STATS_PAGES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(thunks + THUNK_STATS_PAGE_OFFSET);
        start_stats_reporter();
    }
    let mut patched = 0;
    for (start, len, sites) in section_sites {
        let mut old = 0;
        // SAFETY: the section's own pages, given their protection back below.
        if unsafe { VirtualProtect(start as _, len, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
            anyhow::bail!(
                "VirtualProtect(clzero code) failed: {}",
                std::io::Error::last_os_error()
            );
        }
        // SAFETY: writable now, and no title code runs yet.
        let code = unsafe { std::slice::from_raw_parts_mut(start as *mut u8, len) };
        let res = patch_zero_loop_sites(code, start, thunks, &sites);
        // SAFETY: as above.
        unsafe {
            VirtualProtect(start as _, len, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), start as _, len);
        }
        patched += res?;
    }
    tracing::info!(
        patched,
        stats = with_stats,
        "clzero: zeroing loops made native calls (LARP_PATCH_CLZERO=0 emulates them)"
    );
    Ok(patched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Code, Decoder, DecoderError, DecoderOptions};

    #[test]
    fn thunks_decode_cleanly_for_all_limit_registers() {
        for with_stats in [false, true] {
            let stats_off = with_stats.then_some(THUNK_STATS_PAGE_OFFSET);
            for reg in 1..16u8 {
                if reg == 4 {
                    continue;
                }
                let thunk_offset = usize::from(reg) * ZERO_THUNK_SIZE;
                let bytes = build_zero_loop_thunk(reg, thunk_offset, stats_off);
                assert!(bytes.len() <= ZERO_THUNK_SIZE);
                let base_ip = 0x10_0000u64;
                let mut dec = Decoder::with_ip(
                    64,
                    &bytes,
                    base_ip + thunk_offset as u64,
                    DecoderOptions::NONE,
                );
                let mut inc_targets = Vec::new();
                while dec.can_decode() {
                    let ins = dec.decode();
                    assert_ne!(
                        dec.last_error(),
                        DecoderError::InvalidInstruction,
                        "reg={reg}"
                    );
                    if ins.code() == Code::Inc_rm64 && ins.has_lock_prefix() {
                        inc_targets.push(ins.ip_rel_memory_address() - base_ip);
                    }
                }
                if with_stats {
                    assert_eq!(
                        inc_targets,
                        vec![
                            (THUNK_STATS_PAGE_OFFSET + THUNK_ALIGNED_HITS_OFFSET) as u64,
                            (THUNK_STATS_PAGE_OFFSET + THUNK_UNALIGNED_FALLBACKS_OFFSET) as u64,
                        ],
                        "reg={reg} stats counter targets"
                    );
                } else {
                    assert!(inc_targets.is_empty());
                }
                // The fallback is the title's own loop, which the emulation knows.
                let clzero_pos = bytes
                    .windows(3)
                    .position(|w| w == [0x0F, 0x01, 0xFC])
                    .expect("unaligned clzero loop present");
                let d = classify(&bytes[clzero_pos..], 0x1000 + clzero_pos as u64);
                assert_eq!(
                    d.op,
                    Some(Op::ZeroLoop {
                        limit: usize::from(reg)
                    })
                );
            }
        }
    }

    #[test]
    fn finds_and_patches_a_loop_and_skips_clzerod() {
        let loop_bytes: [u8; 12] = [
            0x0F, 0x01, 0xFC, // clzero
            0x48, 0x83, 0xC0, 0x40, // add rax, 40h
            0x48, 0x39, 0xD0, // cmp rax, rdx
            0x72, 0xF4, // jb back to the clzero
        ];
        let mut buf = vec![0x90u8; 64];
        buf[4] = 0x67;
        buf[5..17].copy_from_slice(&loop_bytes);
        buf[24..36].copy_from_slice(&loop_bytes);

        let at = 0x0000_7FF6_8000_0000usize;
        let thunks = 0x0000_7FF6_8010_0000usize;
        let sites = find_zero_loops(&buf, at);
        assert_eq!(sites, vec![(24, 12, 2)]);

        let count = patch_zero_loop_sites(&mut buf, at, thunks, &sites).unwrap();
        assert_eq!(count, 1);
        assert_eq!(buf[24], 0xE8);
        let expected_rel = (thunks + 2 * ZERO_THUNK_SIZE) as i64 - (at + 24 + 5) as i64;
        assert_eq!(
            &buf[25..29],
            &i32::try_from(expected_rel).unwrap().to_le_bytes()
        );
        assert_eq!(&buf[29..36], &[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(&buf[5..17], &loop_bytes);
    }

    #[test]
    fn a_clzero_without_the_loop_is_left_alone() {
        // clzero; ret
        let mut buf = vec![0x90u8; 32];
        buf[8..11].copy_from_slice(&[0x0F, 0x01, 0xFC]);
        buf[11] = 0xC3;
        assert!(find_zero_loops(&buf, 0x1_0000).is_empty());
    }

    #[test]
    fn nops_fill_exactly() {
        for n in 0..40 {
            let mut buf = vec![0xCCu8; n];
            fill_nops(&mut buf);
            let mut dec = Decoder::with_ip(64, &buf, 0, DecoderOptions::NONE);
            let mut len = 0;
            while dec.can_decode() {
                let ins = dec.decode();
                assert!(ins.mnemonic() == iced_x86::Mnemonic::Nop, "n={n}");
                len += ins.len();
            }
            assert_eq!(len, n);
        }
    }

    /// Runs a thunk on this processor: the aligned path is plain stores.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn a_thunk_zeroes_an_aligned_range_and_keeps_the_registers() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };
        // SAFETY: a fresh page for the thunks, freed at the end.
        let page = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        } as *mut u8;
        assert!(!page.is_null());
        let base = emit_zero_thunks(page, false).unwrap();
        #[repr(C, align(64))]
        struct AlignedBuf([u8; 64 * 7]);
        let mut buf = AlignedBuf([0xA5; 64 * 7]);
        let start = buf.0.as_mut_ptr().wrapping_add(64) as u64;
        let limit = buf.0.as_mut_ptr().wrapping_add(64 * 6) as u64;
        let thunk_addr = base + 2 * ZERO_THUNK_SIZE;
        let end_rax: u64;
        let out_rdx: u64;
        let out_r8: u64;
        let zf_set: u8;
        // SAFETY: the thunk writes only [start, limit) of `buf` and returns.
        unsafe {
            std::arch::asm!(
                "call {thunk}",
                "sete cl",
                thunk = in(reg) thunk_addr,
                inout("rax") start => end_rax,
                inout("rdx") limit => out_rdx,
                inout("r8") 0x1234_5678_9ABC_DEF0u64 => out_r8,
                out("cl") zf_set,
            );
        }
        assert_eq!(end_rax, limit);
        assert_eq!(out_rdx, limit);
        assert_eq!(out_r8, 0x1234_5678_9ABC_DEF0);
        assert_eq!(
            zf_set, 1,
            "the last cmp rax, rdx sets ZF when they are equal"
        );
        assert!(buf.0[..64].iter().all(|&b| b == 0xA5));
        assert!(buf.0[64..64 * 6].iter().all(|&b| b == 0));
        assert!(buf.0[64 * 6..].iter().all(|&b| b == 0xA5));
        // SAFETY: the page allocated above.
        unsafe { VirtualFree(page as _, 0, MEM_RELEASE) };
    }
}
