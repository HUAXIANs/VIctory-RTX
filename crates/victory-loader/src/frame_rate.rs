//! The title's frame rate (`VICTORY_FRAME_INTERVAL_MS`, off without it): the
//! rate Grand Theft Auto VI asks for is a setting of its own, and two
//! places in its code are changed at load to read another.
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1, image offsets):
//!
//! - Its graphics settings hold a frame rate (+0x210 of the settings object,
//!   30 on Series X). Two functions that apply the settings, +0x1e0fb30 and
//!   +0x22434a0, turn it into a frame time: `frame_us = 1e6 /
//!   clamp(rate)`, 0 and 1000 or more being 1000 (the code's "no limit"),
//!   stored at +0x98f84ac.
//! - +0x247ab10 sets the frame interval from it: the display's rate is 60,
//!   or 120 if its mode list (the output's `GetDisplayModeList`) has a
//!   120 Hz mode (+0x2481ca0); the divisor is `min(display / rate, 4)`, or
//!   1 for a rate above the display's; the interval is a table at
//!   +0x61ece60 (`[16667, 16667, 33333, 50000, 66667]` at 60 Hz, `[8333,
//!   8333, 16667, 25000, 33333]` at 120 Hz) and goes to
//!   `SetFrameIntervalX` (device +0x270), with `ScheduleFrameEventX`
//!   (+0x278) after it. At 30 and 60 Hz: 33,333 us, the flat 33.3 ms of the
//!   menus and videos.
//! - +0x120530, once a flag (+0x7453ec9, set by +0x21b77c0) is up, is a
//!   limiter of its own on `QueryPerformanceCounter`: it waits until
//!   `1000 / trunc(1e6 / frame_us)` ms have passed since the last frame.
//! - +0x3eaf5d0 hands `1e6 / frame_us` to scripts, and +0x234490 scales
//!   per-frame amounts by it (1.0 below 60 except 0.7 at 40, 0.5 from 60).
//!
//! - The simulation: +0x22264d0 hands each of its timers the real time
//!   since the last frame (`QueryPerformanceCounter`); +0x2226040 makes the
//!   step of it, at most 1/15 s and at least `1 / rate` (+0x6849844, made
//!   at +0x22435de and +0x2241190 from +0x2241fd0, which reads the same
//!   setting). So at 30 every frame shorter than 33.3 ms still moves game
//!   time 33.3 ms: a fixed 30 Hz step for fast frames, delta time for slow
//!   ones.
//!
//! So reporting a 120 Hz display alone changes nothing at 30 (divisor 4,
//! 33,333 us). Here the two loads of the setting (`mov eax, [reg+210h]`)
//! become `mov eax, rate ; nop`, so the title's frame time, interval and
//! own limiter follow the rate asked for, and +0x2241fd0 returns the rate
//! too (1000 for no limit), so the shortest step follows; the setting
//! itself is left as it is. Each site's bytes, from the load to the store of the frame time, are
//! compared before anything is written; a site whose bytes differ is left
//! alone and said so (another build of the title).

/// The switch: the interval in milliseconds our frame clock ticks at
/// (`victory-gpu`'s `frame`), 0 for no wait at all. `None` if unset or
/// malformed (said why).
pub fn asked_interval_ms() -> Option<f64> {
    let spec = std::env::var("VICTORY_FRAME_INTERVAL_MS").ok()?;
    let ms = parse_interval_ms(&spec);
    if ms.is_none() {
        eprintln!("VIctory: VICTORY_FRAME_INTERVAL_MS={spec}: expected milliseconds from 0 (no wait) to 1000");
    }
    ms
}

/// `16.667` â†’ 16.667; 0 is allowed (no wait), more than a second is not.
pub fn parse_interval_ms(spec: &str) -> Option<f64> {
    spec.trim().parse::<f64>().ok().filter(|ms| ms.is_finite() && (0.0..=1000.0).contains(ms))
}

