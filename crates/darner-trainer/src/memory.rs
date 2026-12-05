//! Safe live-memory access, RAGE 9 sector coordinates, `fwPool` iteration,
//! and runtime self-identifying GTA VI native discovery & invocation.

use std::collections::HashMap;

pub const SECTOR_SIZE: f32 = 32.0;
pub const INV_SECTOR: f32 = 1.0 / SECTOR_SIZE;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn dist_sq(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        let dz = self.z - other.z;
        dx * dx + dy * dy + dz * dz
    }

    pub fn dist(self, other: Self) -> f32 {
        self.dist_sq(other).sqrt()
    }
}

/// Converts RAGE 9 entity local `(lx, ly)` + sector `(sx, sy)` into world `(wx, wy)`.
#[inline]
pub fn sector_to_world(lx: f32, ly: f32, sx: i16, sy: i16) -> (f32, f32) {
    (lx + f32::from(sx) * SECTOR_SIZE, ly + f32::from(sy) * SECTOR_SIZE)
}

/// Splits world `(wx, wy)` into RAGE 9 local `[-16, 16)` + `i16` sector `(sx, sy)`.
#[inline]
pub fn world_to_sector(wx: f32, wy: f32) -> (f32, f32, i16, i16) {
    let sx = (wx * INV_SECTOR).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    let sy = (wy * INV_SECTOR).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    let lx = wx - f32::from(sx) * SECTOR_SIZE;
    let ly = wy - f32::from(sy) * SECTOR_SIZE;
    (lx, ly, sx, sy)
}

/// Cached page readability checker (prevents access violations on transient/unmapped pointers).
#[derive(Default)]
pub struct SafeMem {
    last_base: usize,
    last_end: usize,
    last_readable: bool,
    last_writable: bool,
}

impl SafeMem {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(windows)]
    fn query(&mut self, addr: usize, len: usize) -> (bool, bool) {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
            PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            PAGE_WRITECOPY, VirtualQuery,
        };
        if addr < 0x10000 || len == 0 {
            return (false, false);
        }
        let Some(end) = addr.checked_add(len) else {
            return (false, false);
        };
        if addr >= self.last_base && end <= self.last_end {
            return (self.last_readable, self.last_writable);
        }
        let mut mbi = std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::zeroed();
        // SAFETY: `VirtualQuery` fills `mbi` for the queried address without dereferencing it.
        let got = unsafe {
            VirtualQuery(
                addr as *const std::ffi::c_void,
                mbi.as_mut_ptr(),
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if got == 0 {
            return (false, false);
        }
        // SAFETY: `VirtualQuery` succeeded and populated `mbi`.
        let mbi = unsafe { mbi.assume_init() };
        let region_base = mbi.BaseAddress as usize;
        let region_end = region_base.saturating_add(mbi.RegionSize);
        let prot = mbi.Protect;
        let blocked = (prot & (PAGE_GUARD | PAGE_NOACCESS)) != 0 || mbi.State != MEM_COMMIT;
        let readable = !blocked
            && (prot
                & (PAGE_READONLY
                    | PAGE_READWRITE
                    | PAGE_WRITECOPY
                    | PAGE_EXECUTE_READ
                    | PAGE_EXECUTE_READWRITE
                    | PAGE_EXECUTE_WRITECOPY))
                != 0;
        let writable = !blocked
            && (prot & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)) != 0;
        self.last_base = region_base;
        self.last_end = region_end;
        self.last_readable = readable;
        self.last_writable = writable;
        if end > region_end {
            // Spans a region boundary — verify the tail page as well.
            let tail_len = end - region_end;
            let mut tail = SafeMem::new();
            let (tr, tw) = tail.query(region_end, tail_len);
            return (readable && tr, writable && tw);
        }
        (readable, writable)
    }

    #[cfg(not(windows))]
    fn query(&mut self, _addr: usize, _len: usize) -> (bool, bool) {
        (false, false)
    }

    pub fn is_readable(&mut self, addr: usize, len: usize) -> bool {
        self.query(addr, len).0
    }

    pub fn is_writable(&mut self, addr: usize, len: usize) -> bool {
        self.query(addr, len).1
    }

    pub fn read<T: Copy>(&mut self, addr: usize) -> Option<T> {
        let sz = std::mem::size_of::<T>();
        if !self.is_readable(addr, sz) {
            return None;
        }
        // SAFETY: page range `[addr, addr + sz)` was verified committed and readable.
        Some(unsafe { std::ptr::read_unaligned(addr as *const T) })
    }

    pub fn write<T: Copy>(&mut self, addr: usize, value: T) -> bool {
        let sz = std::mem::size_of::<T>();
        if !self.is_writable(addr, sz) {
            return false;
        }
        // SAFETY: page range `[addr, addr + sz)` was verified committed and writable.
        unsafe { std::ptr::write_unaligned(addr as *mut T, value) };
        true
    }
}

