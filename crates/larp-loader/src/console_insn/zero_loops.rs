//! The title's `clzero` zeroing loops, made calls to native code when the
//! image is mapped.
//!
//! `clzero` zeroes the 64-byte line an address falls in. The console's
//! processor has it and Intel processors do not: there each run of the
//! title's zeroing loop (`clzero`; `add rax, 40h`; `cmp rax, <limit>`; `jb`
//! back to the `clzero`) is an illegal-instruction exception that
//! [`super::emulate`] finishes whole, and the title runs such loops all
//! through a frame. So on a host without it, before any title code runs,
//! each loop in the image's executable sections is overwritten with a
//! `call` to a routine of ours for its limit register, the rest of its
//! bytes NOPs.
//!
//! A routine is a leaf that never moves `rsp`, so a stack walk inside it
//! finds the title's frame from the return address, as in any leaf without
//! unwind data. It does what the loop does: with `rax` at the start of a
//! line, it stores zeroes over the line, adds 64 to `rax` and goes on while
//! `rax` is below the limit, leaving the flags of the last compare. A start
//! inside a line (the instruction zeroes the whole line, before the start
//! too) runs the original loop instead, whose exception is emulated as
//! before. `LARP_PATCH_CLZERO=0` leaves every loop to the emulation.

// Only Windows patches; elsewhere the tests use the rest.
#![cfg_attr(not(windows), allow(dead_code))]

use super::{Op, WINDOW, classify};

/// Bytes of the block each routine takes: the routine for limit register
/// `r` begins at `r * ROUTINE`.
const ROUTINE: usize = 128;
/// The general registers that can be a loop's limit: not `rax`, the
/// address, nor `rsp`.
const LIMITS: [u8; 14] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
/// The title's loop: `clzero` (`0F 01 FC`), and its 12 bytes in all.
const CLZERO: [u8; 3] = [0x0F, 0x01, 0xFC];
const LOOP_BYTES: usize = 12;

/// `add rax, 40h; cmp rax, <limit>`: the step and the compare of the
/// title's loop, which the routine keeps, flags and all.
fn step_and_compare(limit: u8) -> [u8; 7] {
    let rex = 0x48 | ((limit >> 3) << 2);
    let modrm = 0xC0 | ((limit & 7) << 3);
    [0x48, 0x83, 0xC0, 0x40, rex, 0x39, modrm]
}

/// A `jb` back to `target`, an offset in `code`, appended to it.
fn branch_below_back(code: &mut Vec<u8>, target: usize) {
    let back = target as isize - (code.len() as isize + 2);
    code.extend_from_slice(&[0x72, i8::try_from(back).expect("a routine's loop is short") as u8]);
}

/// The routine for loops whose limit is in register `limit`.
fn routine(limit: u8) -> Vec<u8> {
    debug_assert!(LIMITS.contains(&limit));
    let mut code = Vec::with_capacity(ROUTINE);
    // test al, 3Fh; jnz <inside a line>, its distance filled in below.
    code.extend_from_slice(&[0xA8, 0x3F, 0x75, 0x00]);
    let distance_at = code.len() - 1;
    // The line, eight quadwords: mov qword [rax + 8 * i], 0.
    let line = code.len();
    code.extend_from_slice(&[0x48, 0xC7, 0x00, 0, 0, 0, 0]);
    for i in 1..8u8 {
        code.extend_from_slice(&[0x48, 0xC7, 0x40, 8 * i, 0, 0, 0, 0]);
    }
    code.extend_from_slice(&step_and_compare(limit));
    branch_below_back(&mut code, line);
    code.push(0xC3);
    // Inside a line: the title's own loop.
    let inside = code.len();
    code[distance_at] = u8::try_from(inside - (distance_at + 1)).expect("a routine is short");
    code.extend_from_slice(&CLZERO);
    code.extend_from_slice(&step_and_compare(limit));
    branch_below_back(&mut code, inside);
    code.push(0xC3);
    debug_assert!(code.len() <= ROUTINE);
    code
}

/// A block of [`ROUTINE`]-byte slots, a routine for each limit register in
/// its slot, `int3` around them.
fn routines() -> [u8; 16 * ROUTINE] {
    let mut block = [0xCC; 16 * ROUTINE];
    for limit in LIMITS {
        let code = routine(limit);
        let at = usize::from(limit) * ROUTINE;
        block[at..at + code.len()].copy_from_slice(&code);
    }
    block
}

/// A loop found in code: its offset there, and its limit register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Loop {
    offset: usize,
    limit: u8,
}

/// The title's zeroing loops in `code`, mapped at `at`, as the emulation
/// knows them ([`classify`]). A `clzero` with an address-size prefix
/// (EAX's address) is not one, nor a loop whose limit is `rax` or `rsp`.
fn loops_in(code: &[u8], at: usize) -> Vec<Loop> {
    let mut found = Vec::new();
    let mut i = 0;
    while i + LOOP_BYTES <= code.len() {
        let limit = if code[i..].starts_with(&CLZERO) && (i == 0 || code[i - 1] != 0x67) {
            let decoded = classify(&code[i..(i + WINDOW).min(code.len())], (at + i) as u64);
            match decoded.op {
                Some(Op::ZeroLoop { limit }) if decoded.next == (at + i + LOOP_BYTES) as u64 => {
                    u8::try_from(limit).ok().filter(|l| LIMITS.contains(l))
                }
                _ => None,
            }
        } else {
            None
        };
        match limit {
            Some(limit) => {
                found.push(Loop { offset: i, limit });
                i += LOOP_BYTES;
            }
            None => i += 1,
        }
    }
    found
}