/// The frame rate the title is given for an interval: `1000 / ms` rounded
/// (16.667 â†’ 60, 8.333 â†’ 120, 33.333 â†’ 30), 0 for no wait (the title's own
/// "no limit"). `VICTORY_TITLE_FPS=<rate>` gives it outright, `off` leaves the
/// title as it is (only our clock changes).
pub fn title_rate(interval_ms: f64, title_fps: Option<&str>) -> Option<u32> {
    match title_fps.map(str::trim) {
        Some("off") => None,
        Some(rate) => rate.parse::<u32>().ok().filter(|r| *r <= 1000),
        None if interval_ms <= 0.0 => Some(0),
        None => Some(((1000.0 / interval_ms).round() as u32).clamp(1, 1000)),
    }
}

/// The frame time the title derives from a rate, in microseconds, as its
/// code computes it (single-precision division, truncated).
pub fn title_frame_us(rate: u32) -> u32 {
    let clamped = if rate == 0 || rate >= 1000 { 1000 } else { rate };
    (1_000_000.0_f32 / clamped as f32) as u32
}

/// The interval the title then asks for (`SetFrameIntervalX`), in
/// microseconds, on a display of 60 Hz (or 120 Hz).
pub fn title_interval_us(rate: u32, display_120: bool) -> u32 {
    const TABLE: [[u32; 5]; 2] = [[16667, 16667, 33333, 50000, 66667], [8333, 8333, 16667, 25000, 33333]];
    let fps = (1_000_000.0_f32 / title_frame_us(rate) as f32) as u32 & 0xffff;
    let display = if display_120 { 120 } else { 60 };
    let index = if fps <= display { (display / fps.max(1)).min(4) } else { 1 };
    TABLE[usize::from(display_120)][index as usize]
}

/// A read of the setting to change: its offset in the image, what it is,
/// and the bytes there (compared first; the replacement goes at the start).
pub struct Site {
    pub at: usize,
    pub kind: Kind,
    pub bytes: &'static [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `mov eax, [reg+210h]` before the frame time is made of it: becomes
    /// `mov eax, rate ; nop` (6 bytes).
    Load,
    /// +0x2241fd0, the rate the timers' shortest step is made of (`1 /
    /// rate`, +0x6849844): `cmp dword [rax+210h], 0` becomes `mov eax, rate
    /// ; jmp` to its `vcvtsi2ss` (7 bytes). Left as it was, the timers step at
    /// least 1/30 s however short the frame: at 60 frames a second the game
    /// ran at twice its speed (run fps-1, menus). For no limit, 1000.
    SimRate,
}

/// The three reads (game_scarlett_master.exe 1.0.2.1, image offsets).
pub const SITES: [Site; 3] = [
    // +0x1e0fb30: mov eax, [rdi+210h] ... mov [+0x98f84ac], eax
    Site {
        at: 0x1e0fc62,
        kind: Kind::Load,
        bytes: &[
            0x8b, 0x87, 0x10, 0x02, 0x00, 0x00, 0xba, 0xe8, 0x03, 0x00, 0x00, 0xc5, 0xfa, 0x10, 0x0d, 0x9f, 0xa1, 0x34, 0x04, 0xb9, 0xe8,
            0x03, 0x00, 0x00, 0x3d, 0xe8, 0x03, 0x00, 0x00, 0x0f, 0x42, 0xd0, 0x85, 0xc0, 0x0f, 0x44, 0xd1, 0xc5, 0xea, 0x2a, 0xc2, 0xc5,
            0xf2, 0x5e, 0xc0, 0xc4, 0xe1, 0xfa, 0x2c, 0xc0, 0x89, 0x05, 0x12, 0x88, 0xae, 0x07,
        ],
    },
    // +0x22434a0: mov eax, [rsi+210h] ... mov [+0x98f84ac], eax
    Site {
        at: 0x224359a,
        kind: Kind::Load,
        bytes: &[
            0x8b, 0x86, 0x10, 0x02, 0x00, 0x00, 0xba, 0xe8, 0x03, 0x00, 0x00, 0xc5, 0xfa, 0x10, 0x0d, 0x67, 0x68, 0xf1, 0x03, 0xb9, 0xe8,
            0x03, 0x00, 0x00, 0x3d, 0xe8, 0x03, 0x00, 0x00, 0x0f, 0x42, 0xd0, 0x85, 0xc0, 0x0f, 0x44, 0xd1, 0xb1, 0xff, 0xc5, 0xea, 0x2a,
            0xc2, 0xc5, 0xf2, 0x5e, 0xc0, 0xc4, 0xe1, 0xfa, 0x2c, 0xc0, 0x89, 0x05, 0xd8, 0x4e, 0x6b, 0x07,
        ],
    },
    // +0x2241fd0: cmp dword [rax+210h], 0 ; je ; call ; mov eax, [rax+210h] ; vcvtsi2ss xmm0, xmm0, rax
    Site {
        at: 0x2241fdb,
        kind: Kind::SimRate,
        bytes: &[
            0x83, 0xb8, 0x10, 0x02, 0x00, 0x00, 0x00, 0x74, 0x12, 0xe8, 0xc7, 0xa1, 0xe0, 0x02, 0x8b, 0x80, 0x10, 0x02, 0x00, 0x00, 0xc4,
            0xe1, 0xfa, 0x2a, 0xc0,
        ],
    },
];