/// Reads an entity's world position from `[ent + 0x70..0x80]`.
pub fn read_entity_pos(mem: &mut SafeMem, ent: usize) -> Option<Vec3> {
    let lx: f32 = mem.read(ent + 0x70)?;
    let ly: f32 = mem.read(ent + 0x74)?;
    let z: f32 = mem.read(ent + 0x78)?;
    let sx: i16 = mem.read(ent + 0x7c)?;
    let sy: i16 = mem.read(ent + 0x7e)?;
    let (wx, wy) = sector_to_world(lx, ly, sx, sy);
    if !wx.is_finite() || !wy.is_finite() || !z.is_finite() {
        return None;
    }
    Some(Vec3::new(wx, wy, z))
}

/// Reads an entity's forward direction vector from `[ent + 0x50..0x5c]`.
pub fn read_entity_forward(mem: &mut SafeMem, ent: usize) -> Option<Vec3> {
    let fx: f32 = mem.read(ent + 0x50)?;
    let fy: f32 = mem.read(ent + 0x54)?;
    let fz: f32 = mem.read(ent + 0x58)?;
    if !fx.is_finite() || !fy.is_finite() || !fz.is_finite() {
        return None;
    }
    Some(Vec3::new(fx, fy, fz))
}

/// Reads an entity's handle from `[ent + 0x9c]`.
pub fn read_entity_handle(mem: &mut SafeMem, ent: usize) -> Option<u32> {
    let h: u32 = mem.read(ent + 0x9c)?;
    (h != 0 && h != u32::MAX).then_some(h)
}

