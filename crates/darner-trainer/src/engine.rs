//! Per-frame RAGE engine tick hook and live trainer execution.
//!
//! All game memory mutations and GTA VI native calls execute strictly inside
//! the hooked game update tick (`on_tick`), consuming commands queued by the
//! D3D12 overlay UI and publishing periodic `Snapshot` updates.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::hash::joaat;
use crate::memory::{
    NativeTable, SafeMem, ScriptRef, Vec3, collect_pool_entities, f32_slot, read_cam_basis, read_entity_forward,
    read_entity_handle, read_entity_pos, teleport_entity, vec3_slots,
};
use crate::offsets::{BuildOffsets, id, native, offsets_for_blake3};
use crate::presets::append_saved_location;
use crate::state::{
    ClothingCatalogItem, Command, LiveItemEntry, ModOption, SavedOutfit, Toggles, WardrobePiece, WeatherItem, hub,
    is_enabled_env, is_menu_open, latest_pad_sample, presets, reload_saved_locations, set_toast_bi, set_toast_level,
};

struct EngineRuntime {
    base: usize,
    offs: &'static BuildOffsets,
    natives: NativeTable,
    state: Mutex<TickInternal>,
}

struct PendingPedSpawn {
    hash: u64,
    label: String,
    as_npc: bool,
    remove_old: bool,
    old_ped: usize,
    ticks_left: u32,
}

struct PendingOutfit {
    handle: u32,
    apply_target_ped: usize,
    apply_target_handle: u32,
    for_nearest: bool,
    ticks_left: u32,
    label_zh: String,
    label_en: String,
}

struct PendingModQueue {
    hashes: VecDeque<u32>,
    total: usize,
    done: usize,
    cooldown: u32,
}

struct TickInternal {
    last_tick_time: Option<Instant>,
    last_god_mode: bool,
    last_veh_god_mode: bool,
    last_veh_god_ref: ScriptRef,
    last_no_clip: bool,
    last_invisible: bool,
    last_time_scale: f32,
    last_sprint_mult: f32,
    last_never_wanted: bool,
    last_ped_density: f32,
    last_veh_density: f32,
    last_jump_held: bool,
    preset_cursor: usize,
    pending_spawn_handle: Option<u32>,
    pending_spawn_ticks: u32,
    pending_ped_spawn: Option<PendingPedSpawn>,
    pending_outfit: Option<PendingOutfit>,
    pending_mods: Option<PendingModQueue>,
    weathers_loaded: bool,
    live_items_loaded: bool,
    meteor_cooldown: u32,
    meteor_rng: u32,
}

impl Default for TickInternal {
    fn default() -> Self {
        Self {
            last_tick_time: None,
            last_god_mode: false,
            last_veh_god_mode: false,
            last_veh_god_ref: ScriptRef::default(),
            last_no_clip: false,
            last_invisible: false,
            last_time_scale: 1.0,
            last_sprint_mult: 1.0,
            last_never_wanted: false,
            last_ped_density: 1.0,
            last_veh_density: 1.0,
            last_jump_held: false,
            preset_cursor: 0,
            pending_spawn_handle: None,
            pending_spawn_ticks: 0,
            pending_ped_spawn: None,
            pending_outfit: None,
            pending_mods: None,
            weathers_loaded: false,
            live_items_loaded: false,
            meteor_cooldown: 0,
            meteor_rng: 0x1357_9bdf,
        }
    }
}

static ENGINE: OnceLock<EngineRuntime> = OnceLock::new();
static IN_TICK: AtomicBool = AtomicBool::new(false);
static TICK_COUNTER: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Static callback bridges for Xbox `give_item_core` & `appearance_build`.
// ---------------------------------------------------------------------------

static TX_GATE_DUMMY: [u8; 64] = [0u8; 64];

static INV_RESTORE_PTR: AtomicU64 = AtomicU64::new(0);
static INV_RESTORE_OWNER: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn inv_noop_cb() -> u64 {
    0
}

unsafe extern "C" fn inv_restore_owner_cb() -> u64 {
    let inv = INV_RESTORE_PTR.load(Ordering::Acquire) as usize;
    if inv >= 0x10000 {
        let orig = INV_RESTORE_OWNER.load(Ordering::Relaxed);
        // SAFETY: `inv` is the validated `CInventory*` whose owner_id at `+0x8` is restored mid-transaction.
        unsafe { ((inv + 8) as *mut u32).write_volatile(orig) };
    }
    0
}

#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct RageCallback {
    ctx: usize,
    fn_ptr: usize,
    copy_fn: usize,
    destroy_fn: usize,
}

impl RageCallback {
    const fn zeroed() -> Self {
        Self { ctx: 0, fn_ptr: 0, copy_fn: 0, destroy_fn: 0 }
    }
}

static OUTFIT_CTX_HANDLE: AtomicU32 = AtomicU32::new(0);
/// 0 = idle/pending, 1 = build succeeded, 2 = build failed.
static OUTFIT_CB_STATE: AtomicU32 = AtomicU32::new(0);
static OUTFIT_CB_HANDLE: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn outfit_copy_u32_cb(dst: *mut u32, src: *const u32) {
    if !dst.is_null() && !src.is_null() {
        // SAFETY: RAGE copies the 4-byte handle from `ctx` into its 16-byte aligned inline storage.
        unsafe { dst.write(*src) };
    }
}

unsafe extern "C" fn outfit_destroy_noop_cb(_ptr: *mut u8) {}

unsafe extern "C" fn outfit_ok_cb(ctx: *const u32) {
    let h = if !ctx.is_null() { unsafe { *ctx } } else { 0 };
    OUTFIT_CB_HANDLE.store(h, Ordering::Relaxed);
    OUTFIT_CB_STATE.store(1, Ordering::Release);
}

unsafe extern "C" fn outfit_fail_cb(ctx: *const u32) {
    let h = if !ctx.is_null() { unsafe { *ctx } } else { 0 };
    OUTFIT_CB_HANDLE.store(h, Ordering::Relaxed);
    OUTFIT_CB_STATE.store(2, Ordering::Release);
}

/// Installs the trainer native scanner and per-frame tick hook on a mapped title image.
///
/// # Safety
/// Must be called after `image` is mapped and before title code starts running.
pub unsafe fn install(image_base: usize, image_size: usize, build_blake3: &str) -> bool {
    if !is_enabled_env() {
        tracing::info!("trainer disabled (DARNER_TRAINER=0)");
        return false;
    }
    let Some(offs) = offsets_for_blake3(build_blake3) else {
        tracing::info!(blake3 = build_blake3, "trainer: build offsets not configured");
        return false;
    };

    let p = presets();
    reload_saved_locations();

    // SAFETY: caller guarantees `[image_base, image_base + image_size)` is the mapped title PE.
    let natives = unsafe { NativeTable::scan_mapped_pe(image_base, image_size) };
    let native_count = natives.len();

    let hook_addr = image_base + offs.tick_rva;
    // SAFETY: `hook_addr` is inside the mapped title `.text`, checked against `tick_prologue`
    // before patching, and no title code is running yet.
    match unsafe { darner_loader::callhook::hook_entry(hook_addr, offs.tick_prologue, on_tick_trampoline) } {
        Ok(()) => {
            let _ = ENGINE.set(EngineRuntime {
                base: image_base,
                offs,
                natives,
                state: Mutex::new(TickInternal::default()),
            });
            if let Ok(mut snap) = hub().snapshot.lock() {
                snap.installed = true;
                snap.native_count = native_count;
            }
            println!(
                "trainer        ready: {} natives, hook +0x{:x} ({}, presets: {} locs / {} vehs / {} peds / {} items)",
                native_count,
                offs.tick_rva,
                if p.loaded_from_disk { "loaded" } else { "dynamic-only" },
                p.locations.len(),
                p.vehicles.len(),
                p.peds.len(),
                p.items.len(),
            );
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, rva = format_args!("+0x{:x}", offs.tick_rva), "trainer tick hook failed");
            false
        }
    }
}

unsafe extern "C" fn on_tick_trampoline(_regs: *mut darner_loader::callhook::Regs) {
    if IN_TICK
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let _ = std::panic::catch_unwind(run_tick);
    IN_TICK.store(false, Ordering::Release);
}

fn run_tick() {
    let Some(eng) = ENGINE.get() else {
        return;
    };
    let tick = TICK_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;

    let mut mem = SafeMem::new();
    let Some(ped) = mem.read::<usize>(eng.base + eng.offs.player_ped) else {
        return;
    };
    if ped < 0x10000 || !mem.is_readable(ped, 0xa0) {
        if tick % 30 == 0
            && let Ok(mut s) = hub().snapshot.lock()
        {
            s.tick_count = tick;
            s.in_world = false;
        }
        return;
    }

    let ped_ref = make_script_ref(eng, ped);
    let veh = current_vehicle(eng, &mut mem, ped);
    let veh_ref = veh.map(|v| make_script_ref(eng, v)).unwrap_or_default();

    let Ok(mut st) = eng.state.lock() else {
        return;
    };
    let now = Instant::now();
    let dt = st
        .last_tick_time
        .replace(now)
        .map(|prev| now.saturating_duration_since(prev).as_secs_f32().clamp(0.001, 0.1))
        .unwrap_or(1.0 / 60.0);

    // One-time live discovery when entering the world.
    if !st.weathers_loaded && tick >= 10 {
        st.weathers_loaded = true;
        refresh_weathers(eng, &mut mem);
    }
    if !st.live_items_loaded && tick >= 20 {
        st.live_items_loaded = true;
        load_live_items(eng, &mut mem, false);
    }

    let toggles = crate::state::toggles();

    // Check pending async cheat-spawned vehicle -> auto-warp inside if enabled.
    if st.pending_spawn_ticks > 0 {
        st.pending_spawn_ticks -= 1;
        if let Some(cur_h) = mem.read::<u32>(eng.base + eng.offs.cheat_last_veh_handle)
            && cur_h != 0
            && cur_h != u32::MAX
            && Some(cur_h) != st.pending_spawn_handle
        {
            st.pending_spawn_handle = Some(cur_h);
            st.pending_spawn_ticks = 0;
            if toggles.spawn_inside_veh
                && let Some(new_veh) = resolve_veh_handle(eng, &mut mem, cur_h)
            {
                let new_ref = make_script_ref(eng, new_veh);
                if ped_ref.is_valid() && new_ref.is_valid() {
                    invoke_void(
                        eng,
                        native::SET_PED_INTO_VEHICLE,
                        &[ped_ref.lo, ped_ref.hi, new_ref.lo, new_ref.hi, (-1i32) as u32 as u64],
                    );
                    set_toast_bi("已刷出载具并自动上车", "Spawned & warped into vehicle");
                }
            }
        }
    }

    // Poll async ped streaming & CREATE_PED spawn / model swap.
    poll_pending_ped_spawn(eng, &mut mem, &mut st, ped);

    // Poll async Xbox Appearance build & apply (Strip / Remove Category / Equip Piece / Copy / Outfit).
    poll_appearance_job(eng, &mut mem, &mut st, ped);

    // Poll paced Mod Shop Max Upgrade queue so vehicle look rebuilds cleanly without dropping parts.
    poll_pending_mods(eng, &mut mem, &mut st, veh, veh_ref);

    // Drain & execute queued one-shot commands.
    let queued: Vec<Command> = hub()
        .commands
        .lock()
        .map(|mut q| q.drain(..).collect())
        .unwrap_or_default();
    for cmd in queued {
        execute_command(eng, &mut mem, &mut st, &toggles, ped, ped_ref, veh, veh_ref, cmd);
    }

    // Apply continuous toggles.
    apply_toggles(eng, &mut mem, &mut st, &toggles, ped, ped_ref, veh, veh_ref, dt);

    // Publish live telemetry snapshot (~10 Hz).
    if tick % 6 == 0 || tick == 1 {
        update_snapshot(eng, &mut mem, tick, ped, veh);
    }
}

fn invoke_raw(eng: &EngineRuntime, hash: u64, args: &[u64]) -> Option<[u64; 4]> {
    // SAFETY: called only on the hooked game engine tick thread.
    unsafe { eng.natives.invoke(hash, args) }
}

fn invoke_void(eng: &EngineRuntime, hash: u64, args: &[u64]) -> bool {
    invoke_raw(eng, hash, args).is_some()
}

fn make_script_ref(eng: &EngineRuntime, ent: usize) -> ScriptRef {
    if ent < 0x10000 {
        return ScriptRef::default();
    }
    type MakeRefFn = unsafe extern "C" fn(usize, *mut ScriptRef, u32) -> *mut ScriptRef;
    let mut out = ScriptRef::default();
    // SAFETY: `make_script_ref` verified for this build; `ent` was validated readable.
    let func: MakeRefFn = unsafe { std::mem::transmute(eng.base + eng.offs.make_script_ref) };
    unsafe { func(ent, &mut out as *mut ScriptRef, 2) };
    out
}

fn current_vehicle(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize) -> Option<usize> {
    if let Some(v) = mem.read::<usize>(eng.base + eng.offs.player_vehicle)
        && v >= 0x10000
        && mem.is_readable(v, 0xa0)
    {
        return Some(v);
    }
    let handle = read_entity_handle(mem, ped)?;
    type GetPedVehFn = unsafe extern "C" fn(u32) -> usize;
    let func: GetPedVehFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_ped_vehicle_by_handle) };
    let v = unsafe { func(handle) };
    if v >= 0x10000 && mem.is_readable(v, 0xa0) {
        return Some(v);
    }
    None
}