/// Title data worth seeing while it runs (`VICTORY_TIMER_LOG=1`): the frame
/// time (+0x98f84ac) and the limiter's flag (+0x7453ec9).
pub const FRAME_US: usize = 0x98f84ac;
pub const LIMITER_ON: usize = 0x7453ec9;
/// The title's timers (each set up at +0x22261a9 with a step of 0.05 s and
/// 50 ms): +0 and +4 times, +0xc the step in seconds, +0x10 in milliseconds.
pub const TIMERS: [usize; 7] = [0xa943788, 0x856c6b4, 0xabbef40, 0xa958358, 0xa958380, 0x74fa558, 0xa943768];

/// Original shared `.rdata` float `1.0 / 15.0` (`0.06666667f`, 66.67 ms) read by
/// both simulation timer clamps (`+0x2226045` and `+0x2226833`) and 20+ other
/// call sites. Never overwritten in place; instead [`apply_max_dt`] writes the
/// requested `max_dt` float into the verified zero-padded `.rdata` tail slot
/// [`MAX_DT_SLOT`] and redirects ONLY the two timer-clamp instructions.
pub const MAX_DT_ORIG_CONST: usize = 0x6159ec0;
/// Verified zero-padded 16-byte-aligned `.rdata` tail slot in
/// `game_scarlett_master.exe` 1.0.2.1 (`.rdata` VA `0x5f41000`, `VSize`
/// `0x8a0c0c`, end `0x67e1c0c`; page tail `0x67e1ff0..0x67e2000` is zero).
pub const MAX_DT_SLOT: usize = 0x67e1ff0;

/// A simulation timer clamp instruction (`vmovss xmm*, dword ptr [rip + disp32]`)
/// whose RIP-relative displacement points at [`MAX_DT_ORIG_CONST`] (`1/15 s`).
pub struct MaxDtSite {
    pub at: usize,
    /// Offset of the 4-byte RIP-relative displacement inside `bytes`.
    pub disp_offset: usize,
    pub bytes: &'static [u8],
}

/// The two simulation timer max-dt clamps in `game_scarlett_master.exe` 1.0.2.1.
pub const MAX_DT_SITES: [MaxDtSite; 2] = [
    // +0x2226040 (`Timer::Step`):
    //   test r9b, r9b ; je +0x51 ; vmovss xmm3, [rip+0x03f33e73] (0x6159ec0) ;
    //   cmp byte [rip+0x0522dc6c], 0 ; vminss xmm0, xmm3, xmm1
    MaxDtSite {
        at: 0x2226040,
        disp_offset: 9,
        bytes: &[
            0x45, 0x84, 0xc9, 0x74, 0x51, 0xc5, 0xfa, 0x10, 0x1d, 0x73, 0x3e, 0xf3, 0x03, 0x80, 0x3d, 0x6c, 0xdc, 0x22,
            0x05, 0x00, 0xc5, 0xe2, 0x5d, 0xc1,
        ],
    },
    // +0x2226833 (secondary timer clamp):
    //   vmovss xmm0, [rip+0x03f33685] (0x6159ec0) ;
    //   cmp byte [rip+0x0522d47e], 1 ; mov eax, [rip+0x08731b10]
    MaxDtSite {
        at: 0x2226833,
        disp_offset: 4,
        bytes: &[
            0xc5, 0xfa, 0x10, 0x05, 0x85, 0x36, 0xf3, 0x03, 0x80, 0x3d, 0x7e, 0xd4, 0x22, 0x05, 0x01, 0x8b, 0x05, 0x10,
            0x1b, 0x73, 0x08,
        ],
    },
];