/// Writes a 4x4 transform with new world coords via the entity's vtable `+0x178`
/// (`SetMatrix(ent, &mat4x4, 1, 1, 0)`), falling back to direct `[ent + 0x70..0x80]`.
pub fn teleport_entity(mem: &mut SafeMem, ent: usize, target: Vec3) -> bool {
    if !mem.is_readable(ent, 0xa0) {
        return false;
    }
    let mut mat = [0u8; 64];
    for i in 0..16 {
        let Some(v) = mem.read::<u32>(ent + 0x40 + i * 4) else {
            return false;
        };
        mat[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let (lx, ly, sx, sy) = world_to_sector(target.x, target.y);
    mat[0x30..0x34].copy_from_slice(&lx.to_le_bytes());
    mat[0x34..0x38].copy_from_slice(&ly.to_le_bytes());
    mat[0x38..0x3c].copy_from_slice(&target.z.to_le_bytes());
    mat[0x3c..0x3e].copy_from_slice(&sx.to_le_bytes());
    mat[0x3e..0x40].copy_from_slice(&sy.to_le_bytes());

    // Prefer the entity's vtable SetMatrix (+0x178) so physics & spatial grids stay synced.
    if let Some(vtable) = mem.read::<usize>(ent)
        && let Some(fn_addr) = mem.read::<usize>(vtable + 0x178)
        && mem.is_readable(fn_addr, 16)
    {
        #[repr(C, align(16))]
        struct AlignedMat([u8; 64]);
        let aligned = AlignedMat(mat);
        type SetMatFn = unsafe extern "C" fn(usize, *const AlignedMat, u8, u8, u8);
        // SAFETY: `vtable + 0x178` is verified readable; `aligned` is 16-byte aligned.
        let func: SetMatFn = unsafe { std::mem::transmute(fn_addr) };
        unsafe { func(ent, &aligned as *const AlignedMat, 1, 1, 0) };
        return true;
    }

    // Fallback direct write.
    mem.write(ent + 0x70, lx)
        && mem.write(ent + 0x74, ly)
        && mem.write(ent + 0x78, target.z)
        && mem.write(ent + 0x7c, sx)
        && mem.write(ent + 0x7e, sy)
}

/// Reads the active gameplay camera's right and forward vectors from `g_CamMgr`.
pub fn read_cam_basis(mem: &mut SafeMem, cam_mgr_global: usize) -> Option<(Vec3, Vec3)> {
    let cam: usize = mem.read(cam_mgr_global)?;
    if cam < 0x10000 {
        return None;
    }
    // Verified at `+0x84730`: `[cam + 0x180]` = right, `[cam + 0x190]` = forward.
    let rx: f32 = mem.read(cam + 0x180)?;
    let ry: f32 = mem.read(cam + 0x184)?;
    let rz: f32 = mem.read(cam + 0x188)?;
    let fx: f32 = mem.read(cam + 0x190)?;
    let fy: f32 = mem.read(cam + 0x194)?;
    let fz: f32 = mem.read(cam + 0x198)?;
    if !fx.is_finite() || !fy.is_finite() || !fz.is_finite() || !rx.is_finite() || !ry.is_finite() {
        return None;
    }
    Some((Vec3::new(rx, ry, rz), Vec3::new(fx, fy, fz)))
}

/// Collects live entity pointers from an Xbox `fwPool` (`+0x00 data`, `+0x08 stride`,
/// `+0x0c count`, `+0x28 flags`, `+0x30 occupied_mask`).
pub fn collect_pool_entities(mem: &mut SafeMem, pool_ptr_addr: usize, max_out: usize) -> Vec<usize> {
    let Some(pool) = mem.read::<usize>(pool_ptr_addr) else {
        return Vec::new();
    };
    if pool < 0x10000 || !mem.is_readable(pool, 0x38) {
        return Vec::new();
    }
    let Some(data) = mem.read::<usize>(pool) else { return Vec::new() };
    let Some(stride) = mem.read::<u32>(pool + 0x08) else { return Vec::new() };
    let Some(count) = mem.read::<u32>(pool + 0x0c) else { return Vec::new() };
    let Some(flags_ptr) = mem.read::<usize>(pool + 0x28) else { return Vec::new() };
    let Some(occupied_mask) = mem.read::<u32>(pool + 0x30) else { return Vec::new() };

    if data < 0x10000 || flags_ptr < 0x10000 || stride < 0xa0 || stride > 0x10000 || count == 0 || count > 65536 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count.min(max_out as u32) as usize);
    for i in 0..count as usize {
        if out.len() >= max_out {
            break;
        }
        let Some(fl) = mem.read::<u32>(flags_ptr + i * 4) else {
            break;
        };
        if (fl & occupied_mask) != occupied_mask {
            continue;
        }
        let ent = data + i * (stride as usize);
        if mem.is_readable(ent, 0xa0) {
            out.push(ent);
        }
    }
    out
}

/// Script reference (16 bytes, passed as 2 `u64` slots in `NativeCallContext`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptRef {
    pub lo: u64,
    pub hi: u64,
}

impl ScriptRef {
    pub fn is_valid(self) -> bool {
        self.lo != 0
    }
}