fn resolve_veh_handle(eng: &EngineRuntime, mem: &mut SafeMem, handle: u32) -> Option<usize> {
    type ResolveVehFn = unsafe extern "C" fn(u32) -> usize;
    let func: ResolveVehFn = unsafe { std::mem::transmute(eng.base + eng.offs.resolve_veh_handle) };
    let v = unsafe { func(handle) };
    (v >= 0x10000 && mem.is_readable(v, 0xa0)).then_some(v)
}

fn get_player_info(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize) -> Option<usize> {
    type GetInfoFn = unsafe extern "C" fn(usize) -> usize;
    let func: GetInfoFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_player_info) };
    let info = unsafe { func(ped) };
    (info >= 0x10000 && mem.is_readable(info, 0x6000)).then_some(info)
}

fn read_wanted_level(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize) -> i32 {
    if let Some(info) = get_player_info(eng, mem, ped)
        && let Some(lvl) = mem.read::<i32>(info + 0x5f2c)
    {
        return lvl.clamp(0, 6);
    }
    0
}

fn set_wanted_level(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize, level: i32) {
    let clamped = level.clamp(0, 6);
    if clamped == 0
        && let Some(info) = get_player_info(eng, mem, ped)
    {
        type ClearFn = unsafe extern "C" fn(usize);
        let clear_full: ClearFn = unsafe { std::mem::transmute(eng.base + eng.offs.clear_wanted_full) };
        unsafe { clear_full(info) };
    }
    type SetWantedFn = unsafe extern "C" fn(usize, i32, u32, u8, u8);
    let func: SetWantedFn = unsafe { std::mem::transmute(eng.base + eng.offs.set_wanted_level) };
    unsafe { func(ped, clamped, 0, 1, 1) };
}

fn refresh_weathers(eng: &EngineRuntime, mem: &mut SafeMem) {
    let mgr = eng.base + eng.offs.weather_mgr;
    let Some(arr_ptr) = mem.read::<usize>(mgr + 0x88) else { return };
    let Some(count) = mem.read::<u16>(mgr + 0x90) else { return };
    if arr_ptr < 0x10000 || count == 0 || count > 256 {
        return;
    }
    let p = presets();
    let mut name_by_hash = HashMap::new();
    for w in &p.weathers {
        name_by_hash.insert(joaat(w), w.clone());
    }
    let mut list = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let Some(h) = mem.read::<u32>(arr_ptr + i * 16) else { break };
        if h == 0 {
            continue;
        }
        let name = name_by_hash
            .get(&h)
            .cloned()
            .unwrap_or_else(|| format!("0x{h:08X}"));
        list.push(WeatherItem { hash: h, name });
    }
    if let Ok(mut snap) = hub().snapshot.lock() {
        snap.weathers = list;
    }
}

/// Dynamically enumerates live registered items in `CInventoryCatalogueManager (+0x9df78e0)`
/// (`+0x58` array pointer, `+0x60` u16 count, stride `0x68`, `[entry+0]` = item hash).
fn load_live_items(eng: &EngineRuntime, mem: &mut SafeMem, announce: bool) {
    let p = presets();
    let mut name_by_hash: HashMap<u32, String> = HashMap::with_capacity(p.items.len());
    for it in &p.items {
        name_by_hash.insert(it.hash, it.name.clone());
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(mgr) = mem.read::<usize>(eng.base + eng.offs.inv_catalogue_mgr)
        && mgr >= 0x10000
        && mem.is_readable(mgr, 0x68)
        && let Some(arr) = mem.read::<usize>(mgr + 0x58)
        && let Some(count) = mem.read::<u16>(mgr + 0x60)
        && arr >= 0x10000
        && count > 0
        && count <= 8192
    {
        for i in 0..count as usize {
            let entry = arr + i * 0x68;
            let Some(h) = mem.read::<u32>(entry) else { break };
            if h == 0 || !seen.insert(h) {
                continue;
            }
            let name = name_by_hash
                .get(&h)
                .cloned()
                .unwrap_or_else(|| format!("物品 0x{h:08X}"));
            out.push(LiveItemEntry { hash: h, name });
        }
    }

    // Merge any preset items not already present so search always covers both live & preset lists.
    for it in &p.items {
        if seen.insert(it.hash) {
            out.push(LiveItemEntry { hash: it.hash, name: it.name.clone() });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    let n = out.len();
    if let Ok(mut snap) = hub().snapshot.lock() {
        snap.live_items = out;
    }
    if announce {
        set_toast_bi(
            format!("已同步游戏实时物品目录（共 {n} 项）"),
            format!("Synced live item catalogue ({n} items)"),
        );
    }
}

// ---------------------------------------------------------------------------
// Inventory, Transaction Gate (`+0xabb6920`), Weapons/Items & Cash
// ---------------------------------------------------------------------------

fn read_cash(eng: &EngineRuntime) -> (i64, i64) {
    type CashFn = unsafe extern "C" fn() -> i64;
    let f_hand: CashFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_cash_hand) };
    let f_total: CashFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_cash_total) };
    let hand = unsafe { f_hand() };
    let total = unsafe { f_total() };
    (hand, total)
}

fn get_ped_inventory(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize) -> Option<usize> {
    let handle = read_entity_handle(mem, ped)?;
    type GetInvFn = unsafe extern "C" fn(u32) -> usize;
    let get_inv: GetInvFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_ped_inv) };
    let inv = unsafe { get_inv(handle) };
    (inv >= 0x10000 && mem.is_readable(inv, 0x20)).then_some(inv)
}

/// Temporarily unlocks the 4-slot Xbox transaction gate (`base + 0xabb6920`, stride `0xc58`)
/// checked by `+0x52d3cd0` -> `+0x52d3d60`, executes `f`, and restores all `0x3190` bytes.
fn with_tx_gate_unlocked<R>(eng: &EngineRuntime, mem: &mut SafeMem, f: impl FnOnce(&mut SafeMem) -> R) -> R {
    const GATE_SIZE: usize = 0x3190;
    const GATE_STRIDE: usize = 0xc58;
    let gate = eng.base + eng.offs.tx_gate;
    if !mem.is_readable(gate, GATE_SIZE) {
        return f(mem);
    }

    let mut backup = vec![0u8; GATE_SIZE];
    // SAFETY: validated `[gate, gate + GATE_SIZE)` readable in mapped `.data` / `.bss`.
    unsafe {
        std::ptr::copy_nonoverlapping(gate as *const u8, backup.as_mut_ptr(), GATE_SIZE);
    }

    let dummy_addr = TX_GATE_DUMMY.as_ptr() as usize;
    let _ = mem.write(gate + 0x04, 3u32);
    for i in 0..4usize {
        let ptr_off = 0xc80 + i * GATE_STRIDE;
        if mem.read::<usize>(gate + ptr_off) == Some(0) {
            let _ = mem.write(gate + ptr_off, dummy_addr);
        }
        let blk_off = 0x60 + i * GATE_STRIDE;
        if mem.read::<i64>(gate + blk_off) == Some(-1) {
            let _ = mem.write(gate + blk_off, 1i64);
        }
        if mem.read::<u32>(gate + blk_off + 8) == Some(0x2aa) {
            let _ = mem.write(gate + blk_off + 8, 0u32);
        }
        let _ = mem.write(gate + blk_off + 0x10, 0u16);
    }

    let res = f(mem);

    // SAFETY: unconditionally restore the exact original bytes of `tx_gate`.
    unsafe {
        std::ptr::copy_nonoverlapping(backup.as_ptr(), gate as *mut u8, GATE_SIZE);
    }
    res
}

/// Calls Xbox `give_item_core (+0x4dd290)` with `tx_gate` unlocked and `0xc0000001` owner fallback.
fn give_item_with_gate(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize, item_hash: u32) -> u32 {
    #[repr(C, align(16))]
    struct CbBuf([u8; 0x80]);
    type GiveFn = unsafe extern "C" fn(
        *mut u32,
        usize,
        u32,
        u32,
        u8,
        u8,
        *mut CbBuf,
        *mut CbBuf,
        *mut CbBuf,
    ) -> u32;
    let func: GiveFn = unsafe { std::mem::transmute(eng.base + eng.offs.give_item_core) };

    with_tx_gate_unlocked(eng, mem, |mem| {
        let mut out_txn: u32 = 0;
        let mut buf1 = CbBuf([0u8; 0x80]);
        let mut buf2 = CbBuf([0u8; 0x80]);
        let mut buf3 = CbBuf([0u8; 0x80]);
        unsafe {
            func(
                &mut out_txn,
                ped,
                item_hash,
                id::TXN_GIVE_ITEM,
                0,
                0,
                &mut buf1,
                &mut buf2,
                &mut buf3,
            );
        }
        if out_txn != 0 {
            return out_txn;
        }

        let Some(inv) = get_ped_inventory(eng, mem, ped) else {
            return 0;
        };
        let Some(orig_owner) = mem.read::<u32>(inv + 8) else {
            return 0;
        };
        if orig_owner == id::INV_OWNER_MAIN {
            return 0;
        }

        let mut buf1 = CbBuf([0u8; 0x80]);
        let mut buf2 = CbBuf([0u8; 0x80]);
        let mut buf3 = CbBuf([0u8; 0x80]);
        let noop_bytes = (inv_noop_cb as *const () as usize as u64).to_le_bytes();
        let restore_bytes = (inv_restore_owner_cb as *const () as usize as u64).to_le_bytes();
        buf1.0[0x50..0x58].copy_from_slice(&noop_bytes);
        buf1.0[0x58..0x60].copy_from_slice(&restore_bytes);
        buf1.0[0x60..0x68].copy_from_slice(&noop_bytes);

        INV_RESTORE_OWNER.store(orig_owner, Ordering::Relaxed);
        INV_RESTORE_PTR.store(inv as u64, Ordering::Release);
        let _ = mem.write(inv + 8, id::INV_OWNER_MAIN);

        unsafe {
            func(
                &mut out_txn,
                ped,
                item_hash,
                id::TXN_GIVE_ITEM,
                0,
                0,
                &mut buf1,
                &mut buf2,
                &mut buf3,
            );
        }

        let _ = mem.write(inv + 8, orig_owner);
        INV_RESTORE_PTR.store(0, Ordering::Release);
        out_txn
    })
}

struct CashEntry {
    item_ptr: usize,
    amount: i64,
    loc_hash: u32,
}

fn find_cash_items_in_inventory(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize) -> Vec<CashEntry> {
    let mut found = Vec::new();
    let Some(inv) = get_ped_inventory(eng, mem, ped) else {
        return found;
    };
    let Some(inv_data) = mem.read::<usize>(inv + 0x10) else {
        return found;
    };
    if inv_data < 0x10000 || !mem.is_readable(inv_data, 0x78) {
        return found;
    }
    let groups_count = mem.read::<u32>(inv_data + 0x60).unwrap_or(0) as usize;
    let groups_ptr = mem.read::<usize>(inv_data + 0x68).unwrap_or(0);
    if groups_count == 0 || groups_count > 4096 || groups_ptr < 0x10000 {
        return found;
    }

    let mut seen_ptrs = HashSet::new();
    for g in 0..groups_count {
        let group = groups_ptr + g * 0x190;
        if !mem.is_readable(group, 0x190) {
            break;
        }
        for slot in 0..16usize {
            let Some(ctrl) = mem.read::<i8>(group + slot) else { break };
            if ctrl < 0 {
                continue;
            }
            let Some(bucket) = mem.read::<usize>(group + 0x20 + slot * 0x18) else { continue };
            if bucket < 0x10000 || !mem.is_readable(bucket, 0x48) {
                continue;
            }

            if let Some(items_arr) = mem.read::<usize>(bucket + 0x08)
                && let Some(items_cnt) = mem.read::<u16>(bucket + 0x10)
                && items_arr >= 0x10000
                && items_cnt > 0
                && items_cnt <= 256
                && mem.is_readable(items_arr, (items_cnt as usize) * 8)
            {
                for i in 0..items_cnt as usize {
                    let Some(item_ptr) = mem.read::<usize>(items_arr + i * 8) else { break };
                    if item_ptr < 0x10000 || !mem.is_readable(item_ptr, 0x48) {
                        continue;
                    }
                    if let Some(def_ptr) = mem.read::<usize>(item_ptr + 0x38)
                        && def_ptr >= 0x10000
                        && mem.read::<u32>(def_ptr + 8) == Some(id::CASH_ITEM)
                        && seen_ptrs.insert(item_ptr)
                    {
                        let amount = mem.read::<i64>(item_ptr + 0x18).unwrap_or(0);
                        let loc_hash = mem.read::<u32>(item_ptr + 0x40).unwrap_or(0);
                        found.push(CashEntry { item_ptr, amount, loc_hash });
                    }
                }
            }

            if let Some(def_ptr) = mem.read::<usize>(bucket + 0x38)
                && def_ptr >= 0x10000
                && mem.read::<u32>(def_ptr + 8) == Some(id::CASH_ITEM)
                && seen_ptrs.insert(bucket)
            {
                let amount = mem.read::<i64>(bucket + 0x18).unwrap_or(0);
                let loc_hash = mem.read::<u32>(bucket + 0x40).unwrap_or(0);
                found.push(CashEntry { item_ptr: bucket, amount, loc_hash });
            }
        }
    }
    found
}