/// Parses `VICTORY_MAX_DT_MS` (milliseconds, `0`/`off` disables; valid range
/// `67..=500` ms to raise the 66.67 ms / 15 FPS simulation floor without
/// allowing unbounded physics steps).
pub fn parse_max_dt_ms(spec: &str) -> Option<f32> {
    let s = spec.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") || s == "0" {
        return None;
    }
    s.parse::<f32>()
        .ok()
        .filter(|ms| ms.is_finite() && (67.0..=500.0).contains(ms))
}

/// Reads `VICTORY_MAX_DT_MS` from the environment (`None` if unset, `0`/`off`,
/// or out of range).
pub fn asked_max_dt_ms() -> Option<f32> {
    let spec = std::env::var("VICTORY_MAX_DT_MS").ok()?;
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("off") || trimmed == "0" {
        return None;
    }
    let ms = parse_max_dt_ms(trimmed);
    if ms.is_none() {
        eprintln!("VIctory: VICTORY_MAX_DT_MS={spec}: expected 0/off or milliseconds in 67..=500");
    }
    ms
}

/// Redirects each timer clamp site in `sites` to a fresh float stored at
/// `base + slot`, preventing slow-motion whenever native FPS dips below 15 FPS.
/// Verifies every site's exact bytes AND verifies `slot` is zero-initialized
/// before modifying anything.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
pub unsafe fn apply_max_dt(
    base: usize,
    size: usize,
    max_dt_ms: f32,
    slot: usize,
    sites: &[MaxDtSite],
) -> Vec<Patched> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    if slot.checked_add(4).is_none_or(|end| end > size) {
        return vec![Patched::Failed("max_dt slot outside the image"); sites.len()];
    }
    let slot_ptr = (base + slot) as *mut u8;
    // SAFETY: checked inside the mapped image.
    let existing_slot = unsafe { std::slice::from_raw_parts(slot_ptr as *const u8, 4) };
    let val_bytes = (max_dt_ms / 1000.0_f32).to_le_bytes();
    if existing_slot != [0, 0, 0, 0] && existing_slot != val_bytes {
        tracing::warn!(
            slot = format_args!("{slot:#x}"),
            "max_dt: slot is not zero-padded (another build?); leaving timer clamps untouched"
        );
        return vec![Patched::Differs; sites.len()];
    }

    // Verify all sites first so we never write the slot if no site matches.
    let mut results = Vec::with_capacity(sites.len());
    let mut ready = Vec::new();
    for (idx, site) in sites.iter().enumerate() {
        if site.disp_offset + 4 > site.bytes.len() || site.at.checked_add(site.bytes.len()).is_none_or(|end| end > size) {
            results.push(Patched::Failed("outside the image"));
            continue;
        }
        let next_rip = site.at + site.disp_offset + 4;
        let Ok(disp) = i32::try_from(slot as i64 - next_rip as i64) else {
            results.push(Patched::Failed("slot out of rip32 range"));
            continue;
        };
        let at = base + site.at;
        // SAFETY: checked inside the mapped image.
        let there = unsafe { std::slice::from_raw_parts(at as *const u8, site.bytes.len()) };
        if there != site.bytes {
            results.push(Patched::Differs);
            continue;
        }
        results.push(Patched::Done);
        ready.push((idx, at + site.disp_offset, disp));
    }
    if ready.is_empty() {
        return results;
    }

    // Write the new max_dt float into the verified zero-padded `.rdata` tail slot.
    let mut old_slot = 0u32;
    // SAFETY: mapped image page, no title thread running yet.
    unsafe {
        if VirtualProtect(slot_ptr.cast(), 4, PAGE_READWRITE, &mut old_slot) == 0 {
            return vec![Patched::Failed("Windows would not make max_dt slot writable"); sites.len()];
        }
        std::ptr::copy_nonoverlapping(val_bytes.as_ptr(), slot_ptr, 4);
        VirtualProtect(slot_ptr.cast(), 4, old_slot, &mut old_slot);
    }

    for (idx, disp_addr, disp) in ready {
        let mut old = 0u32;
        let disp_bytes = disp.to_le_bytes();
        // SAFETY: mapped image code, no title thread running yet.
        unsafe {
            if VirtualProtect(disp_addr as *const _, 4, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                results[idx] = Patched::Failed("Windows would not make disp32 writable");
                continue;
            }
            std::ptr::copy_nonoverlapping(disp_bytes.as_ptr(), disp_addr as *mut u8, 4);
            VirtualProtect(disp_addr as *const _, 4, old, &mut old);
            FlushInstructionCache(GetCurrentProcess(), disp_addr as *const _, 4);
        }
        tracing::info!(
            site = format_args!("{:#x}", sites[idx].at),
            slot = format_args!("{slot:#x}"),
            max_dt_ms,
            "max_dt: timer clamp redirected to prevent slow-motion below 15 FPS (VICTORY_MAX_DT_MS)"
        );
    }
    results
}