/// Overwrites each loop in `code` (mapped at `at`) with a `call` to its
/// routine in the block at `block`, then NOPs. Refuses, changing nothing,
/// if a routine is out of a `call`'s reach.
fn patch(code: &mut [u8], at: usize, block: usize, loops: &[Loop]) -> anyhow::Result<()> {
    let mut calls = Vec::with_capacity(loops.len());
    for l in loops {
        let routine = block + usize::from(l.limit) * ROUTINE;
        let after = at + l.offset + 5;
        let distance = i32::try_from(routine as i64 - after as i64)
            .map_err(|_| anyhow::anyhow!("clzero: a routine is out of a call's reach of the title's code"))?;
        calls.push((l.offset, distance));
    }
    for (offset, distance) in calls {
        code[offset] = 0xE8;
        code[offset + 1..offset + 5].copy_from_slice(&distance.to_le_bytes());
        code[offset + 5..offset + LOOP_BYTES].fill(0x90);
    }
    Ok(())
}

/// Whether the host has `clzero` (CPUID 8000_0008h, EBX bit 0).
#[cfg(windows)]
fn host_has_clzero() -> bool {
    use std::arch::x86_64::__cpuid;
    __cpuid(0x8000_0000).eax >= 0x8000_0008 && __cpuid(0x8000_0008).ebx & 1 != 0
}