fn set_hand_cash_exact(
    eng: &EngineRuntime,
    mem: &mut SafeMem,
    ped: usize,
    target: i64,
) -> Result<(i64, i64, i64), (&'static str, &'static str)> {
    let target = target.clamp(0, 999_999_999);
    let (before_hand, _) = read_cash(eng);

    let mut entries = find_cash_items_in_inventory(eng, mem, ped);
    if entries.is_empty() && target > 0 {
        let _ = give_item_with_gate(eng, mem, ped, id::CASH_ITEM);
        entries = find_cash_items_in_inventory(eng, mem, ped);
    }

    if entries.is_empty() {
        return Err(("未找到角色背包现金条目（请先进入自由探索状态）", "No cash item entry found in ped inventory"));
    }

    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&i| {
        let e = &entries[i];
        if e.loc_hash == id::CASH_LOC_HAND {
            0u8
        } else if e.amount == before_hand {
            1u8
        } else {
            2u8
        }
    });

    let mut final_pair = read_cash(eng);
    let mut verified = false;
    for &idx in &order {
        let e = &entries[idx];
        let orig_amt = e.amount;
        if !mem.write(e.item_ptr + 0x18, target) {
            continue;
        }
        let (h, t) = read_cash(eng);
        if h == target || (target != before_hand && h != before_hand) {
            final_pair = (h, t);
            verified = true;
            break;
        }
        let _ = mem.write(e.item_ptr + 0x18, orig_amt);
    }

    if !verified && !order.is_empty() {
        let e = &entries[order[0]];
        if !mem.write(e.item_ptr + 0x18, target) {
            return Err(("写入背包现金内存失败", "Failed to write inventory cash quantity"));
        }
        final_pair = read_cash(eng);
    }

    let (after_hand, after_total) = final_pair;
    if let Ok(mut s) = hub().snapshot.lock() {
        s.cash_hand = after_hand;
        s.cash_total = after_total;
    }
    Ok((before_hand, after_hand, after_total))
}

fn set_entity_velocity(eng: &EngineRuntime, ent_ref: ScriptRef, v: Vec3) {
    if ent_ref.is_valid() {
        let [vlo, vhi] = vec3_slots(v);
        invoke_void(eng, native::SET_ENTITY_VELOCITY, &[ent_ref.lo, ent_ref.hi, vlo, vhi]);
    }
}

// ---------------------------------------------------------------------------
// Vehicle Doors (`get_veh_door_comp +0x4f1bf10` + `set_veh_door_angle +0x1aba480`)
// ---------------------------------------------------------------------------

fn set_vehicle_door_state(eng: &EngineRuntime, mem: &mut SafeMem, veh: usize, door_id: i32, open: bool) -> bool {
    let Some(handle) = read_entity_handle(mem, veh) else {
        return false;
    };
    type GetDoorCompFn = unsafe extern "C" fn(u32) -> usize;
    type SetDoorAngleFn = unsafe extern "C" fn(usize, f32, u32, *mut u32, usize, u8);
    let get_comp: GetDoorCompFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_veh_door_comp) };
    let set_angle: SetDoorAngleFn = unsafe { std::mem::transmute(eng.base + eng.offs.set_veh_door_angle) };

    let comp = unsafe { get_comp(handle) };
    if comp < 0x10000 || !mem.is_readable(comp, 0x38) {
        return false;
    }
    let count = mem.read::<i32>(comp + 0x24).unwrap_or(0);
    let arr = mem.read::<usize>(comp + 0x30).unwrap_or(0);
    if count <= 0 || count > 64 || arr < 0x10000 {
        return false;
    }

    let angle = if open { 1.0f32 } else { 0.0f32 };
    let instant = if open { 0u8 } else { 1u8 };
    let mut changed = false;
    for i in 0..count as usize {
        let part = arr + i * 0xc0;
        if !mem.is_readable(part, 0x70) {
            break;
        }
        let pid = mem.read::<i32>(part + 0x60).unwrap_or(-1);
        if door_id < 0 || pid == door_id {
            let mut flags = 0u32;
            // SAFETY: verified signature from Xbox `+0x1aba410..+0x1aba437`.
            unsafe { set_angle(part, angle, 0, &mut flags as *mut u32, 0, instant) };
            changed = true;
            if door_id >= 0 {
                break;
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// Mod Shop (`g_VehLookSetDB +0xa922f20`, `ExpandLookSet +0x32ec820`, Force Refresh)
// ---------------------------------------------------------------------------

#[repr(C, align(16))]
struct ExpandLookSetOut {
    capacity: u32,
    count: u32,
    ptr: *mut u32,
}

fn force_refresh_vehicle_look(eng: &EngineRuntime, mem: &mut SafeMem, veh: usize) -> bool {
    let Some(veh_handle) = read_entity_handle(mem, veh) else {
        return false;
    };
    type GetVehLookFn = unsafe extern "C" fn(u32) -> usize;
    let get_look: GetVehLookFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_veh_look_comp) };
    let look_comp = unsafe { get_look(veh_handle) };
    if look_comp < 0x10000 || !mem.is_readable(look_comp, 0x4f0) {
        return false;
    }
    // Verified at Xbox `+0x3d1e985..+0x3d1e995`: calls `vtable[4](look_comp)` and sets `look_comp[+0x4e9] |= 2`.
    if let Some(vtbl) = mem.read::<usize>(look_comp)
        && vtbl >= 0x10000
        && let Some(commit_fn_addr) = mem.read::<usize>(vtbl + 0x20)
        && commit_fn_addr >= 0x10000
    {
        type CommitFn = unsafe extern "C" fn(usize);
        let commit: CommitFn = unsafe { std::mem::transmute(commit_fn_addr) };
        unsafe { commit(look_comp) };
    }
    if let Some(flags) = mem.read::<u8>(look_comp + 0x4e9) {
        let _ = mem.write(look_comp + 0x4e9, flags | 2);
    }
    true
}

fn load_mod_shop(eng: &EngineRuntime, mem: &mut SafeMem, veh: Option<usize>, veh_ref: ScriptRef) {
    let Some(v) = veh else {
        if let Ok(mut s) = hub().snapshot.lock() {
            s.mod_options.clear();
            s.mod_status_zh = "请先进入一辆载具".to_string();
            s.mod_status_en = "Sit in a vehicle first".to_string();
        }
        set_toast_level(2, "改装店：请先进入一辆载具", "Mod Shop: sit in a vehicle first");
        return;
    };

    let mut options = Vec::new();
    let mut seen = HashSet::new();
    let p = presets();

    let check_fitted = |h: u32| -> bool {
        if veh_ref.is_valid() {
            invoke_raw(eng, native::HAS_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)])
                .map(|r| (r[0] & 0xff) != 0)
                .unwrap_or(false)
        } else {
            false
        }
    };

    let push_recipe = |options: &mut Vec<ModOption>, seen: &mut HashSet<u32>, h: u32, cat_hash: u32| {
        if h == 0 || !seen.insert(h) {
            return;
        }
        let fitted = check_fitted(h);
        let name = p
            .lookup_recipe_name(h)
            .map(str::to_string)
            .unwrap_or_else(|| format!("改装项 0x{h:08X}"));
        options.push(ModOption { hash: h, name, category_hash: cat_hash, fitted });
    };

    let recipe_base = mem.read::<usize>(eng.base + eng.offs.recipe_db).unwrap_or(0);

    // Strategy 1: exact Xbox LookSet expansion for the current vehicle.
    if let Some(veh_handle) = read_entity_handle(mem, v)
        && recipe_base >= 0x10000
    {
        type GetVehLookFn = unsafe extern "C" fn(u32) -> usize;
        let get_look: GetVehLookFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_veh_look_comp) };
        let look_comp = unsafe { get_look(veh_handle) };
        if look_comp >= 0x10000
            && mem.is_readable(look_comp, 0x300)
            && let Some(look_set_hash) = mem.read::<u32>(look_comp + 0x2e0)
            && look_set_hash != 0
            && let Some(ls_db) = mem.read::<usize>(eng.base + eng.offs.veh_look_set_db)
            && ls_db >= 0x10000
            && let Some(count) = mem.read::<u32>(ls_db + 0x14)
            && let Some(offs_ptr) = mem.read::<usize>(ls_db + 0x18)
            && offs_ptr >= 0x10000
        {
            let limit = (count as usize).min(4096);
            for i in 0..limit {
                let Some(rel) = mem.read::<u32>(offs_ptr + i * 4) else { break };
                if rel == 0 {
                    continue;
                }
                let entry = recipe_base + (rel as usize);
                if !mem.is_readable(entry, 0x30) {
                    continue;
                }
                let kind = mem.read::<u8>(entry + 0x19).unwrap_or(0);
                let hash = mem.read::<u32>(entry + 0x20).unwrap_or(0);
                if kind == 1 && hash == look_set_hash {
                    type ExpandFn = unsafe extern "C" fn(usize, *mut ExpandLookSetOut);
                    type RageFreeFn = unsafe extern "C" fn(*mut u32);
                    let expand: ExpandFn = unsafe { std::mem::transmute(eng.base + eng.offs.expand_look_set) };
                    let rfree: RageFreeFn = unsafe { std::mem::transmute(eng.base + eng.offs.rage_free) };
                    let mut out = ExpandLookSetOut { capacity: 0, count: 0, ptr: std::ptr::null_mut() };
                    unsafe { expand(entry, &mut out as *mut ExpandLookSetOut) };
                    if !out.ptr.is_null() && out.count > 0 && out.count <= 2048 {
                        for k in 0..out.count as usize {
                            let h = unsafe { *out.ptr.add(k) };
                            push_recipe(&mut options, &mut seen, h, look_set_hash);
                        }
                    }
                    if !out.ptr.is_null() {
                        unsafe { rfree(out.ptr) };
                    }
                    break;
                }
            }
        }
    }

    // Strategy 2: walk live `g_VehRecipeDB (+0xab83eb8)`.
    if recipe_base >= 0x10000
        && let Some(vr_db) = mem.read::<usize>(eng.base + eng.offs.veh_recipe_db)
        && vr_db >= 0x10000
        && let Some(count) = mem.read::<u32>(vr_db + 0x14)
        && let Some(offs_ptr) = mem.read::<usize>(vr_db + 0x18)
        && offs_ptr >= 0x10000
    {
        let limit = (count as usize).min(2048);
        for i in 0..limit {
            let Some(rel) = mem.read::<u32>(offs_ptr + i * 4) else { break };
            if rel == 0 {
                continue;
            }
            let entry = recipe_base + (rel as usize);
            let Some(h) = mem.read::<u32>(entry + 0x20) else { continue };
            if h == 0 || seen.contains(&h) {
                continue;
            }
            if check_fitted(h) || (options.len() < 256 && p.recipes.contains_key(&h)) {
                let cat = mem.read::<u32>(entry + 0x18).unwrap_or(0);
                push_recipe(&mut options, &mut seen, h, cat);
            }
        }
    }

    // Strategy 3: companion presets recipes fallback.
    if options.len() < 24 && !p.recipes.is_empty() {
        let mut sorted: Vec<(u32, &String)> = p.recipes.iter().map(|(&h, n)| (h, n)).collect();
        sorted.sort_by(|a, b| a.1.cmp(b.1));
        for (h, _) in sorted.into_iter().take(400) {
            push_recipe(&mut options, &mut seen, h, 0);
        }
    }

    options.sort_by(|a, b| b.fitted.cmp(&a.fitted).then_with(|| a.name.cmp(&b.name)));
    let n = options.len();
    let fitted_cnt = options.iter().filter(|o| o.fitted).count();
    if let Ok(mut s) = hub().snapshot.lock() {
        s.mod_options = options;
        s.mod_status_zh = format!("已载入 {n} 项改装（当前已装 {fitted_cnt} 项）");
        s.mod_status_en = format!("{n} recipes loaded ({fitted_cnt} fitted)");
    }
    set_toast_bi(
        format!("改装店：已载入 {n} 项改装（已装 {fitted_cnt} 项）"),
        format!("Mod Shop: {n} recipes loaded ({fitted_cnt} fitted)"),
    );
}