/// RAGE 9 native invocation context (`rcx` = single Microsoft x64 argument).
#[repr(C)]
pub struct NativeCallContext {
    pub args: *mut u64,
    pub ret: *mut u64,
    pub arg_count: i32,
    pub _pad: i32,
}

/// Runtime table of dynamically discovered GTA VI script natives (64-bit hash -> function addr).
pub struct NativeTable {
    handlers: HashMap<u64, usize>,
}

impl NativeTable {
    pub fn empty() -> Self {
        Self { handlers: HashMap::new() }
    }

    pub fn len(&self) -> usize {
        self.handlers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty()
    }

    pub fn get(&self, hash: u64) -> Option<usize> {
        self.handlers.get(&hash).copied()
    }

    /// Scans the mapped PE image's `.pdata` + `.text` for self-identifying native wrappers:
    ///   `cmp dword ptr [rcx + 0x10], 0` (`83 79 10 00`) near function entry,
    ///   followed by `movabs rXX, <u64 hash>` (`48 B8..BF <8 bytes>`).
    ///
    /// # Safety
    /// `[image_base, image_base + image_size)` must be a mapped PE64 image.
    pub unsafe fn scan_mapped_pe(image_base: usize, image_size: usize) -> Self {
        let mut handlers = HashMap::with_capacity(7200);
        if image_base == 0 || image_size < 0x1000 {
            return Self { handlers };
        }
        // SAFETY: caller guarantees mapped PE64 image `[image_base, image_base + image_size)`.
        let img = unsafe { std::slice::from_raw_parts(image_base as *const u8, image_size) };
        if img.len() < 0x40 || &img[0..2] != b"MZ" {
            return Self { handlers };
        }
        let pe_off = u32::from_le_bytes(img[0x3c..0x40].try_into().unwrap()) as usize;
        if pe_off + 24 > img.len() || &img[pe_off..pe_off + 4] != b"PE\0\0" {
            return Self { handlers };
        }
        let num_sec = u16::from_le_bytes(img[pe_off + 6..pe_off + 8].try_into().unwrap()) as usize;
        let opt_sz = u16::from_le_bytes(img[pe_off + 20..pe_off + 22].try_into().unwrap()) as usize;
        let sec_off = pe_off + 24 + opt_sz;

        let mut text_range: Option<(usize, usize)> = None;
        let mut pdata_range: Option<(usize, usize)> = None;
        for i in 0..num_sec {
            let o = sec_off + i * 40;
            if o + 40 > img.len() {
                break;
            }
            let name = &img[o..o + 8];
            let vsz = u32::from_le_bytes(img[o + 8..o + 12].try_into().unwrap()) as usize;
            let va = u32::from_le_bytes(img[o + 12..o + 16].try_into().unwrap()) as usize;
            let rsz = u32::from_le_bytes(img[o + 16..o + 20].try_into().unwrap()) as usize;
            let sz = vsz.max(rsz);
            if name.starts_with(b".text\0") {
                text_range = Some((va, (va + sz).min(image_size)));
            } else if name.starts_with(b".pdata\0") {
                pdata_range = Some((va, (va + sz).min(image_size)));
            }
        }
        let (Some((text_start, text_end)), Some((pdata_start, pdata_end))) = (text_range, pdata_range) else {
            return Self { handlers };
        };

        let mut p = pdata_start;
        while p + 12 <= pdata_end {
            let begin = u32::from_le_bytes(img[p..p + 4].try_into().unwrap()) as usize;
            let end = u32::from_le_bytes(img[p + 4..p + 8].try_into().unwrap()) as usize;
            p += 12;
            if begin == 0 && end == 0 {
                break;
            }
            if begin < text_start || end > text_end || end <= begin {
                continue;
            }
            let flen = (end - begin).min(0x200);
            let fbytes = &img[begin..begin + flen];
            let header_len = flen.min(0x38);
            // Match `cmp dword ptr [rcx + 0x10], 0` (`83 79 10 00`).
            if !fbytes[..header_len].windows(4).any(|w| w == [0x83, 0x79, 0x10, 0x00]) {
                continue;
            }
            // Extract the 64-bit native hash stamped in the negative-arg_count branch (`48 B8..BF <u64>`).
            let mut k = 0;
            while k + 10 <= fbytes.len() {
                if fbytes[k] == 0x48 && (0xb8..=0xbf).contains(&fbytes[k + 1]) {
                    let hash = u64::from_le_bytes(fbytes[k + 2..k + 10].try_into().unwrap());
                    if hash > 0x0001_0000_0000_0000 && (hash >> 56) != 0xff {
                        handlers.entry(hash).or_insert(image_base + begin);
                        break;
                    }
                }
                k += 1;
            }
        }
        Self { handlers }
    }