/// What goes at a site of `kind` for `rate`.
pub fn replacement(kind: Kind, rate: u32) -> Vec<u8> {
    match kind {
        // mov eax, rate ; nop
        Kind::Load => {
            let r = rate.to_le_bytes();
            vec![0xb8, r[0], r[1], r[2], r[3], 0x90]
        }
        // mov eax, rate ; jmp +13 (to the vcvtsi2ss, 20 bytes on)
        Kind::SimRate => {
            let r = (if rate == 0 { 1000 } else { rate }).to_le_bytes();
            vec![0xb8, r[0], r[1], r[2], r[3], 0xeb, 0x0d]
        }
    }
}

/// What became of a site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patched {
    Done,
    /// Its bytes are not the ones expected: left alone.
    Differs,
    Failed(&'static str),
}

/// Makes each site of `sites` in the image of `size` bytes at `base` load
/// `rate`. What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
pub unsafe fn apply(base: usize, size: usize, rate: u32, sites: &[Site]) -> Vec<Patched> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    sites
        .iter()
        .map(|site| {
            let code = replacement(site.kind, rate);
            let len = code.len();
            let done = (|| {
                if site.bytes.len() < len || site.at.checked_add(site.bytes.len()).is_none_or(|end| end > size) {
                    return Patched::Failed("outside the image");
                }
                let at = base + site.at;
                // SAFETY: inside the mapped image (checked above).
                let there = unsafe { std::slice::from_raw_parts(at as *const u8, site.bytes.len()) };
                if there != site.bytes {
                    return Patched::Differs;
                }
                let mut old = 0;
                // SAFETY: the load's bytes, made writable for this and put
                // back; nothing runs them yet.
                unsafe {
                    if VirtualProtect(at as *const _, len, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                        return Patched::Failed("Windows would not make it writable");
                    }
                    std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, len);
                    VirtualProtect(at as *const _, len, old, &mut old);
                    FlushInstructionCache(GetCurrentProcess(), at as *const _, len);
                }
                Patched::Done
            })();
            let offset = format_args!("{:#x}", site.at);
            match done {
                Patched::Done => tracing::info!(site = %offset, kind = ?site.kind, rate, "frame rate: the title's read of its frame rate setting patched (VICTORY_FRAME_INTERVAL_MS)"),
                Patched::Differs => tracing::warn!(site = %offset, "frame rate: not patched, the title's bytes there are not the ones expected (another build?)"),
                Patched::Failed(why) => tracing::warn!(site = %offset, why, "frame rate: not patched"),
            }
            done
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_and_rates() {
        assert_eq!(parse_interval_ms("16.667"), Some(16.667));
        assert_eq!(parse_interval_ms(" 0 "), Some(0.0));
        assert_eq!(parse_interval_ms("-1"), None);
        assert_eq!(parse_interval_ms("fast"), None);
        assert_eq!(parse_interval_ms("1001"), None);
        assert_eq!(title_rate(16.667, None), Some(60));
        assert_eq!(title_rate(8.333, None), Some(120));
        assert_eq!(title_rate(33.333, None), Some(30));
        assert_eq!(title_rate(0.0, None), Some(0));
        assert_eq!(title_rate(0.5, None), Some(1000));
        assert_eq!(title_rate(16.667, Some("off")), None);
        assert_eq!(title_rate(0.0, Some("90")), Some(90));
        assert_eq!(title_rate(0.0, Some("lots")), None);
    }

    /// The title's own arithmetic: its 30 is the 33,333 us the log shows,
    /// on a 60 Hz display and on a 120 Hz one.
    #[test]
    fn the_titles_intervals() {
        assert_eq!(title_frame_us(30), 33333);
        assert_eq!(title_frame_us(60), 16666);
        assert_eq!(title_frame_us(0), 1000);
        assert_eq!(title_frame_us(5000), 1000);
        assert_eq!(title_interval_us(30, false), 33333);
        assert_eq!(title_interval_us(30, true), 33333);
        assert_eq!(title_interval_us(40, true), 25000);
        assert_eq!(title_interval_us(60, false), 16667);
        assert_eq!(title_interval_us(60, true), 16667);
        assert_eq!(title_interval_us(120, true), 8333);
        assert_eq!(title_interval_us(120, false), 16667);
        assert_eq!(title_interval_us(0, false), 16667);
        assert_eq!(title_interval_us(0, true), 8333);
        assert_eq!(title_interval_us(20, false), 50000);
    }


    #[test]
    fn the_sites_are_reads_of_the_setting() {
        for site in SITES.iter().filter(|s| s.kind == Kind::Load) {
            // mov eax, [rdi/rsi+210h]
            assert_eq!(site.bytes[0], 0x8b);
            assert!(matches!(site.bytes[1], 0x86 | 0x87));
            assert_eq!(&site.bytes[2..6], &[0x10, 0x02, 0x00, 0x00]);
            // mov edx, 1000 follows; the window ends with the store of eax.
            assert_eq!(&site.bytes[6..11], &[0xba, 0xe8, 0x03, 0x00, 0x00]);
            assert_eq!(&site.bytes[site.bytes.len() - 6..site.bytes.len() - 4], &[0x89, 0x05]);
            // RIP-relative: the store is of +0x98f84ac.
            let disp = i32::from_le_bytes(site.bytes[site.bytes.len() - 4..].try_into().unwrap());
            let end = site.at + site.bytes.len();
            assert_eq!(end as i64 + i64::from(disp), FRAME_US as i64);
        }
        let sim = SITES.iter().find(|s| s.kind == Kind::SimRate).unwrap();
        // cmp dword [rax+210h], 0 ; ... ; mov eax, [rax+210h] at 14 ; vcvtsi2ss at 20
        assert_eq!(&sim.bytes[..7], &[0x83, 0xb8, 0x10, 0x02, 0x00, 0x00, 0x00]);
        assert_eq!(&sim.bytes[14..20], &[0x8b, 0x80, 0x10, 0x02, 0x00, 0x00]);
        assert_eq!(&sim.bytes[20..], &[0xc4, 0xe1, 0xfa, 0x2a, 0xc0]);
        let code = replacement(Kind::SimRate, 60);
        assert_eq!(code.len() + usize::from(code[6]), 20, "the jump lands on the vcvtsi2ss");
        assert_eq!(replacement(Kind::Load, 60), [0xb8, 60, 0, 0, 0, 0x90]);
        assert_eq!(replacement(Kind::SimRate, 0)[1..5], 1000u32.to_le_bytes());
    }

    #[cfg(windows)]
    #[test]
    fn sites_take_the_rate_and_others_are_left_alone() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: fresh memory of our own, written and run inside it.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!place.is_null());
            let bytes = SITES[0].bytes;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.add(0x100), bytes.len());
            let mut other = SITES[1].bytes.to_vec();
            other[2] = 0x14; // [rsi+214h]
            std::ptr::copy_nonoverlapping(other.as_ptr(), place.add(0x200), other.len());
            // The simulation's rate as a function: rax = settings (+0x210 = 30),
            // the window, ret.
            let settings = [30u32; 0x100];
            let sim = SITES[2].bytes;
            let mut f = vec![0x48, 0xb8];
            f.extend((settings.as_ptr() as u64).to_le_bytes());
            let window_at = f.len();
            f.extend(sim);
            f.push(0xc3);
            std::ptr::copy_nonoverlapping(f.as_ptr(), place.add(0x300), f.len());
            let mine = [
                Site { at: 0x100, kind: Kind::Load, bytes },
                Site { at: 0x200, kind: Kind::Load, bytes: SITES[1].bytes },
                Site { at: 0x300 + window_at, kind: Kind::SimRate, bytes: sim },
                Site { at: 0xfff0, kind: Kind::Load, bytes },
            ];
            let done = apply(place as usize, 0x10000, 60, &mine);
            assert_eq!(done[..3], [Patched::Done, Patched::Differs, Patched::Done]);
            assert!(matches!(done[3], Patched::Failed(_)));
            let after = std::slice::from_raw_parts(place.add(0x100), bytes.len());
            assert_eq!(after[..6], replacement(Kind::Load, 60)[..]);
            assert_eq!(after[6..], bytes[6..]);
            assert_eq!(std::slice::from_raw_parts(place.add(0x200), other.len()), &other[..]);
            let rate: extern "system" fn() -> f32 = std::mem::transmute(place.add(0x300));
            assert_eq!(rate(), 60.0);
            VirtualFree(place.cast(), 0, MEM_RELEASE);
        }
    }

    #[test]
    fn max_dt_sites_decode_and_parse() {
        assert_eq!(parse_max_dt_ms("125"), Some(125.0));
        assert_eq!(parse_max_dt_ms("0"), None);
        assert_eq!(parse_max_dt_ms("off"), None);
        assert_eq!(parse_max_dt_ms("60"), None);
        assert_eq!(parse_max_dt_ms("600"), None);
        for site in &MAX_DT_SITES {
            let disp = i32::from_le_bytes(site.bytes[site.disp_offset..site.disp_offset + 4].try_into().unwrap());
            let next_rip = site.at + site.disp_offset + 4;
            assert_eq!(next_rip as i64 + i64::from(disp), MAX_DT_ORIG_CONST as i64);
        }
        assert_eq!(MAX_DT_SLOT - (MAX_DT_SITES[0].at + MAX_DT_SITES[0].disp_offset + 4), 0x045bbfa3);
        assert_eq!(MAX_DT_SLOT - (MAX_DT_SITES[1].at + MAX_DT_SITES[1].disp_offset + 4), 0x045bb7b5);
    }

    #[cfg(windows)]
    #[test]
    fn max_dt_patch_redirects_vmovss_without_touching_shared_const() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: fresh executable memory allocated and freed within this test.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!place.is_null());
            // Build `vmovss xmm0, [rip + disp32] ; ret` matching MAX_DT_SITES[1]'s instruction.
            let mut fn_bytes = MAX_DT_SITES[1].bytes[..8].to_vec();
            let orig_target = 0x2000usize;
            let orig_disp = (orig_target as i32) - (0x100 + 8);
            fn_bytes[4..8].copy_from_slice(&orig_disp.to_le_bytes());
            fn_bytes.push(0xc3);
            std::ptr::copy_nonoverlapping(fn_bytes.as_ptr(), place.add(0x100), fn_bytes.len());
            let orig_val: f32 = 1.0 / 15.0;
            std::ptr::copy_nonoverlapping(orig_val.to_le_bytes().as_ptr(), place.add(orig_target), 4);

            let site = [MaxDtSite {
                at: 0x100,
                disp_offset: 4,
                bytes: Box::leak(fn_bytes[..8].to_vec().into_boxed_slice()),
            }];
            let load: extern "system" fn() -> f32 = std::mem::transmute(place.add(0x100));
            assert!((load() - orig_val).abs() < 1e-6);

            let slot = 0x3ff0usize;
            let done = apply_max_dt(place as usize, 0x10000, 125.0, slot, &site);
            assert_eq!(done, [Patched::Done]);
            assert!((load() - 0.125).abs() < 1e-6);
            // Shared original constant untouched!
            let shared = f32::from_le_bytes(*(place.add(orig_target) as *const [u8; 4]));
            assert!((shared - orig_val).abs() < 1e-6);
            VirtualFree(place.cast(), 0, MEM_RELEASE);
        }
    }
}