/// On a host without `clzero`, makes every zeroing loop in the executable
/// sections of the image just mapped at `base` a call to native code.
/// Returns the loops patched.
///
/// # Safety
/// `base` is the mapped image `info` describes, and no title code runs in
/// it yet.
#[cfg(windows)]
pub(crate) unsafe fn patch_clzero_loops(base: usize, info: &larp_pe::ImageInfo) -> anyhow::Result<usize> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    const SCN_MEM_EXECUTE: u32 = 0x2000_0000;

    if host_has_clzero() {
        return Ok(0);
    }
    if larp_core::switch::asked("LARP_PATCH_CLZERO") == Some(false) {
        tracing::info!("clzero: the zeroing loops are emulated at each run (LARP_PATCH_CLZERO=0)");
        return Ok(0);
    }
    let sections: Vec<(usize, usize, Vec<Loop>)> = info
        .sections
        .iter()
        .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
        .filter_map(|s| {
            let (start, len) = (base + s.rva as usize, s.virtual_size as usize);
            // SAFETY: a section of the image just mapped, readable.
            let code = unsafe { std::slice::from_raw_parts(start as *const u8, len) };
            let loops = loops_in(code, start);
            (!loops.is_empty()).then_some((start, len, loops))
        })
        .collect();
    if sections.is_empty() {
        return Ok(0);
    }
    let block = crate::tls::near_block(base, info.size_of_image as usize, 16 * ROUTINE)?;
    let made = routines();
    let mut old = 0;
    // SAFETY: `block` is a fresh writable allocation of `made.len()` bytes
    // that this module owns; it becomes code only after it is written.
    unsafe {
        std::ptr::copy_nonoverlapping(made.as_ptr(), block, made.len());
        if VirtualProtect(block.cast(), made.len(), PAGE_EXECUTE_READ, &mut old) == 0 {
            anyhow::bail!("clzero: the routines' page could not be made code: {}", std::io::Error::last_os_error());
        }
        FlushInstructionCache(GetCurrentProcess(), block.cast(), made.len());
    }
    let mut patched = 0;
    for (start, len, loops) in sections {
        // SAFETY: the section's own pages, given their protection back
        // below; no title code runs yet.
        unsafe {
            if VirtualProtect(start as _, len, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                anyhow::bail!("clzero: the title's code could not be written: {}", std::io::Error::last_os_error());
            }
            let done = patch(std::slice::from_raw_parts_mut(start as *mut u8, len), start, block as usize, &loops);
            VirtualProtect(start as _, len, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), start as _, len);
            done?;
        }
        patched += loops.len();
    }
    tracing::info!(patched, "clzero: the zeroing loops call native code (LARP_PATCH_CLZERO=0 emulates them)");
    Ok(patched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

    /// The title's loop with its limit in `rdx`.
    const TITLE_LOOP: [u8; LOOP_BYTES] = [
        0x0F, 0x01, 0xFC, // clzero
        0x48, 0x83, 0xC0, 0x40, // add rax, 40h
        0x48, 0x39, 0xD0, // cmp rax, rdx
        0x72, 0xF4, // jb to the clzero
    ];

    #[test]
    fn each_routine_is_the_loop_as_stores_then_the_loop_itself() {
        for limit in LIMITS {
            let code = routine(limit);
            assert!(code.len() <= ROUTINE);
            let mut decoder = Decoder::with_ip(64, &code, 0, DecoderOptions::NONE);
            let ins: Vec<_> = decoder.iter().collect();
            assert!(ins.iter().all(|i| i.mnemonic() != Mnemonic::INVALID), "limit {limit}");
            // Eight stores of zero over the line rax starts.
            let stores: Vec<i64> = ins
                .iter()
                .filter(|i| i.mnemonic() == Mnemonic::Mov && i.memory_base() == Register::RAX)
                .map(|i| i.memory_displacement64() as i64)
                .collect();
            assert_eq!(stores, [0, 8, 16, 24, 32, 40, 48, 56]);
            // No instruction moves the stack pointer.
            assert!(ins.iter().all(|i| i.op0_register() != Register::RSP));
            // The part for a start inside a line is the title's loop, which
            // the emulation knows, with this limit.
            let at = code.windows(3).position(|w| w == CLZERO).expect("the title's loop");
            let decoded = classify(&code[at..], at as u64);
            assert_eq!(decoded.op, Some(Op::ZeroLoop { limit: usize::from(limit) }));
        }
    }

    #[test]
    fn loops_are_found_and_patched_and_others_left() {
        let mut code = vec![0x90u8; 64];
        // An address-size prefix: EAX's address, not the title's loop.
        code[4] = 0x67;
        code[5..17].copy_from_slice(&TITLE_LOOP);
        code[24..36].copy_from_slice(&TITLE_LOOP);
        // A lone clzero and a return.
        code[40..44].copy_from_slice(&[0x0F, 0x01, 0xFC, 0xC3]);
        let at = 0x7FF6_8000_0000usize;
        let block = 0x7FF6_8010_0000usize;
        let loops = loops_in(&code, at);
        assert_eq!(loops, [Loop { offset: 24, limit: 2 }]);
        patch(&mut code, at, block, &loops).unwrap();
        let distance = (block + 2 * ROUTINE) as i64 - (at + 24 + 5) as i64;
        assert_eq!(code[24], 0xE8);
        assert_eq!(code[25..29], i32::try_from(distance).unwrap().to_le_bytes());
        assert_eq!(code[29..36], [0x90; 7]);
        assert_eq!(code[5..17], TITLE_LOOP);
        assert_eq!(code[40..44], [0x0F, 0x01, 0xFC, 0xC3]);
    }

    #[test]
    fn a_routine_out_of_reach_changes_nothing() {
        let mut code = TITLE_LOOP.to_vec();
        let loops = loops_in(&code, 0x1000);
        assert_eq!(loops.len(), 1);
        assert!(patch(&mut code, 0x1000, 0x7FFF_0000_0000, &loops).is_err());
        assert_eq!(code, TITLE_LOOP);
    }

    #[test]
    fn the_limit_is_read_from_the_compare() {
        // cmp rax, r9: REX.R set, reg field 1.
        let mut code = TITLE_LOOP;
        code[7] = 0x4C;
        code[9] = 0xC8;
        assert_eq!(loops_in(&code, 0x1000), [Loop { offset: 0, limit: 9 }]);
    }

    /// Runs a routine on this processor: the stores, then the registers and
    /// flags the title's loop would leave.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn a_routine_zeroes_whole_lines_and_keeps_the_registers() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        let made = routines();
        // SAFETY: a fresh page for the routines, freed at the end.
        let page = unsafe { VirtualAlloc(std::ptr::null(), made.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) }
            .cast::<u8>();
        assert!(!page.is_null());
        // SAFETY: the page is that long and ours.
        unsafe { std::ptr::copy_nonoverlapping(made.as_ptr(), page, made.len()) };
        #[repr(C, align(64))]
        struct Lines([u8; 64 * 7]);
        let mut lines = Lines([0xA5; 64 * 7]);
        let start = lines.0.as_mut_ptr().wrapping_add(64) as u64;
        let limit = lines.0.as_mut_ptr().wrapping_add(64 * 6) as u64;
        let (end, kept_limit, kept_r8, equal): (u64, u64, u64, u8);
        // SAFETY: the routine writes only [start, limit) of `lines`.
        unsafe {
            std::arch::asm!(
                "call {routine}",
                "sete cl",
                routine = in(reg) page.wrapping_add(2 * ROUTINE),
                inout("rax") start => end,
                inout("rdx") limit => kept_limit,
                inout("r8") 0x1234_5678_9ABC_DEF0u64 => kept_r8,
                out("cl") equal,
            );
        }
        assert_eq!((end, kept_limit, kept_r8), (limit, limit, 0x1234_5678_9ABC_DEF0));
        assert_eq!(equal, 1, "the last compare found rax equal to the limit");
        assert!(lines.0[..64].iter().all(|&b| b == 0xA5));
        assert!(lines.0[64..64 * 6].iter().all(|&b| b == 0));
        assert!(lines.0[64 * 6..].iter().all(|&b| b == 0xA5));
        // SAFETY: the page allocated above.
        unsafe { VirtualFree(page.cast(), 0, MEM_RELEASE) };
    }
}