    /// Invokes a GTA VI native handler by hash with up to 16 `u64` arg slots and 4 `u64` ret slots.
    ///
    /// # Safety
    /// Must only be called on a game thread that owns a valid RAGE TLS block.
    pub unsafe fn invoke(&self, hash: u64, args: &[u64]) -> Option<[u64; 4]> {
        let addr = self.get(hash)?;
        let mut arg_buf = [0u64; 16];
        let count = args.len().min(arg_buf.len());
        arg_buf[..count].copy_from_slice(&args[..count]);
        let mut ret_buf = [0u64; 4];
        let mut ctx = NativeCallContext {
            args: arg_buf.as_mut_ptr(),
            ret: ret_buf.as_mut_ptr(),
            arg_count: count as i32,
            _pad: 0,
        };
        type NativeFn = unsafe extern "C" fn(*mut NativeCallContext);
        // SAFETY: `addr` was discovered in mapped `.text` as a RAGE native wrapper.
        let func: NativeFn = unsafe { std::mem::transmute(addr) };
        unsafe { func(&mut ctx as *mut NativeCallContext) };
        Some(ret_buf)
    }
}

#[inline]
pub fn f32_slot(v: f32) -> u64 {
    v.to_bits() as u64
}

/// Packs a 3D vector into the two 64-bit slots (16-byte `xmmword`: `[x, y, z, 0]`)
/// expected by RAGE 9 vector-taking script natives such as `SET_ENTITY_COORDS`
/// and `SET_ENTITY_VELOCITY`.
#[inline]
pub fn vec3_slots(v: Vec3) -> [u64; 2] {
    let lo = u64::from(v.x.to_bits()) | (u64::from(v.y.to_bits()) << 32);
    let hi = u64::from(v.z.to_bits());
    [lo, hi]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sector_coordinate_roundtrip() {
        for &(wx, wy) in &[(0.0f32, 0.0), (1960.39, 1571.35), (-8051.93, -6785.79), (-2351.63, -5522.83)] {
            let (lx, ly, sx, sy) = world_to_sector(wx, wy);
            assert!(lx.abs() <= SECTOR_SIZE * 0.5 + 1e-3);
            assert!(ly.abs() <= SECTOR_SIZE * 0.5 + 1e-3);
            let (rx, ry) = sector_to_world(lx, ly, sx, sy);
            assert!((rx - wx).abs() < 1e-3, "{rx} vs {wx}");
            assert!((ry - wy).abs() < 1e-3, "{ry} vs {wy}");
        }
    }

    #[test]
    fn vec3_slots_pack_f32x4() {
        let v = Vec3::new(1.5, -2.25, 42.0);
        let slots = vec3_slots(v);
        let bytes: [u8; 16] = unsafe { std::mem::transmute(slots) };
        assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), 1.5);
        assert_eq!(f32::from_le_bytes(bytes[4..8].try_into().unwrap()), -2.25);
        assert_eq!(f32::from_le_bytes(bytes[8..12].try_into().unwrap()), 42.0);
        assert_eq!(f32::from_le_bytes(bytes[12..16].try_into().unwrap()), 0.0);
    }
}