fn poll_pending_mods(
    eng: &EngineRuntime,
    mem: &mut SafeMem,
    st: &mut TickInternal,
    veh: Option<usize>,
    veh_ref: ScriptRef,
) {
    let Some(mut q) = st.pending_mods.take() else {
        return;
    };
    let Some(v) = veh else {
        if let Ok(mut s) = hub().snapshot.lock() {
            s.mod_upgrade_progress = None;
        }
        return;
    };
    if !veh_ref.is_valid() {
        if let Ok(mut s) = hub().snapshot.lock() {
            s.mod_upgrade_progress = None;
        }
        return;
    }
    if q.cooldown > 0 {
        q.cooldown -= 1;
        st.pending_mods = Some(q);
        return;
    }

    if let Some(h) = q.hashes.pop_front() {
        invoke_void(eng, native::ADD_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
        q.done += 1;
        q.cooldown = 8; // paced ~130 ms spacing so vehicle look rebuilds cleanly
        if let Ok(mut s) = hub().snapshot.lock() {
            if let Some(opt) = s.mod_options.iter_mut().find(|o| o.hash == h) {
                opt.fitted = true;
            }
            s.mod_upgrade_progress = Some((q.done, q.total));
        }
        if q.hashes.is_empty() {
            force_refresh_vehicle_look(eng, mem, v);
            if let Ok(mut s) = hub().snapshot.lock() {
                s.mod_upgrade_progress = None;
            }
            set_toast_bi(
                format!("改装拉满完成：已应用 {} 项并刷新外观", q.done),
                format!("Max upgrade complete: {} recipes applied", q.done),
            );
        } else {
            set_toast_level(
                1,
                format!("正在安装改装件 {}/{}...", q.done, q.total),
                format!("Installing upgrades {}/{}...", q.done, q.total),
            );
            st.pending_mods = Some(q);
        }
    } else if let Ok(mut s) = hub().snapshot.lock() {
        s.mod_upgrade_progress = None;
    }
}

// ---------------------------------------------------------------------------
// Wardrobe, Naked Strip, Clothing Picker & Outfits (Xbox Appearance Pipeline)
// ---------------------------------------------------------------------------

fn read_wardrobe_pieces_vec(eng: &EngineRuntime, mem: &mut SafeMem, target_ped: usize) -> Option<Vec<WardrobePiece>> {
    let handle = read_entity_handle(mem, target_ped)?;
    type GetComp7Fn = unsafe extern "C" fn(u32) -> usize;
    let func: GetComp7Fn = unsafe { std::mem::transmute(eng.base + eng.offs.get_ped_comp7) };
    let comp7 = unsafe { func(handle) };
    if comp7 < 0x10000 || !mem.is_readable(comp7, 0x1a0) {
        return None;
    }
    let count = mem.read::<u32>(comp7 + 0x160).unwrap_or(0) as usize;
    if count == 0 || count > 256 {
        return Some(Vec::new());
    }

    let p = presets();
    let mut pieces = Vec::with_capacity(count);
    for idx in 0..count {
        let chunk_idx = idx / 3;
        let slot_idx = idx % 3;
        let Some(chunk) = mem.read::<usize>(comp7 + 0x168 + chunk_idx * 8) else { break };
        if chunk < 0x10000 || !mem.is_readable(chunk + slot_idx * 0x28, 0x28) {
            continue;
        }
        let slot_addr = chunk + slot_idx * 0x28;
        let item_desc = mem.read::<usize>(slot_addr).unwrap_or(0);
        let info_ptr = mem.read::<usize>(slot_addr + 0x08).unwrap_or(0);

        let mut cat_hash = if item_desc >= 0x10000 && mem.is_readable(item_desc, 0x58) {
            mem.read::<u32>(item_desc + 0x54).unwrap_or(0)
        } else {
            0
        };
        let piece_hash = if info_ptr >= 0x10000 && mem.is_readable(info_ptr, 0x14) {
            if cat_hash == 0 {
                cat_hash = mem.read::<u32>(info_ptr + 0x0c).unwrap_or(0);
            }
            mem.read::<u32>(info_ptr).unwrap_or(0)
        } else {
            mem.read::<u32>(slot_addr + 0x08).unwrap_or(0)
        };

        let name = p
            .lookup_clothing_name(piece_hash)
            .or_else(|| p.lookup_clothing_name(cat_hash))
            .map(str::to_string)
            .unwrap_or_else(|| format!("0x{piece_hash:08X}"));
        let low = name.to_ascii_lowercase();
        let is_body = cat_hash == id::CAT_HEAD
            || low.contains("body")
            || low.contains("head")
            || low.contains("hair")
            || low.contains("eyes")
            || low.contains("teeth");
        pieces.push(WardrobePiece { category_hash: cat_hash, piece_hash, name, is_body });
    }
    Some(pieces)
}

fn read_wardrobe_pieces(eng: &EngineRuntime, mem: &mut SafeMem, target_ped: usize, for_nearest: bool) {
    let (target_zh, target_en) = if for_nearest { ("最近行人", "Nearest Ped") } else { ("自己", "Me") };
    let Some(pieces) = read_wardrobe_pieces_vec(eng, mem, target_ped) else {
        set_toast_level(2, "衣柜：该角色没有外观组件", "Wardrobe: ped has no appearance component");
        return;
    };
    let n = pieces.len();
    if let Ok(mut s) = hub().snapshot.lock() {
        s.wardrobe_pieces = pieces;
        s.wardrobe_target_zh = target_zh.to_string();
        s.wardrobe_target_en = target_en.to_string();
        s.wardrobe_target_is_nearest = for_nearest;
    }
    set_toast_bi(
        format!("衣柜：已读取{target_zh}的 {n} 件穿戴"),
        format!("Wardrobe: {n} pieces ({target_en})"),
    );
}

/// Enumerates live clothing pieces from Xbox `g_ClothingDB (+0xab566c0)` SwissTable
/// (`table+0x10` items_base stride `0x58`, `table+0x18` groups_count, `table+0x20` groups_ptr stride `0xd0`).
fn load_clothing_catalog(eng: &EngineRuntime, mem: &mut SafeMem) {
    let p = presets();
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    if let Some(table_arr) = mem.read::<usize>(eng.base + eng.offs.clothing_db)
        && table_arr >= 0x10000
        && mem.is_readable(table_arr, 0x30)
    {
        let items_base = mem.read::<usize>(table_arr + 0x10).unwrap_or(0);
        let groups_count = mem.read::<u32>(table_arr + 0x18).unwrap_or(0) as usize;
        let groups_ptr = mem.read::<usize>(table_arr + 0x20).unwrap_or(0);
        if items_base >= 0x10000 && groups_ptr >= 0x10000 && groups_count > 0 && groups_count <= 4096 {
            for g in 0..groups_count {
                let group = groups_ptr + g * 0xd0;
                if !mem.is_readable(group, 0xd0) {
                    break;
                }
                for slot in 0..16usize {
                    let Some(ctrl) = mem.read::<i8>(group + slot) else { break };
                    if ctrl < 0 {
                        continue;
                    }
                    let slot_addr = group + 0x10 + slot * 12;
                    let Some(piece_hash) = mem.read::<u32>(slot_addr) else { continue };
                    let Some(idx) = mem.read::<u32>(slot_addr + 4) else { continue };
                    if piece_hash == 0 || !seen.insert(piece_hash) {
                        continue;
                    }
                    let item_ptr = items_base + (idx as usize) * 0x58;
                    let cat_hash = if mem.is_readable(item_ptr, 0x20) {
                        mem.read::<u32>(item_ptr + 0x18).unwrap_or(0)
                    } else {
                        0
                    };
                    let name = p
                        .lookup_clothing_name(piece_hash)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("服装 0x{piece_hash:08X}"));
                    items.push(ClothingCatalogItem { piece_hash, category_hash: cat_hash, name });
                    if items.len() >= 2500 {
                        break;
                    }
                }
                if items.len() >= 2500 {
                    break;
                }
            }
        }
    }

    // Fallback/supplement: resolve companion clothing hashes via `cloth_lookup (+0x65fb0)` if live walk was small.
    if items.len() < 64 && !p.clothing.is_empty() {
        type ClothLookupFn = unsafe extern "C" fn(u8, u32) -> usize;
        let lookup: ClothLookupFn = unsafe { std::mem::transmute(eng.base + eng.offs.cloth_lookup) };
        for (&h, name) in p.clothing.iter().take(2000) {
            if !seen.insert(h) {
                continue;
            }
            let ptr = unsafe { lookup(0, h) };
            let cat_hash = if ptr >= 0x10000 && mem.is_readable(ptr, 0x20) {
                mem.read::<u32>(ptr + 0x18).unwrap_or(0)
            } else {
                0
            };
            if ptr >= 0x10000 {
                items.push(ClothingCatalogItem { piece_hash: h, category_hash: cat_hash, name: name.clone() });
            }
        }
    }

    items.sort_by(|a, b| a.name.cmp(&b.name));
    let n = items.len();
    if let Ok(mut s) = hub().snapshot.lock() {
        s.clothing_catalog = items;
    }
    set_toast_bi(
        format!("服装库：已读取 {n} 件可穿戴单品"),
        format!("Clothing catalog: {n} pieces loaded"),
    );
}

fn release_appearance_handle(eng: &EngineRuntime, handle: u32) {
    if handle == 0 || handle == u32::MAX {
        return;
    }
    type ReleaseFn = unsafe extern "C" fn(u32);
    let rel: ReleaseFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_release) };
    unsafe { rel(handle) };
}

#[allow(clippy::too_many_arguments)]
fn start_appearance_job(
    eng: &EngineRuntime,
    mem: &mut SafeMem,
    st: &mut TickInternal,
    source_ped: usize,
    apply_ped: usize,
    for_nearest: bool,
    capture_mode: u8,
    remove_cat: Option<u32>,
    add_pieces: &[u32],
    label_zh: String,
    label_en: String,
) {
    if st.pending_outfit.is_some() {
        set_toast_level(1, "衣柜：上一套外观仍在加载中，请稍候", "Wardrobe: previous outfit is still loading");
        return;
    }
    let Some(apply_target_handle) = read_entity_handle(mem, apply_ped) else {
        set_toast_level(2, "衣柜：目标角色无效", "Wardrobe: invalid target ped");
        return;
    };

    type NewReqFn = unsafe extern "C" fn(*mut u32, *mut u8, u32);
    type LookupSlotFn = unsafe extern "C" fn(u32) -> usize;
    type CapturePedFn = unsafe extern "C" fn(usize, u32, u8) -> u8;
    type RemoveCatFn = unsafe extern "C" fn(u32, u32, usize) -> u8;
    type AddPieceFn = unsafe extern "C" fn(u32, *const [u32; 3], u8, u8) -> u8;
    type BuildFn = unsafe extern "C" fn(u32, u32, *const RageCallback, *const RageCallback) -> u8;

    let new_req: NewReqFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_new_req) };
    let lookup_slot: LookupSlotFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_lookup_slot) };
    let capture_ped: CapturePedFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_capture_ped) };
    let remove_cat_fn: RemoveCatFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_remove_cat) };
    let add_piece_fn: AddPieceFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_add_piece) };
    let build_fn: BuildFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_build) };

    let mut handle: u32 = 0;
    let mut reused: u8 = 0;
    unsafe { new_req(&mut handle, &mut reused, 2) };
    if handle == 0 || handle == u32::MAX {
        set_toast_level(2, "衣柜：无可用外观槽位", "Wardrobe: no free appearance slot");
        return;
    }

    let slot = unsafe { lookup_slot(handle) };
    if slot < 0x10000 || !mem.is_readable(slot, 0x80) || mem.read::<u8>(slot + 0x7c).unwrap_or(1) != 0 {
        release_appearance_handle(eng, handle);
        set_toast_level(2, "衣柜：外观槽位当前不可用", "Wardrobe: appearance slot not usable");
        return;
    }
    let _ = mem.write(slot + 0x7b, 1u8);

    // `capture_mode = 0`: body, head & hair only (Strip). `capture_mode = 2`: full outfit.
    let captured = unsafe { capture_ped(source_ped, handle, capture_mode) };
    if captured == 0 {
        release_appearance_handle(eng, handle);
        set_toast_level(2, "衣柜：无法读取该角色外观", "Wardrobe: could not capture ped look");
        return;
    }

    if let Some(cat) = remove_cat {
        let removed = unsafe { remove_cat_fn(handle, cat, 0) };
        if removed == 0 {
            release_appearance_handle(eng, handle);
            set_toast_level(
                2,
                "衣柜：该部件不在当前穿戴中（请重新读取列表）",
                "Wardrobe: piece not in current look (refresh list)",
            );
            return;
        }
    }

    if !add_pieces.is_empty() {
        let mut accepted = 0usize;
        for &piece_hash in add_pieces {
            if piece_hash == 0 {
                continue;
            }
            let desc = [piece_hash, 0u32, 0u32];
            // SAFETY: verified Xbox `appearance_add_piece (+0x2775560)(handle, &[piece, variant, flags], 0, 0)`.
            if unsafe { add_piece_fn(handle, &desc as *const [u32; 3], 0, 0) } != 0 {
                accepted += 1;
            }
        }
        if accepted == 0 {
            release_appearance_handle(eng, handle);
            set_toast_level(
                2,
                "衣柜：该服装单品不兼容当前角色骨架",
                "Wardrobe: clothing piece not accepted for this character",
            );
            return;
        }
    }

    OUTFIT_CTX_HANDLE.store(handle, Ordering::Relaxed);
    OUTFIT_CB_HANDLE.store(0, Ordering::Relaxed);
    OUTFIT_CB_STATE.store(0, Ordering::Release);

    let ctx_ptr = (&OUTFIT_CTX_HANDLE as *const AtomicU32) as usize;
    let ok_cb = RageCallback {
        ctx: ctx_ptr,
        fn_ptr: outfit_ok_cb as *const () as usize,
        copy_fn: outfit_copy_u32_cb as *const () as usize,
        destroy_fn: outfit_destroy_noop_cb as *const () as usize,
    };
    let fail_cb = RageCallback {
        ctx: ctx_ptr,
        fn_ptr: outfit_fail_cb as *const () as usize,
        copy_fn: outfit_copy_u32_cb as *const () as usize,
        destroy_fn: outfit_destroy_noop_cb as *const () as usize,
    };

    let started = unsafe { build_fn(handle, 1, &ok_cb as *const RageCallback, &fail_cb as *const RageCallback) };
    if started == 0 {
        release_appearance_handle(eng, handle);
        set_toast_level(2, "衣柜：启动外观构建失败", "Wardrobe: appearance build failed to start");
        return;
    }

    st.pending_outfit = Some(PendingOutfit {
        handle,
        apply_target_ped: apply_ped,
        apply_target_handle,
        for_nearest,
        ticks_left: 360,
        label_zh: label_zh.clone(),
        label_en: label_en.clone(),
    });
    if let Ok(mut s) = hub().snapshot.lock() {
        s.wardrobe_busy = true;
    }
    set_toast_level(1, format!("正在构建并应用：{label_zh}..."), format!("Building: {label_en}..."));
}

fn poll_appearance_job(eng: &EngineRuntime, mem: &mut SafeMem, st: &mut TickInternal, player_ped: usize) {
    let Some(mut job) = st.pending_outfit.take() else {
        return;
    };
    let cb_state = OUTFIT_CB_STATE.load(Ordering::Acquire);
    if cb_state == 0 {
        if job.ticks_left > 1 {
            job.ticks_left -= 1;
            st.pending_outfit = Some(job);
            return;
        }
        release_appearance_handle(eng, job.handle);
        if let Ok(mut s) = hub().snapshot.lock() {
            s.wardrobe_busy = false;
        }
        set_toast_level(2, "衣柜：外观构建超时", "Wardrobe: outfit build timed out");
        return;
    }

    OUTFIT_CB_STATE.store(0, Ordering::Release);
    if let Ok(mut s) = hub().snapshot.lock() {
        s.wardrobe_busy = false;
    }

    if cb_state == 1 {
        let target = if !job.for_nearest {
            Some(player_ped)
        } else if job.apply_target_ped >= 0x10000
            && mem.is_readable(job.apply_target_ped, 0xa0)
            && read_entity_handle(mem, job.apply_target_ped) == Some(job.apply_target_handle)
        {
            Some(job.apply_target_ped)
        } else {
            None
        };

        if let Some(ped_ptr) = target {
            type ApplyFn = unsafe extern "C" fn(usize, u32, *const RageCallback, *const RageCallback) -> u8;
            let apply_fn: ApplyFn = unsafe { std::mem::transmute(eng.base + eng.offs.appearance_apply) };
            let zero_cb = RageCallback::zeroed();
            let applied = unsafe { apply_fn(ped_ptr, job.handle, &zero_cb, &zero_cb) };
            release_appearance_handle(eng, job.handle);
            if applied != 0 {
                read_wardrobe_pieces(eng, mem, ped_ptr, job.for_nearest);
                set_toast_bi(format!("已完成：{}", job.label_zh), format!("Applied: {}", job.label_en));
            } else {
                set_toast_level(
                    2,
                    format!("衣柜：应用失败（{}）", job.label_zh),
                    format!("Wardrobe: apply failed ({})", job.label_en),
                );
            }
        } else {
            release_appearance_handle(eng, job.handle);
            set_toast_level(2, "衣柜：目标行人已离开", "Wardrobe: target ped no longer valid");
        }
    } else {
        release_appearance_handle(eng, job.handle);
        set_toast_level(
            2,
            format!("衣柜：构建失败（{}）", job.label_zh),
            format!("Wardrobe: build failed ({})", job.label_en),
        );
    }
}

// ---------------------------------------------------------------------------
// Async Model Swap & NPC Spawn (`REQUEST_MODEL` + `CREATE_PED`)
// ---------------------------------------------------------------------------

fn poll_pending_ped_spawn(eng: &EngineRuntime, mem: &mut SafeMem, st: &mut TickInternal, ped: usize) {
    let Some(mut job) = st.pending_ped_spawn.take() else {
        return;
    };
    if job.ticks_left == 0 {
        set_toast_level(
            2,
            format!("模型加载超时或未注册：{}", job.label),
            format!("Model load timed out / not registered: {}", job.label),
        );
        return;
    }
    job.ticks_left -= 1;

    if job.ticks_left % 3 == 0 {
        invoke_void(eng, native::REQUEST_MODEL, &[job.hash]);
        if let Some(pos) = read_entity_pos(mem, ped) {
            let fwd = read_entity_forward(mem, ped).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
            let spawn_pos = Vec3::new(pos.x + fwd.x * 2.2, pos.y + fwd.y * 2.2, pos.z + 0.15);
            let heading = fwd.y.atan2(fwd.x).to_degrees();
            let [plo, phi] = vec3_slots(spawn_pos);
            if let Some(ret) = invoke_raw(
                eng,
                native::CREATE_PED,
                &[plo, phi, f32_slot(heading), job.hash, 0, 0],
            ) && ret[0] != 0
            {
                if job.as_npc {
                    invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[ret[0], ret[1]]);
                    set_toast_bi(format!("已刷出 NPC：{}", job.label), format!("Spawned NPC: {}", job.label));
                } else {
                    invoke_void(eng, native::CHANGE_PLAYER_PED, &[0, ret[0], ret[1], 0, 0, 0]);
                    invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[ret[0], ret[1]]);
                    if job.remove_old && job.old_ped >= 0x10000 && mem.is_readable(job.old_ped, 0xa0) {
                        type DelEntFn = unsafe extern "C" fn(usize, u8);
                        let del: DelEntFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_entity) };
                        unsafe { del(job.old_ped, 0) };
                    }
                    set_toast_bi(
                        format!("已切换角色模型：{}", job.label),
                        format!("Swapped model -> {}", job.label),
                    );
                }
                return;
            }
        }
    }

    st.pending_ped_spawn = Some(job);
}

// ---------------------------------------------------------------------------
// Explosions & Pool Helpers
// ---------------------------------------------------------------------------

fn trigger_explosion(eng: &EngineRuntime, ped_ref: ScriptRef, pos: Vec3, explosion_type: i32) -> bool {
    let [plo, phi] = vec3_slots(pos);
    let exp_t = explosion_type.clamp(0, 70) as u32 as u64;
    if ped_ref.is_valid()
        && invoke_void(
            eng,
            native::ADD_OWNED_EXPLOSION,
            &[ped_ref.lo, ped_ref.hi, plo, phi, exp_t, f32_slot(1.0), 1, 0, f32_slot(0.8)],
        )
    {
        return true;
    }
    invoke_void(
        eng,
        native::ADD_EXPLOSION,
        &[plo, phi, exp_t, f32_slot(1.0), 1, 0, f32_slot(0.8)],
    )
}

fn find_nearest_entity(mem: &mut SafeMem, pool_ptr_addr: usize, origin: Vec3, exclude: usize, max_dist: f32) -> Option<usize> {
    let list = collect_pool_entities(mem, pool_ptr_addr, 512);
    let mut best: Option<(f32, usize)> = None;
    let max_d2 = max_dist * max_dist;
    for ent in list {
        if ent == exclude {
            continue;
        }
        let Some(pos) = read_entity_pos(mem, ent) else { continue };
        let d2 = origin.dist_sq(pos);
        if d2 < max_d2 && best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, ent));
        }
    }
    best.map(|(_, e)| e)
}

// ---------------------------------------------------------------------------
// One-Shot Command Execution
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn execute_command(
    eng: &EngineRuntime,
    mem: &mut SafeMem,
    st: &mut TickInternal,
    toggles: &Toggles,
    ped: usize,
    ped_ref: ScriptRef,
    veh: Option<usize>,
    veh_ref: ScriptRef,
    cmd: Command,
) {
    match cmd {
        Command::HealAndRepair => {
            type CheatFn = unsafe extern "C" fn();
            let f: CheatFn = unsafe { std::mem::transmute(eng.base + eng.offs.cheat_heal_repair) };
            unsafe { f() };
            if veh_ref.is_valid() {
                invoke_void(eng, native::SET_VEHICLE_FIXED, &[veh_ref.lo, veh_ref.hi]);
            }
            if ped_ref.is_valid() {
                invoke_void(eng, native::SET_PED_STAMINA_RATIO, &[ped_ref.lo, ped_ref.hi, f32_slot(1.0)]);
            }
            set_toast_bi("已恢复满血满甲并修复载具", "Healed player & repaired vehicle");
        }
        Command::RefillStamina => {
            if ped_ref.is_valid() {
                invoke_void(eng, native::SET_PED_STAMINA_RATIO, &[ped_ref.lo, ped_ref.hi, f32_slot(1.0)]);
            }
            set_toast_bi("体力已回满", "Stamina refilled");
        }
        Command::PoliceOff => {
            set_wanted_level(eng, mem, ped, 0);
            set_toast_bi("已清除通缉等级", "Wanted level cleared");
        }
        Command::SetWanted(lvl) => {
            if lvl > 0 {
                invoke_void(eng, native::SET_MAX_WANTED_LEVEL, &[6]);
            }
            set_wanted_level(eng, mem, ped, lvl);
            set_toast_bi(format!("通缉等级已设为 {lvl} 星"), format!("Wanted level -> {lvl}"));
        }
        Command::WantedUp => {
            invoke_void(eng, native::SET_MAX_WANTED_LEVEL, &[6]);
            type CheatFn = unsafe extern "C" fn();
            let f: CheatFn = unsafe { std::mem::transmute(eng.base + eng.offs.cheat_wanted_up) };
            unsafe { f() };
            set_toast_bi("通缉等级 +1 星", "Wanted level +1");
        }
        Command::ClearPedTasks => {
            if ped_ref.is_valid() {
                invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[ped_ref.lo, ped_ref.hi]);
            }
            set_toast_bi("已清除动作并解除卡死", "Cleared ped tasks");
        }
        Command::TeleportCoords { x, y, z, label } => {
            let target = veh.unwrap_or(ped);
            let ok = teleport_entity(mem, target, Vec3::new(x, y, z));
            let tgt_ref = if veh.is_some() { veh_ref } else { ped_ref };
            if tgt_ref.is_valid() {
                let [vlo, vhi] = vec3_slots(Vec3::new(x, y, z));
                invoke_void(
                    eng,
                    native::SET_ENTITY_COORDS,
                    &[tgt_ref.lo, tgt_ref.hi, vlo, vhi, 0, 0],
                );
            }
            if ok {
                set_toast_bi(
                    format!("已传送至：{label} ({x:.0}, {y:.0}, {z:.0})"),
                    format!("Teleported -> {label} ({x:.0}, {y:.0}, {z:.0})"),
                );
            } else {
                set_toast_bi(format!("已发送传送请求：{label}"), format!("Teleport requested -> {label}"));
            }
        }
        Command::TeleportForward(dist) => {
            let target = veh.unwrap_or(ped);
            if let Some(pos) = read_entity_pos(mem, target) {
                let fwd = read_cam_basis(mem, eng.base + eng.offs.cam_mgr)
                    .map(|(_, f)| f)
                    .or_else(|| read_entity_forward(mem, target))
                    .unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                let dst = Vec3::new(pos.x + fwd.x * dist, pos.y + fwd.y * dist, pos.z + fwd.z * dist);
                teleport_entity(mem, target, dst);
                set_toast_bi(format!("已向前瞬移 {dist:.0} 米"), format!("Teleported forward {dist:.0}m"));
            }
        }
        Command::TeleportUp(dz) => {
            let target = veh.unwrap_or(ped);
            if let Some(pos) = read_entity_pos(mem, target) {
                teleport_entity(mem, target, Vec3::new(pos.x, pos.y, pos.z + dz));
                set_toast_bi(format!("已向上瞬移 +{dz:.0} 米"), format!("Teleported up +{dz:.0}m"));
            }
        }
        Command::TeleportNearestPed => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 250.0)
                && let Some(op) = read_entity_pos(mem, other)
            {
                let target = veh.unwrap_or(ped);
                teleport_entity(mem, target, Vec3::new(op.x + 1.5, op.y, op.z + 0.5));
                set_toast_bi(
                    format!("已传送至最近行人 ({:.0}, {:.0})", op.x, op.y),
                    format!("Teleported to nearest ped ({:.0}, {:.0})", op.x, op.y),
                );
            } else {
                set_toast_level(2, "250 米内未找到其他行人", "No ped found within 250m");
            }
        }
        Command::SaveCurrentLocation => {
            let target = veh.unwrap_or(ped);
            if let Some(pos) = read_entity_pos(mem, target) {
                match append_saved_location(pos.x, pos.y, pos.z, None) {
                    Ok(_) => {
                        reload_saved_locations();
                        set_toast_bi(
                            format!("已保存当前坐标 ({:.1}, {:.1}, {:.1})", pos.x, pos.y, pos.z),
                            format!("Saved spot ({:.1}, {:.1}, {:.1})", pos.x, pos.y, pos.z),
                        );
                    }
                    Err(e) => set_toast_level(2, format!("保存坐标失败：{e}"), format!("Save failed: {e}")),
                }
            }
        }
        Command::SpawnVehicle { hash, label } => {
            st.pending_spawn_handle = mem.read::<u32>(eng.base + eng.offs.cheat_last_veh_handle);
            st.pending_spawn_ticks = 240;
            invoke_void(eng, native::REQUEST_MODEL, &[hash]);
            type SpawnFn = unsafe extern "C" fn(u64);
            let f: SpawnFn = unsafe { std::mem::transmute(eng.base + eng.offs.cheat_spawn_vehicle) };
            unsafe { f(hash) };
            set_toast_level(1, format!("正在刷出载具：{label}"), format!("Spawning vehicle: {label}"));
        }
        Command::WarpNearestVehicle => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(near_v) = find_nearest_entity(mem, eng.base + eng.offs.veh_pool, my_pos, veh.unwrap_or(0), 150.0)
            {
                let vref = make_script_ref(eng, near_v);
                if ped_ref.is_valid() && vref.is_valid() {
                    invoke_void(
                        eng,
                        native::SET_PED_INTO_VEHICLE,
                        &[ped_ref.lo, ped_ref.hi, vref.lo, vref.hi, (-1i32) as u32 as u64],
                    );
                    set_toast_bi("已传送进入最近载具", "Warped into nearest vehicle");
                }
            } else {
                set_toast_level(2, "150 米内未找到可用载具", "No vehicle within 150m");
            }
        }
        Command::WarpLastVehicle => {
            if ped_ref.is_valid()
                && let Some(ret) = invoke_raw(eng, native::GET_VEHICLE_PED_IS_USING, &[ped_ref.lo, ped_ref.hi, 1])
                && ret[0] != 0
            {
                invoke_void(
                    eng,
                    native::SET_PED_INTO_VEHICLE,
                    &[ped_ref.lo, ped_ref.hi, ret[0], ret[1], (-1i32) as u32 as u64],
                );
                set_toast_bi("已返回上一辆载具", "Warped into last vehicle");
            } else {
                set_toast_level(2, "没有记录到上一辆载具", "No last vehicle recorded");
            }
        }
        Command::FixVehicle => {
            if let Some(v) = veh {
                type FixFn = unsafe extern "C" fn(usize);
                let f: FixFn = unsafe { std::mem::transmute(eng.base + eng.offs.fix_vehicle) };
                unsafe { f(v) };
                if veh_ref.is_valid() {
                    invoke_void(eng, native::SET_VEHICLE_FIXED, &[veh_ref.lo, veh_ref.hi]);
                }
                set_toast_bi("载具已完全修复", "Vehicle repaired");
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::FlipVehicle => {
            if let Some(v) = veh
                && let Some(pos) = read_entity_pos(mem, v)
            {
                let fwd = read_entity_forward(mem, v).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                let yaw = fwd.y.atan2(fwd.x);
                let (cy, sy) = (yaw.cos(), yaw.sin());
                let _ = mem.write(v + 0x40, sy);
                let _ = mem.write(v + 0x44, -cy);
                let _ = mem.write(v + 0x48, 0.0f32);
                let _ = mem.write(v + 0x50, cy);
                let _ = mem.write(v + 0x54, sy);
                let _ = mem.write(v + 0x58, 0.0f32);
                let _ = mem.write(v + 0x60, 0.0f32);
                let _ = mem.write(v + 0x64, 0.0f32);
                let _ = mem.write(v + 0x68, 1.0f32);
                teleport_entity(mem, v, Vec3::new(pos.x, pos.y, pos.z + 0.8));
                set_toast_bi("载具已翻正", "Vehicle flipped upright");
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::SpeedBoost(speed) => {
            if let Some(v) = veh
                && veh_ref.is_valid()
                && let Some(fwd) = read_entity_forward(mem, v)
            {
                set_entity_velocity(eng, veh_ref, Vec3::new(fwd.x * speed, fwd.y * speed, fwd.z * speed + 0.5));
                set_toast_bi(format!("载具氮气加速 +{speed:.0} 米/秒"), format!("Boost +{speed:.0} m/s"));
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::VehicleJump(vz) => {
            if let Some(v) = veh
                && veh_ref.is_valid()
            {
                let fwd = read_entity_forward(mem, v).unwrap_or_default();
                set_entity_velocity(eng, veh_ref, Vec3::new(fwd.x * 12.0, fwd.y * 12.0, vz));
                set_toast_bi("载具起跳！", "Vehicle jump!");
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::SetEngineOn(on) => {
            if veh_ref.is_valid() {
                // Verified native `SET_VEHICLE_ENGINE_ON (0x3465d18749b305eb)`: (veh_ref, on, instant=1, disable_auto=!on).
                invoke_void(
                    eng,
                    native::SET_VEHICLE_ENGINE_ON,
                    &[veh_ref.lo, veh_ref.hi, u64::from(on), 1, u64::from(!on)],
                );
                if on {
                    set_toast_bi("载具引擎已启动", "Vehicle engine started");
                } else {
                    set_toast_bi("载具引擎已熄火关闭", "Vehicle engine turned off");
                }
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::NextVehiclePreset => {
            if veh_ref.is_valid() {
                let p = presets();
                if !p.presets.is_empty() {
                    let mut keys: Vec<u32> = p.presets.keys().copied().collect();
                    keys.sort_unstable();
                    let h = keys[st.preset_cursor % keys.len()];
                    st.preset_cursor = st.preset_cursor.wrapping_add(1);
                    invoke_void(eng, native::SET_VEHICLE_PRESET, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                    let name = p.lookup_preset_name(h).unwrap_or("preset");
                    set_toast_bi(format!("已切换涂装预设：{name}"), format!("Preset: {name}"));
                } else {
                    set_toast_level(2, "未加载预设库文件", "No preset list loaded");
                }
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::ApplyVehiclePreset(h) => {
            if veh_ref.is_valid() {
                invoke_void(eng, native::SET_VEHICLE_PRESET, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                set_toast_bi(format!("已应用涂装预设 0x{h:08X}"), format!("Applied preset 0x{h:08X}"));
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::OpenVehicleDoor(door) => {
            if let Some(v) = veh {
                if set_vehicle_door_state(eng, mem, v, door, true) {
                    set_toast_bi(format!("已打开第 {door} 号车门/盖板"), format!("Opened door/part #{door}"));
                } else {
                    set_toast_level(2, format!("该载具无第 {door} 号车门"), format!("Door #{door} not found on vehicle"));
                }
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::CloseVehicleDoor(door) => {
            if let Some(v) = veh {
                let ok = set_vehicle_door_state(eng, mem, v, door, false);
                if ok {
                    set_toast_bi(format!("已关闭第 {door} 号车门/盖板"), format!("Closed door/part #{door}"));
                } else {
                    set_toast_level(2, format!("该载具无第 {door} 号车门"), format!("Door #{door} not found on vehicle"));
                }
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::OpenAllDoors => {
            if let Some(v) = veh {
                let _ = set_vehicle_door_state(eng, mem, v, -1, true);
                set_toast_bi("已打开全部车门与机盖/后备箱", "Opened all vehicle doors");
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::ShutAllDoors => {
            if let Some(v) = veh {
                let _ = set_vehicle_door_state(eng, mem, v, -1, false);
                if veh_ref.is_valid() {
                    invoke_void(eng, native::SET_VEHICLE_DOOR_SHUT, &[veh_ref.lo, veh_ref.hi, 1]);
                }
                set_toast_bi("已关闭全部车门", "Shut all vehicle doors");
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::BreakVehiclePart(part) => {
            if veh_ref.is_valid() {
                invoke_void(eng, native::BREAK_VEHICLE_PART, &[veh_ref.lo, veh_ref.hi, part as u32 as u64]);
                set_toast_bi(format!("已拆掉第 {part} 号部件"), format!("Detached vehicle part #{part}"));
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::SpinVehicle => {
            if let Some(v) = veh
                && veh_ref.is_valid()
            {
                let fwd = read_entity_forward(mem, v).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                set_entity_velocity(eng, veh_ref, Vec3::new(-fwd.y * 18.0, fwd.x * 18.0, 6.0));
                set_toast_bi("载具侧翻旋转！", "Spin car!");
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::LoadModShop => load_mod_shop(eng, mem, veh, veh_ref),
        Command::ForceRefreshVehicle => {
            if let Some(v) = veh {
                if force_refresh_vehicle_look(eng, mem, v) {
                    set_toast_bi("已强制提交并刷新载具外观", "Forced vehicle look refresh");
                } else {
                    set_toast_level(2, "无法读取载具外观组件", "Vehicle look component unavailable");
                }
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::AddVehicleRecipe(h) => {
            if let Some(v) = veh
                && veh_ref.is_valid()
            {
                invoke_void(eng, native::ADD_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                force_refresh_vehicle_look(eng, mem, v);
                if let Ok(mut s) = hub().snapshot.lock()
                    && let Some(opt) = s.mod_options.iter_mut().find(|o| o.hash == h)
                {
                    opt.fitted = true;
                }
                set_toast_bi(format!("已安装改装项 0x{h:08X}"), format!("Fitted recipe 0x{h:08X}"));
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::RemoveVehicleRecipe(h) => {
            if let Some(v) = veh
                && veh_ref.is_valid()
            {
                invoke_void(eng, native::REMOVE_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                force_refresh_vehicle_look(eng, mem, v);
                if let Ok(mut s) = hub().snapshot.lock()
                    && let Some(opt) = s.mod_options.iter_mut().find(|o| o.hash == h)
                {
                    opt.fitted = false;
                }
                set_toast_bi(format!("已拆除改装项 0x{h:08X}"), format!("Removed recipe 0x{h:08X}"));
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::MaxUpgradePerformance | Command::MaxUpgradeAll => {
            if veh_ref.is_valid() {
                let perf_only = matches!(cmd, Command::MaxUpgradePerformance);
                let mut opts = hub().snapshot.lock().map(|s| s.mod_options.clone()).unwrap_or_default();
                if opts.is_empty() {
                    load_mod_shop(eng, mem, veh, veh_ref);
                    opts = hub().snapshot.lock().map(|s| s.mod_options.clone()).unwrap_or_default();
                }
                let mut hashes = VecDeque::new();
                for o in &opts {
                    let lower = o.name.to_ascii_lowercase();
                    let is_perf = lower.contains("engine")
                        || lower.contains("turbo")
                        || lower.contains("brake")
                        || lower.contains("trans")
                        || lower.contains("susp")
                        || lower.contains("armor")
                        || lower.contains("armour")
                        || lower.contains("exhaust");
                    if (!perf_only || is_perf) && hashes.len() < 32 {
                        hashes.push_back(o.hash);
                    }
                }
                if hashes.is_empty() {
                    set_toast_level(2, "未找到匹配的改装升级项", "No matching upgrade recipes found");
                } else {
                    let total = hashes.len();
                    st.pending_mods = Some(PendingModQueue { hashes, total, done: 0, cooldown: 0 });
                    set_toast_level(
                        1,
                        format!("开始有序安装 {total} 项改装升级..."),
                        format!("Starting paced install of {total} upgrades..."),
                    );
                }
            } else {
                set_toast_level(2, "当前不在载具内", "Not in a vehicle");
            }
        }
        Command::SetClockHour(hour) => {
            let h = hour.rem_euclid(24) as u64;
            invoke_void(eng, native::SET_CLOCK_TIME, &[h, 0, 0, 0]);
            crate::state::mutate_toggles(|t| t.freeze_hour = h as i32);
            set_toast_bi(format!("游戏时间已设为 {h:02}:00"), format!("Clock -> {h:02}:00"));
        }
        Command::SetWeatherHash { hash, label } => {
            invoke_void(eng, native::SET_WEATHER_NOW, &[u64::from(hash)]);
            set_toast_bi(format!("天气已切换：{label}"), format!("Weather -> {label}"));
        }
        Command::NextWeather => {
            type CycleFn = unsafe extern "C" fn();
            let f: CycleFn = unsafe { std::mem::transmute(eng.base + eng.offs.weather_cycle) };
            unsafe { f() };
            set_toast_bi("已切换下一种天气", "Next weather");
        }
        Command::RefreshWeathers => {
            refresh_weathers(eng, mem);
            set_toast_bi("已刷新实时天气列表", "Refreshed weather list");
        }
        Command::LoadLiveItems => load_live_items(eng, mem, true),
        Command::GiveItem { hash, count, label } => {
            let n = count.clamp(1, 50);
            let mut ok = 0u32;
            for _ in 0..n {
                if give_item_with_gate(eng, mem, ped, hash) != 0 {
                    ok += 1;
                }
            }
            if ok > 0 {
                set_toast_bi(format!("已发放 {label} ×{ok}"), format!("Gave {label} x{ok}"));
            } else {
                set_toast_level(
                    2,
                    format!("发放失败：{label}（该物品可能未注册或受剧情锁定）"),
                    format!("Give failed: {label} (unregistered or locked)"),
                );
            }
        }
        Command::RefreshCash => {
            let (hand, total) = read_cash(eng);
            if let Ok(mut s) = hub().snapshot.lock() {
                s.cash_hand = hand;
                s.cash_total = total;
            }
            set_toast_bi(
                format!("当前现金：${hand}（总资产 ${total}）"),
                format!("Cash: ${hand} (Total ${total})"),
            );
        }
        Command::FillWallet => {
            let (hand, _) = read_cash(eng);
            let target = hand.max(id::CASH_WALLET_CAP);
            match set_hand_cash_exact(eng, mem, ped, target) {
                Ok((before, after, total)) => set_toast_bi(
                    format!("钱包已补满：${before} -> ${after}（总资产 ${total}）"),
                    format!("Wallet filled: ${before} -> ${after} (Total ${total})"),
                ),
                Err((zh, en)) => set_toast_level(2, zh, en),
            }
        }
        Command::AddCash(delta) => {
            let (hand, _) = read_cash(eng);
            let target = hand.saturating_add(delta).clamp(0, 999_999_999);
            match set_hand_cash_exact(eng, mem, ped, target) {
                Ok((before, after, total)) => set_toast_bi(
                    format!("现金已增加：${before} -> ${after}（总资产 ${total}）"),
                    format!("Cash updated: ${before} -> ${after} (Total ${total})"),
                ),
                Err((zh, en)) => set_toast_level(2, zh, en),
            }
        }
        Command::SetCash(amount) => match set_hand_cash_exact(eng, mem, ped, amount) {
            Ok((before, after, total)) => set_toast_bi(
                format!("现金已设为：${before} -> ${after}（总资产 ${total}）"),
                format!("Cash set: ${before} -> ${after} (Total ${total})"),
            ),
            Err((zh, en)) => set_toast_level(2, zh, en),
        },
        Command::SwapNearestPed => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 150.0)
            {
                let oref = make_script_ref(eng, other);
                if oref.is_valid() {
                    invoke_void(eng, native::CHANGE_PLAYER_PED, &[0, oref.lo, oref.hi, 0, 0, 0]);
                    invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[oref.lo, oref.hi]);
                    if toggles.remove_old_ped {
                        type DelEntFn = unsafe extern "C" fn(usize, u8);
                        let del: DelEntFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_entity) };
                        unsafe { del(ped, 0) };
                    }
                    set_toast_bi("已接管最近行人角色", "Swapped to nearest ped");
                }
            } else {
                set_toast_level(2, "150 米内未找到可接管的行人", "No ped nearby to swap");
            }
        }
        Command::SwapModelHash { hash, label } => {
            invoke_void(eng, native::REQUEST_MODEL, &[hash]);
            // If `always_spawn_new_ped` is OFF and not spawning NPC, try reusing a live matching ped first.
            if !toggles.spawn_as_npc && !toggles.always_spawn_new_ped {
                for other in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 256) {
                    if other == ped {
                        continue;
                    }
                    if let Some(arch) = mem.read::<usize>(other + 0x20)
                        && arch >= 0x10000
                        && mem.read::<u64>(arch + 0x18) == Some(hash)
                    {
                        let oref = make_script_ref(eng, other);
                        if oref.is_valid() {
                            invoke_void(eng, native::CHANGE_PLAYER_PED, &[0, oref.lo, oref.hi, 0, 0, 0]);
                            invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[oref.lo, oref.hi]);
                            if toggles.remove_old_ped {
                                type DelEntFn = unsafe extern "C" fn(usize, u8);
                                let del: DelEntFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_entity) };
                                unsafe { del(ped, 0) };
                            }
                            set_toast_bi(format!("已接管附近模型：{label}"), format!("Swapped to nearby {label}"));
                            return;
                        }
                    }
                }
            }
            st.pending_ped_spawn = Some(PendingPedSpawn {
                hash,
                label: label.clone(),
                as_npc: toggles.spawn_as_npc,
                remove_old: toggles.remove_old_ped,
                old_ped: ped,
                ticks_left: 180,
            });
            if toggles.spawn_as_npc {
                set_toast_level(1, format!("正在加载并刷出 NPC：{label}..."), format!("Streaming & spawning NPC: {label}..."));
            } else {
                set_toast_level(1, format!("正在加载并切换模型：{label}..."), format!("Streaming & swapping model: {label}..."));
            }
            poll_pending_ped_spawn(eng, mem, st, ped);
        }
        Command::SpawnCloneOfMe => {
            if let Some(arch) = mem.read::<usize>(ped + 0x20)
                && arch >= 0x10000
                && let Some(my_hash) = mem.read::<u64>(arch + 0x18)
                && my_hash != 0
            {
                invoke_void(eng, native::REQUEST_MODEL, &[my_hash]);
                st.pending_ped_spawn = Some(PendingPedSpawn {
                    hash: my_hash,
                    label: "自己分身 / Clone".to_string(),
                    as_npc: true,
                    remove_old: false,
                    old_ped: 0,
                    ticks_left: 120,
                });
                set_toast_level(1, "正在刷出自己的分身...", "Spawning clone of player...");
                poll_pending_ped_spawn(eng, mem, st, ped);
            } else {
                set_toast_level(2, "无法读取当前角色模型哈希", "Could not read current player model hash");
            }
        }
        Command::StripMe => {
            start_appearance_job(
                eng,
                mem,
                st,
                ped,
                ped,
                false,
                0,
                None,
                &[],
                "脱光自己（仅保留身体/头/头发）".to_string(),
                "Strip me (body/head/hair only)".to_string(),
            );
        }
        Command::StripNearestPed => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 50.0)
            {
                start_appearance_job(
                    eng,
                    mem,
                    st,
                    other,
                    other,
                    true,
                    0,
                    None,
                    &[],
                    "脱光最近行人".to_string(),
                    "Strip nearest ped".to_string(),
                );
            } else {
                set_toast_level(2, "50 米内未找到其他行人", "No ped within 50m");
            }
        }
        Command::CopyNearestOutfit => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 50.0)
            {
                start_appearance_job(
                    eng,
                    mem,
                    st,
                    other,
                    ped,
                    false,
                    2,
                    None,
                    &[],
                    "复制最近行人整套穿搭".to_string(),
                    "Copy nearest ped's outfit".to_string(),
                );
            } else {
                set_toast_level(2, "50 米内未找到其他行人", "No ped within 50m");
            }
        }
        Command::SaveCurrentOutfit => {
            if let Some(pieces) = read_wardrobe_pieces_vec(eng, mem, ped) {
                let hashes: Vec<u32> = pieces.iter().filter(|p| !p.is_body && p.piece_hash != 0).map(|p| p.piece_hash).collect();
                if hashes.is_empty() {
                    set_toast_level(2, "当前身上没有可保存的服装单品", "No clothing pieces currently worn to save");
                } else {
                    let count = hashes.len();
                    let slot_num = hub().snapshot.lock().map(|s| s.saved_outfits.len() + 1).unwrap_or(1);
                    let outfit = SavedOutfit {
                        name_zh: format!("已存套装 #{slot_num}（{count} 件）"),
                        name_en: format!("Saved Outfit #{slot_num} ({count} pcs)"),
                        piece_hashes: hashes,
                    };
                    if let Ok(mut s) = hub().snapshot.lock() {
                        s.saved_outfits.push(outfit);
                    }
                    set_toast_bi(
                        format!("已保存当前穿搭为套装 #{slot_num}（共 {count} 件）"),
                        format!("Saved current outfit #{slot_num} ({count} pieces)"),
                    );
                }
            } else {
                set_toast_level(2, "无法读取当前角色穿搭组件", "Could not read current wardrobe pieces");
            }
        }
        Command::ApplySavedOutfit(idx) => {
            let outfit = hub().snapshot.lock().ok().and_then(|s| s.saved_outfits.get(idx).cloned());
            if let Some(o) = outfit {
                start_appearance_job(
                    eng,
                    mem,
                    st,
                    ped,
                    ped,
                    false,
                    0,
                    None,
                    &o.piece_hashes,
                    o.name_zh,
                    o.name_en,
                );
            } else {
                set_toast_level(2, "未找到对应已存套装", "Saved outfit not found");
            }
        }
        Command::ReadMyPieces => read_wardrobe_pieces(eng, mem, ped, false),
        Command::ReadNearestPieces => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 100.0)
            {
                read_wardrobe_pieces(eng, mem, other, true);
            } else {
                set_toast_level(2, "100 米内未找到其他行人", "No ped nearby");
            }
        }
        Command::RemoveWardrobeCategory { cat_hash, for_nearest, label } => {
            if cat_hash == 0 {
                set_toast_level(2, "该部件没有有效类别哈希", "Invalid piece category hash");
                return;
            }
            let target = if for_nearest {
                read_entity_pos(mem, ped)
                    .and_then(|pos| find_nearest_entity(mem, eng.base + eng.offs.ped_pool, pos, ped, 100.0))
            } else {
                Some(ped)
            };
            if let Some(tped) = target {
                start_appearance_job(
                    eng,
                    mem,
                    st,
                    tped,
                    tped,
                    for_nearest,
                    2,
                    Some(cat_hash),
                    &[],
                    format!("脱除单件：{label}"),
                    format!("Remove piece: {label}"),
                );
            } else {
                set_toast_level(2, "100 米内未找到目标行人", "Target ped no longer nearby");
            }
        }
        Command::LoadClothingCatalog => load_clothing_catalog(eng, mem),
        Command::EquipClothingPiece { piece_hash, label } => {
            start_appearance_job(
                eng,
                mem,
                st,
                ped,
                ped,
                false,
                2,
                None,
                &[piece_hash],
                format!("穿戴单品：{label}"),
                format!("Equip piece: {label}"),
            );
        }
        Command::ExplodeAhead(dist) => {
            if let Some(pos) = read_entity_pos(mem, veh.unwrap_or(ped)) {
                let fwd = read_cam_basis(mem, eng.base + eng.offs.cam_mgr)
                    .map(|(_, f)| f)
                    .or_else(|| read_entity_forward(mem, ped))
                    .unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                let blast = Vec3::new(pos.x + fwd.x * dist, pos.y + fwd.y * dist, pos.z + 0.5);
                let ok = trigger_explosion(eng, ped_ref, blast, toggles.explosion_type);
                if ok {
                    set_toast_bi(
                        format!("前方 {dist:.0} 米引爆成功（类型 #{}）", toggles.explosion_type),
                        format!("Exploded {dist:.0}m ahead (type #{})", toggles.explosion_type),
                    );
                } else {
                    set_toast_level(2, "爆炸触发失败", "Explosion native failed");
                }
            }
        }
        Command::ExplodeAllVehicles => {
            let mut count = 0usize;
            for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 128) {
                if Some(v) == veh {
                    continue;
                }
                if let Some(vp) = read_entity_pos(mem, v) {
                    if count < 24 {
                        trigger_explosion(eng, ped_ref, vp, toggles.explosion_type);
                    }
                    let r = make_script_ref(eng, v);
                    if r.is_valid() {
                        invoke_void(eng, native::BREAK_VEHICLE_PART, &[r.lo, r.hi, 0]);
                    }
                    count += 1;
                }
            }
            set_toast_bi(format!("已引爆周围 {count} 辆载具"), format!("Exploded {count} vehicles"));
        }
        Command::KillAllPeds => {
            let mut count = 0usize;
            type GetHealthCompFn = unsafe extern "C" fn(u32) -> usize;
            type SetHealthFn = unsafe extern "C" fn(usize, f32, u32);
            let get_hc: GetHealthCompFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_ped_health_comp) };
            let set_hp: SetHealthFn = unsafe { std::mem::transmute(eng.base + eng.offs.set_ped_health) };
            for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 128) {
                if p_ent == ped {
                    continue;
                }
                if let Some(h) = read_entity_handle(mem, p_ent) {
                    let hc = unsafe { get_hc(h) };
                    if hc >= 0x10000 {
                        unsafe { set_hp(hc, 0.0, 0) };
                    }
                }
                let r = make_script_ref(eng, p_ent);
                if r.is_valid() {
                    invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[r.lo, r.hi]);
                }
                count += 1;
            }
            set_toast_bi(format!("已击倒周围 {count} 名行人"), format!("Killed {count} nearby peds"));
        }
        Command::DeleteNearbyVehicles(radius) => {
            if let Some(my_pos) = read_entity_pos(mem, ped) {
                let mut removed = 0usize;
                type DelEntFn = unsafe extern "C" fn(usize, u8);
                let del: DelEntFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_entity) };
                for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 128) {
                    if Some(v) == veh {
                        continue;
                    }
                    if let Some(vp) = read_entity_pos(mem, v)
                        && vp.dist(my_pos) <= radius
                    {
                        unsafe { del(v, 0) };
                        removed += 1;
                    }
                }
                set_toast_bi(
                    format!("已删除 {radius:.0} 米内 {removed} 辆载具"),
                    format!("Deleted {removed} vehicles within {radius:.0}m"),
                );
            }
        }
        Command::DeleteNearbyPeds(radius) => {
            if let Some(my_pos) = read_entity_pos(mem, ped) {
                let mut removed = 0usize;
                type DelEntFn = unsafe extern "C" fn(usize, u8);
                let del: DelEntFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_entity) };
                for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 128) {
                    if p_ent == ped {
                        continue;
                    }
                    if let Some(pp) = read_entity_pos(mem, p_ent)
                        && pp.dist(my_pos) <= radius
                    {
                        unsafe { del(p_ent, 0) };
                        removed += 1;
                    }
                }
                set_toast_bi(
                    format!("已删除 {radius:.0} 米内 {removed} 名行人"),
                    format!("Deleted {removed} peds within {radius:.0}m"),
                );
            }
        }
        Command::ClearArea(radius) => {
            if let Some(my_pos) = read_entity_pos(mem, ped) {
                let mut v_del = 0usize;
                let mut p_del = 0usize;
                type DelEntFn = unsafe extern "C" fn(usize, u8);
                let del: DelEntFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_entity) };
                for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 128) {
                    if Some(v) == veh {
                        continue;
                    }
                    if let Some(vp) = read_entity_pos(mem, v)
                        && vp.dist(my_pos) <= radius
                    {
                        unsafe { del(v, 0) };
                        v_del += 1;
                    }
                }
                for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 128) {
                    if p_ent == ped {
                        continue;
                    }
                    if let Some(pp) = read_entity_pos(mem, p_ent)
                        && pp.dist(my_pos) <= radius
                    {
                        unsafe { del(p_ent, 0) };
                        p_del += 1;
                    }
                }
                set_toast_bi(
                    format!("已清空 {radius:.0} 米区域：{v_del} 辆载具 / {p_del} 名行人"),
                    format!("Cleared area: {v_del} vehs, {p_del} peds"),
                );
            }
        }
        Command::PedCannon => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 60.0)
            {
                let fwd = read_cam_basis(mem, eng.base + eng.offs.cam_mgr)
                    .map(|(_, f)| f)
                    .or_else(|| read_entity_forward(mem, ped))
                    .unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                let r = make_script_ref(eng, other);
                set_entity_velocity(eng, r, Vec3::new(fwd.x * 45.0, fwd.y * 45.0, 14.0));
                set_toast_bi("行人加农炮发射！", "Ped cannon!");
            } else {
                set_toast_level(2, "60 米内未找到行人", "No ped within 60m");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Continuous Per-Tick Toggles
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn apply_toggles(
    eng: &EngineRuntime,
    mem: &mut SafeMem,
    st: &mut TickInternal,
    t: &Toggles,
    ped: usize,
    ped_ref: ScriptRef,
    veh: Option<usize>,
    veh_ref: ScriptRef,
    dt: f32,
) {
    // God mode + auto-revive.
    if t.god_mode && ped_ref.is_valid() {
        invoke_void(eng, native::SET_PLAYER_INVINCIBLE, &[ped_ref.lo, ped_ref.hi, 1]);
        invoke_void(eng, native::SET_ENTITY_INVINCIBLE, &[ped_ref.lo, ped_ref.hi, 1]);
        if t.auto_revive
            && let Some(handle) = read_entity_handle(mem, ped)
        {
            type IsDeadFn = unsafe extern "C" fn(u32) -> u8;
            let is_dead: IsDeadFn = unsafe { std::mem::transmute(eng.base + eng.offs.is_ped_dead) };
            if unsafe { is_dead(handle) } != 0 {
                type HealFn = unsafe extern "C" fn(usize);
                let h1: HealFn = unsafe { std::mem::transmute(eng.base + eng.offs.heal_ped) };
                let h2: HealFn = unsafe { std::mem::transmute(eng.base + eng.offs.heal_ped_aux) };
                unsafe {
                    h1(ped);
                    h2(ped);
                }
            }
        }
        st.last_god_mode = true;
    } else if st.last_god_mode && ped_ref.is_valid() {
        invoke_void(eng, native::SET_PLAYER_INVINCIBLE, &[ped_ref.lo, ped_ref.hi, 0]);
        invoke_void(eng, native::SET_ENTITY_INVINCIBLE, &[ped_ref.lo, ped_ref.hi, 0]);
        st.last_god_mode = false;
    }

    // Vehicle god mode.
    if t.veh_god_mode && veh_ref.is_valid() {
        invoke_void(eng, native::SET_ENTITY_INVINCIBLE, &[veh_ref.lo, veh_ref.hi, 1]);
        st.last_veh_god_mode = true;
        st.last_veh_god_ref = veh_ref;
    } else if st.last_veh_god_mode {
        let target_ref = if veh_ref.is_valid() { veh_ref } else { st.last_veh_god_ref };
        if target_ref.is_valid() {
            invoke_void(eng, native::SET_ENTITY_INVINCIBLE, &[target_ref.lo, target_ref.hi, 0]);
        }
        st.last_veh_god_mode = false;
        st.last_veh_god_ref = ScriptRef::default();
    }

    // Infinite stamina.
    if t.inf_stamina && ped_ref.is_valid() {
        invoke_void(eng, native::SET_PED_STAMINA_RATIO, &[ped_ref.lo, ped_ref.hi, f32_slot(1.0)]);
    }

    // Super run speed multiplier.
    if ped_ref.is_valid() && ((t.sprint_mult - 1.0).abs() > 0.01 || (st.last_sprint_mult - t.sprint_mult).abs() > 0.01) {
        invoke_void(eng, native::SET_RUN_SPRINT_MULT, &[ped_ref.lo, ped_ref.hi, f32_slot(t.sprint_mult)]);
        st.last_sprint_mult = t.sprint_mult;
    }

    // Never wanted.
    if t.never_wanted {
        invoke_void(eng, native::SET_MAX_WANTED_LEVEL, &[0]);
        if read_wanted_level(eng, mem, ped) > 0 {
            set_wanted_level(eng, mem, ped, 0);
        }
        st.last_never_wanted = true;
    } else if st.last_never_wanted {
        invoke_void(eng, native::SET_MAX_WANTED_LEVEL, &[6]);
        st.last_never_wanted = false;
    }

    // Invisibility.
    if ped_ref.is_valid() && (t.invisible || st.last_invisible) {
        invoke_void(eng, native::SET_ENTITY_VISIBLE, &[ped_ref.lo, ped_ref.hi, u64::from(!t.invisible)]);
        st.last_invisible = t.invisible;
    }

    // Time scale.
    if (t.time_scale - st.last_time_scale).abs() > 0.005 {
        invoke_void(eng, native::SET_TIME_SCALE, &[f32_slot(t.time_scale)]);
        st.last_time_scale = t.time_scale;
    }

    // Freeze time.
    if t.freeze_time {
        invoke_void(eng, native::SET_CLOCK_TIME, &[t.freeze_hour.rem_euclid(24) as u64, 0, 0, 0]);
    }

    // Ped & vehicle densities.
    if (t.ped_density - 1.0).abs() > 0.01 || (st.last_ped_density - t.ped_density).abs() > 0.01 {
        let s = f32_slot(t.ped_density);
        invoke_void(eng, native::SET_PED_DENSITY_1, &[s]);
        invoke_void(eng, native::SET_PED_DENSITY_2, &[s]);
        invoke_void(eng, native::SET_PED_DENSITY_3, &[s]);
        st.last_ped_density = t.ped_density;
    }
    if (t.veh_density - 1.0).abs() > 0.01 || (st.last_veh_density - t.veh_density).abs() > 0.01 {
        let s = f32_slot(t.veh_density);
        invoke_void(eng, native::SET_VEH_DENSITY_1, &[s]);
        invoke_void(eng, native::SET_VEH_DENSITY_2, &[s]);
        invoke_void(eng, native::SET_VEH_DENSITY_3, &[s]);
        st.last_veh_density = t.veh_density;
    }

    // No-Clip fly mode.
    let target = veh.unwrap_or(ped);
    let target_ref = if veh.is_some() { veh_ref } else { ped_ref };
    if t.no_clip {
        if target_ref.is_valid() {
            invoke_void(eng, native::SET_ENTITY_FREEZE, &[target_ref.lo, target_ref.hi, 1]);
            set_entity_velocity(eng, target_ref, Vec3::default());
        }
        if !is_menu_open()
            && let Some(pos) = read_entity_pos(mem, target)
        {
            let (right, fwd) = read_cam_basis(mem, eng.base + eng.offs.cam_mgr).unwrap_or_else(|| {
                let f = read_entity_forward(mem, target).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                (Vec3::new(f.y, -f.x, 0.0), f)
            });
            let (mut mx, mut my, mut mz, mut fast) = (0.0f32, 0.0f32, 0.0f32, false);
            #[cfg(windows)]
            {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                    GetAsyncKeyState, VK_CONTROL, VK_SHIFT, VK_SPACE,
                };
                let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
                if down(b'W' as i32) { my += 1.0; }
                if down(b'S' as i32) { my -= 1.0; }
                if down(b'D' as i32) { mx += 1.0; }
                if down(b'A' as i32) { mx -= 1.0; }
                if down(i32::from(VK_SPACE)) { mz += 1.0; }
                if down(i32::from(VK_CONTROL)) { mz -= 1.0; }
                if down(i32::from(VK_SHIFT)) { fast = true; }
            }
            let pad = latest_pad_sample();
            if pad.connected {
                if pad.left_x.abs() > 0.15 { mx += pad.left_x; }
                if pad.left_y.abs() > 0.15 { my += pad.left_y; }
                if pad.right_trigger > 0.15 { mz += pad.right_trigger; }
                if pad.left_trigger > 0.15 { mz -= pad.left_trigger; }
                if (pad.buttons & 0x1000) != 0 { fast = true; }
            }
            let spd = t.no_clip_speed * if fast { 3.0 } else { 1.0 } * dt;
            if mx.abs() > 0.01 || my.abs() > 0.01 || mz.abs() > 0.01 {
                let nx = pos.x + (fwd.x * my + right.x * mx) * spd;
                let ny = pos.y + (fwd.y * my + right.y * mx) * spd;
                let nz = pos.z + (fwd.z * my + right.z * mx + mz) * spd;
                teleport_entity(mem, target, Vec3::new(nx, ny, nz));
            }
        }
        st.last_no_clip = true;
    } else if st.last_no_clip {
        if target_ref.is_valid() {
            invoke_void(eng, native::SET_ENTITY_FREEZE, &[target_ref.lo, target_ref.hi, 0]);
        }
        st.last_no_clip = false;
    }

    // Super Jump.
    if t.super_jump && !t.no_clip && veh.is_none() && !is_menu_open() && ped_ref.is_valid() {
        let mut jump_now = false;
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SPACE};
            if unsafe { GetAsyncKeyState(i32::from(VK_SPACE)) } < 0 {
                jump_now = true;
            }
        }
        let pad = latest_pad_sample();
        if pad.connected && (pad.buttons & 0x10) != 0 {
            jump_now = true;
        }
        if jump_now && !st.last_jump_held {
            let fwd = read_entity_forward(mem, ped).unwrap_or_default();
            set_entity_velocity(eng, ped_ref, Vec3::new(fwd.x * 7.0, fwd.y * 7.0, 15.0));
        }
        st.last_jump_held = jump_now;
    } else {
        st.last_jump_held = false;
    }

    // Black Hole.
    if t.black_hole
        && let Some(pos) = read_entity_pos(mem, target)
    {
        let fwd = read_cam_basis(mem, eng.base + eng.offs.cam_mgr)
            .map(|(_, f)| f)
            .or_else(|| read_entity_forward(mem, ped))
            .unwrap_or(Vec3::new(0.0, 1.0, 0.0));
        let center = Vec3::new(pos.x + fwd.x * 14.0, pos.y + fwd.y * 14.0, pos.z + 5.0);
        for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 64) {
            if Some(v) == veh {
                continue;
            }
            if let Some(vp) = read_entity_pos(mem, v)
                && vp.dist(center) < 60.0
            {
                let r = make_script_ref(eng, v);
                let dx = center.x - vp.x;
                let dy = center.y - vp.y;
                let dz = center.z - vp.z;
                set_entity_velocity(eng, r, Vec3::new(dx * 1.4, dy * 1.4, dz * 1.4 + 2.0));
            }
        }
        for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 64) {
            if p_ent == ped {
                continue;
            }
            if let Some(pp) = read_entity_pos(mem, p_ent)
                && pp.dist(center) < 50.0
            {
                let r = make_script_ref(eng, p_ent);
                set_entity_velocity(
                    eng,
                    r,
                    Vec3::new((center.x - pp.x) * 1.8, (center.y - pp.y) * 1.8, (center.z - pp.z) * 1.8 + 2.5),
                );
            }
        }
    }

    // Meteor Shower.
    if t.meteor_shower {
        if st.meteor_cooldown == 0 {
            st.meteor_cooldown = 28;
            if let Some(pos) = read_entity_pos(mem, target) {
                st.meteor_rng = st.meteor_rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let angle = ((st.meteor_rng & 0xffff) as f32 / 65536.0) * std::f32::consts::TAU;
                let radius = 16.0 + (((st.meteor_rng >> 16) & 0xff) as f32 / 255.0) * 32.0;
                let impact = Vec3::new(pos.x + angle.cos() * radius, pos.y + angle.sin() * radius, pos.z + 0.5);
                trigger_explosion(eng, ped_ref, impact, t.explosion_type);
            }
        } else {
            st.meteor_cooldown -= 1;
        }
    }
}

fn update_snapshot(eng: &EngineRuntime, mem: &mut SafeMem, tick: u64, ped: usize, veh: Option<usize>) {
    let target = veh.unwrap_or(ped);
    let pos = read_entity_pos(mem, target).unwrap_or_default();
    let fwd = read_entity_forward(mem, target).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
    let heading = fwd.y.atan2(fwd.x).to_degrees();
    let wanted = read_wanted_level(eng, mem, ped);
    let (cash_hand, cash_total) = if tick % 30 == 0 || tick == 1 {
        read_cash(eng)
    } else {
        hub().snapshot.lock().map(|s| (s.cash_hand, s.cash_total)).unwrap_or((0, 0))
    };

    let veh_name = if let Some(v) = veh
        && let Some(arch) = mem.read::<usize>(v + 0x20)
        && arch >= 0x10000
        && let Some(mh) = mem.read::<u64>(arch + 0x18)
    {
        presets()
            .lookup_vehicle_name(mh)
            .map(str::to_string)
            .unwrap_or_else(|| format!("0x{mh:016X}"))
    } else {
        String::new()
    };

    let active_peds = collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 256).len();
    let active_vehs = collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 256).len();

    if let Ok(mut snap) = hub().snapshot.lock() {
        snap.tick_count = tick;
        snap.in_world = true;
        snap.player_pos = pos;
        snap.player_heading = heading;
        snap.in_vehicle = veh.is_some();
        snap.veh_model_name = veh_name;
        snap.wanted_level = wanted;
        snap.cash_hand = cash_hand;
        snap.cash_total = cash_total;
        snap.active_peds = active_peds;
        snap.active_vehs = active_vehs;
    }
}
