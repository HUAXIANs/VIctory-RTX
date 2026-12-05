//! Per-frame RAGE engine tick hook and live trainer execution.
//!
//! All game memory mutations and GTA VI native calls execute strictly inside
//! the hooked game update tick (`on_tick`), consuming commands queued by the
//! D3D12 overlay UI and publishing periodic `Snapshot` updates.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    Command, ModOption, Toggles, WardrobePiece, WeatherItem, hub, is_enabled_env, is_menu_open, latest_pad_sample,
    presets, reload_saved_locations, set_toast,
};

struct EngineRuntime {
    base: usize,
    offs: &'static BuildOffsets,
    natives: NativeTable,
    state: Mutex<TickInternal>,
}

struct TickInternal {
    last_tick_time: Option<Instant>,
    last_no_clip: bool,
    last_invisible: bool,
    last_time_scale: f32,
    last_sprint_mult: f32,
    last_never_wanted: bool,
    last_jump_held: bool,
    preset_cursor: usize,
    pending_spawn_handle: Option<u32>,
    pending_spawn_ticks: u32,
    weathers_loaded: bool,
    meteor_cooldown: u32,
}

impl Default for TickInternal {
    fn default() -> Self {
        Self {
            last_tick_time: None,
            last_no_clip: false,
            last_invisible: false,
            last_time_scale: 1.0,
            last_sprint_mult: 1.0,
            last_never_wanted: false,
            last_jump_held: false,
            preset_cursor: 0,
            pending_spawn_handle: None,
            pending_spawn_ticks: 0,
            weathers_loaded: false,
            meteor_cooldown: 0,
        }
    }
}

static ENGINE: OnceLock<EngineRuntime> = OnceLock::new();
static IN_TICK: AtomicBool = AtomicBool::new(false);
static TICK_COUNTER: AtomicU64 = AtomicU64::new(0);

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

    // Load companion presets and user saved locations up front.
    let p = presets();
    reload_saved_locations();

    // Scan all self-identifying script natives from the mapped PE `.pdata` + `.text`.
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

    // One-time live weather discovery when entering the world.
    if !st.weathers_loaded && tick >= 10 {
        st.weathers_loaded = true;
        refresh_weathers(eng, &mut mem);
    }

    // Check pending async cheat-spawned vehicle -> auto-warp inside if enabled.
    let toggles = crate::state::toggles();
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
                    invoke_void(eng, native::SET_PED_INTO_VEHICLE, &[ped_ref.lo, ped_ref.hi, new_ref.lo, new_ref.hi, (-1i32) as u32 as u64]);
                    set_toast("Spawned & warped into vehicle");
                }
            }
        }
    }

    // Drain & execute queued one-shot commands.
    let queued: Vec<Command> = hub()
        .commands
        .lock()
        .map(|mut q| q.drain(..).collect())
        .unwrap_or_default();
    for cmd in queued {
        execute_command(eng, &mut mem, &mut st, ped, ped_ref, veh, veh_ref, cmd);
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
    // SAFETY: verified `get_ped_vehicle_by_handle` (+0x9ebe80) looks up the ped
    // vehicle component and returns `[comp + 0x8a8]` (the `CVehicle*`) directly.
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
    if clamped == 0 {
        if let Some(info) = get_player_info(eng, mem, ped) {
            type ClearFn = unsafe extern "C" fn(usize);
            let clear_full: ClearFn = unsafe { std::mem::transmute(eng.base + eng.offs.clear_wanted_full) };
            unsafe { clear_full(info) };
        }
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
    let mut name_by_hash = std::collections::HashMap::new();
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

fn read_cash(eng: &EngineRuntime) -> (i64, i64) {
    type CashFn = unsafe extern "C" fn() -> i64;
    let f_hand: CashFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_cash_hand) };
    let f_total: CashFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_cash_total) };
    // SAFETY: verified 0-arg cash getters on Xbox build.
    let hand = unsafe { f_hand() };
    let total = unsafe { f_total() };
    (hand, total)
}

fn give_item_once(eng: &EngineRuntime, ped: usize, item_hash: u32) -> u32 {
    #[repr(C, align(16))]
    struct ZeroBuf([u8; 0x80]);
    let mut out_txn: u32 = 0;
    let mut buf1 = ZeroBuf([0u8; 0x80]);
    let mut buf2 = ZeroBuf([0u8; 0x80]);
    let mut buf3 = ZeroBuf([0u8; 0x80]);
    type GiveFn = unsafe extern "C" fn(
        *mut u32,
        usize,
        u32,
        u32,
        u8,
        u8,
        *mut ZeroBuf,
        *mut ZeroBuf,
        *mut ZeroBuf,
    ) -> u32;
    let func: GiveFn = unsafe { std::mem::transmute(eng.base + eng.offs.give_item_core) };
    // SAFETY: signature verified from caller `+0x4dcf60`.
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
    out_txn
}

static CASH_RESTORE_INV: AtomicU64 = AtomicU64::new(0);
static CASH_RESTORE_VAL: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn cash_noop_cb() -> u64 {
    0
}

unsafe extern "C" fn cash_restore_cb() -> u64 {
    let inv = CASH_RESTORE_INV.load(Ordering::Acquire) as usize;
    if inv >= 0x10000 {
        let orig = CASH_RESTORE_VAL.load(Ordering::Relaxed) as u32;
        // SAFETY: `inv` is the validated `CInventory*` currently being restored during `give_item_core`.
        unsafe { ((inv + 8) as *mut u32).write_volatile(orig) };
    }
    0
}

fn give_cash_amount(eng: &EngineRuntime, mem: &mut SafeMem, ped: usize, amount: u32) -> bool {
    let amt = amount.clamp(1, i32::MAX as u32);
    let Some(handle) = read_entity_handle(mem, ped) else {
        return false;
    };
    type GetInvFn = unsafe extern "C" fn(u32) -> usize;
    let get_inv: GetInvFn = unsafe { std::mem::transmute(eng.base + eng.offs.get_ped_inv) };
    // SAFETY: `get_ped_inv` (+0x50ab0d0) returns `[comp + 0x18]` (`CInventory*`) directly.
    let inv = unsafe { get_inv(handle) };
    if inv < 0x10000 || !mem.is_readable(inv, 0x20) {
        return false;
    }
    let Some(orig_val) = mem.read::<u32>(inv + 8) else {
        return false;
    };

    #[repr(C, align(16))]
    struct CbBuf([u8; 0x80]);
    let mut out_txn: u32 = 0;
    let mut buf1 = CbBuf([0u8; 0x80]);
    let mut buf2 = CbBuf([0u8; 0x80]);
    let mut buf3 = CbBuf([0u8; 0x80]);
    let noop_ptr = (cash_noop_cb as *const () as usize as u64).to_le_bytes();
    let restore_ptr = (cash_restore_cb as *const () as usize as u64).to_le_bytes();
    buf1.0[0x60..0x68].copy_from_slice(&noop_ptr);
    buf2.0[0x30..0x38].copy_from_slice(&restore_ptr);
    buf3.0[0x30..0x38].copy_from_slice(&noop_ptr);

    CASH_RESTORE_VAL.store(u64::from(orig_val), Ordering::Relaxed);
    CASH_RESTORE_INV.store(inv as u64, Ordering::Release);
    let _ = mem.write(inv + 8, amt);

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
    // SAFETY: signature verified from caller `+0x4dcf60`; `[inv + 8]` restored unconditionally below.
    unsafe {
        func(
            &mut out_txn,
            ped,
            id::CASH_ITEM,
            id::TXN_GIVE_ITEM,
            0,
            0,
            &mut buf1,
            &mut buf2,
            &mut buf3,
        );
    }
    let _ = mem.write(inv + 8, orig_val);
    CASH_RESTORE_INV.store(0, Ordering::Release);
    true
}

fn set_entity_velocity(eng: &EngineRuntime, ent_ref: ScriptRef, v: Vec3) {
    if ent_ref.is_valid() {
        let [vlo, vhi] = vec3_slots(v);
        invoke_void(eng, native::SET_ENTITY_VELOCITY, &[ent_ref.lo, ent_ref.hi, vlo, vhi]);
    }
}

fn load_mod_shop(eng: &EngineRuntime, mem: &mut SafeMem, veh: Option<usize>, veh_ref: ScriptRef) {
    let Some(v) = veh else {
        if let Ok(mut s) = hub().snapshot.lock() {
            s.mod_options.clear();
            s.mod_status = "Sit in a vehicle first".to_string();
        }
        set_toast("Mod Shop: sit in a vehicle first");
        return;
    };
    let mut options = Vec::new();
    let p = presets();

    // Strategy 1: probe all known vehicle recipes from companion presets via HAS_VEHICLE_RECIPE + LookSetDB.
    // Strategy 2: walk `g_LookSetDB` (`+0x85681b0`) & `g_RecipeDataBase` (`+0xab83ec0`) for live recipes.
    if let Some(look_db) = mem.read::<usize>(eng.base + eng.offs.look_set_db)
        && look_db >= 0x10000
        && let Some(recipe_base) = mem.read::<usize>(eng.base + eng.offs.recipe_db)
        && recipe_base >= 0x10000
        && let Some(count) = mem.read::<u32>(look_db + 0x14)
        && let Some(offsets_ptr) = mem.read::<usize>(look_db + 0x18)
        && offsets_ptr >= 0x10000
    {
        let limit = (count as usize).min(2048);
        let mut seen = std::collections::HashSet::new();
        for i in 0..limit {
            let Some(rel) = mem.read::<u32>(offsets_ptr + i * 4) else { break };
            if rel == 0 {
                continue;
            }
            let entry = recipe_base + (rel as usize);
            let Some(h) = mem.read::<u32>(entry + 0x20) else { continue };
            if h == 0 || !seen.insert(h) {
                continue;
            }
            let fitted = if veh_ref.is_valid() {
                invoke_raw(eng, native::HAS_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)])
                    .map(|r| (r[0] & 0xff) != 0)
                    .unwrap_or(false)
            } else {
                false
            };
            if fitted || p.recipes.contains_key(&h) {
                let name = p
                    .lookup_recipe_name(h)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Recipe 0x{h:08X}"));
                let cat_hash = mem.read::<u32>(entry + 0x18).unwrap_or(0);
                options.push(ModOption { hash: h, name, category_hash: cat_hash, fitted });
            }
        }
    }

    // Also include companion recipes that weren't in LookSetDB's first pass so user can fit any part.
    if options.len() < 16 && !p.recipes.is_empty() {
        let mut sorted: Vec<(u32, &String)> = p.recipes.iter().map(|(&h, n)| (h, n)).collect();
        sorted.sort_by(|a, b| a.1.cmp(b.1));
        for (h, name) in sorted.into_iter().take(400) {
            if options.iter().any(|o| o.hash == h) {
                continue;
            }
            let fitted = if veh_ref.is_valid() {
                invoke_raw(eng, native::HAS_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)])
                    .map(|r| (r[0] & 0xff) != 0)
                    .unwrap_or(false)
            } else {
                false
            };
            options.push(ModOption { hash: h, name: name.clone(), category_hash: 0, fitted });
        }
    }

    options.sort_by(|a, b| b.fitted.cmp(&a.fitted).then_with(|| a.name.cmp(&b.name)));
    let n = options.len();
    let _ = v;
    if let Ok(mut s) = hub().snapshot.lock() {
        s.mod_options = options;
        s.mod_status = format!("{n} recipes loaded");
    }
    set_toast(format!("Mod Shop: {n} recipes loaded"));
}

fn read_wardrobe_pieces(eng: &EngineRuntime, mem: &mut SafeMem, target_ped: usize, target_label: &str) {
    let Some(handle) = read_entity_handle(mem, target_ped) else {
        set_toast("Wardrobe: invalid ped");
        return;
    };
    type GetComp7Fn = unsafe extern "C" fn(u32) -> usize;
    let func: GetComp7Fn = unsafe { std::mem::transmute(eng.base + eng.offs.get_ped_comp7) };
    let comp7 = unsafe { func(handle) };
    if comp7 < 0x10000 || !mem.is_readable(comp7, 0x170) {
        set_toast("Wardrobe: ped has no appearance component");
        return;
    }
    let count = mem.read::<u32>(comp7 + 0x160).unwrap_or(0) as usize;
    let chunks_ptr = mem.read::<usize>(comp7 + 0x168).unwrap_or(0);
    if count == 0 || count > 256 || chunks_ptr < 0x10000 {
        set_toast(format!("Wardrobe: 0 pieces on {target_label}"));
        return;
    }
    let p = presets();
    let mut pieces = Vec::new();
    for idx in 0..count {
        let chunk_idx = idx / 3;
        let slot = idx % 3;
        let Some(chunk) = mem.read::<usize>(chunks_ptr + chunk_idx * 8) else { break };
        if chunk < 0x10000 {
            continue;
        }
        let item_addr = chunk + slot * 0x28;
        let piece_hash = mem.read::<u32>(item_addr + 0x08).unwrap_or(0);
        let info_ptr = mem.read::<usize>(item_addr).unwrap_or(0);
        let cat_hash = if info_ptr >= 0x10000 {
            mem.read::<u32>(info_ptr + 0x54).unwrap_or(0)
        } else {
            0
        };
        let is_body = cat_hash == id::CAT_HEAD;
        let name = p
            .lookup_clothing_name(piece_hash)
            .map(str::to_string)
            .unwrap_or_else(|| format!("0x{piece_hash:08X}"));
        pieces.push(WardrobePiece { category_hash: cat_hash, piece_hash, name, is_body });
    }
    let n = pieces.len();
    if let Ok(mut s) = hub().snapshot.lock() {
        s.wardrobe_pieces = pieces;
        s.wardrobe_target = target_label.to_string();
    }
    set_toast(format!("Wardrobe: {n} pieces ({target_label})"));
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

#[allow(clippy::too_many_arguments)]
fn execute_command(
    eng: &EngineRuntime,
    mem: &mut SafeMem,
    st: &mut TickInternal,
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
            set_toast("Healed player & repaired vehicle");
        }
        Command::PoliceOff => {
            set_wanted_level(eng, mem, ped, 0);
            set_toast("Wanted level cleared");
        }
        Command::SetWanted(lvl) => {
            if lvl > 0 {
                invoke_void(eng, native::SET_MAX_WANTED_LEVEL, &[6]);
            }
            set_wanted_level(eng, mem, ped, lvl);
            set_toast(format!("Wanted level -> {lvl}"));
        }
        Command::WantedUp => {
            invoke_void(eng, native::SET_MAX_WANTED_LEVEL, &[6]);
            type CheatFn = unsafe extern "C" fn();
            let f: CheatFn = unsafe { std::mem::transmute(eng.base + eng.offs.cheat_wanted_up) };
            unsafe { f() };
            set_toast("Wanted level +1");
        }
        Command::ClearPedTasks => {
            if ped_ref.is_valid() {
                invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[ped_ref.lo, ped_ref.hi]);
            }
            set_toast("Cleared ped tasks");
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
            set_toast(if ok {
                format!("Teleported -> {label} ({x:.0}, {y:.0}, {z:.0})")
            } else {
                format!("Teleport requested -> {label}")
            });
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
                set_toast(format!("Teleported forward {dist:.0}m"));
            }
        }
        Command::TeleportUp(dz) => {
            let target = veh.unwrap_or(ped);
            if let Some(pos) = read_entity_pos(mem, target) {
                teleport_entity(mem, target, Vec3::new(pos.x, pos.y, pos.z + dz));
                set_toast(format!("Teleported up +{dz:.0}m"));
            }
        }
        Command::TeleportNearestPed => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 250.0)
                && let Some(op) = read_entity_pos(mem, other)
            {
                let target = veh.unwrap_or(ped);
                teleport_entity(mem, target, Vec3::new(op.x + 1.5, op.y, op.z + 0.5));
                set_toast(format!("Teleported to nearest ped ({:.0}, {:.0})", op.x, op.y));
            } else {
                set_toast("No ped found within 250m");
            }
        }
        Command::SaveCurrentLocation => {
            let target = veh.unwrap_or(ped);
            if let Some(pos) = read_entity_pos(mem, target) {
                match append_saved_location(pos.x, pos.y, pos.z, None) {
                    Ok(_) => {
                        reload_saved_locations();
                        set_toast(format!("Saved spot ({:.1}, {:.1}, {:.1})", pos.x, pos.y, pos.z));
                    }
                    Err(e) => set_toast(format!("Save failed: {e}")),
                }
            }
        }
        Command::SpawnVehicle { hash, label } => {
            st.pending_spawn_handle = mem.read::<u32>(eng.base + eng.offs.cheat_last_veh_handle);
            st.pending_spawn_ticks = 240; // ~4 seconds async streaming watch
            invoke_void(eng, native::REQUEST_MODEL, &[hash]);
            type SpawnFn = unsafe extern "C" fn(u64);
            let f: SpawnFn = unsafe { std::mem::transmute(eng.base + eng.offs.cheat_spawn_vehicle) };
            // SAFETY: built-in GTA VI vehicle cheat spawner taking 64-bit model hash.
            unsafe { f(hash) };
            set_toast(format!("Spawning vehicle: {label}"));
        }
        Command::WarpNearestVehicle => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(near_v) = find_nearest_entity(mem, eng.base + eng.offs.veh_pool, my_pos, veh.unwrap_or(0), 150.0)
            {
                let vref = make_script_ref(eng, near_v);
                if ped_ref.is_valid() && vref.is_valid() {
                    invoke_void(eng, native::SET_PED_INTO_VEHICLE, &[ped_ref.lo, ped_ref.hi, vref.lo, vref.hi, (-1i32) as u32 as u64]);
                    set_toast("Warped into nearest vehicle");
                }
            } else {
                set_toast("No vehicle within 150m");
            }
        }
        Command::WarpLastVehicle => {
            if ped_ref.is_valid()
                && let Some(ret) = invoke_raw(eng, native::GET_VEHICLE_PED_IS_USING, &[ped_ref.lo, ped_ref.hi, 1])
                && ret[0] != 0
            {
                invoke_void(eng, native::SET_PED_INTO_VEHICLE, &[ped_ref.lo, ped_ref.hi, ret[0], ret[1], (-1i32) as u32 as u64]);
                set_toast("Warped into last vehicle");
            } else {
                set_toast("No last vehicle recorded");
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
                set_toast("Vehicle repaired");
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::FlipVehicle => {
            if let Some(v) = veh
                && let Some(pos) = read_entity_pos(mem, v)
            {
                let fwd = read_entity_forward(mem, v).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                let yaw = fwd.y.atan2(fwd.x);
                let (cy, sy) = (yaw.cos(), yaw.sin());
                // Write clean upright orthonormal basis into [v+0x40..0x70] then teleport +0.8m up.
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
                set_toast("Vehicle flipped upright");
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::SpeedBoost(speed) => {
            if let Some(v) = veh
                && veh_ref.is_valid()
                && let Some(fwd) = read_entity_forward(mem, v)
            {
                set_entity_velocity(eng, veh_ref, Vec3::new(fwd.x * speed, fwd.y * speed, fwd.z * speed + 0.5));
                set_toast(format!("Boost +{speed:.0} m/s"));
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::VehicleJump(vz) => {
            if let Some(v) = veh
                && veh_ref.is_valid()
            {
                let fwd = read_entity_forward(mem, v).unwrap_or_default();
                set_entity_velocity(eng, veh_ref, Vec3::new(fwd.x * 12.0, fwd.y * 12.0, vz));
                set_toast("Vehicle jump!");
            } else {
                set_toast("Not in a vehicle");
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
                    set_toast(format!("Preset: {name}"));
                } else {
                    set_toast("No preset list loaded");
                }
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::ApplyVehiclePreset(h) => {
            if veh_ref.is_valid() {
                invoke_void(eng, native::SET_VEHICLE_PRESET, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                set_toast(format!("Applied preset 0x{h:08X}"));
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::ShutAllDoors => {
            if veh_ref.is_valid() {
                // Verified at +0x4a93040: takes (veh_ref, close_instantly: bool) and shuts all doors.
                invoke_void(eng, native::SET_VEHICLE_DOOR_SHUT, &[veh_ref.lo, veh_ref.hi, 1]);
                set_toast("Shut all vehicle doors");
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::BreakVehiclePart(part) => {
            if veh_ref.is_valid() {
                invoke_void(eng, native::BREAK_VEHICLE_PART, &[veh_ref.lo, veh_ref.hi, part as u32 as u64]);
                set_toast(format!("Detached vehicle part #{part}"));
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::SpinVehicle => {
            if let Some(v) = veh
                && veh_ref.is_valid()
            {
                let fwd = read_entity_forward(mem, v).unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                set_entity_velocity(eng, veh_ref, Vec3::new(-fwd.y * 18.0, fwd.x * 18.0, 6.0));
                set_toast("Spin car!");
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::LoadModShop => load_mod_shop(eng, mem, veh, veh_ref),
        Command::AddVehicleRecipe(h) => {
            if veh_ref.is_valid() {
                invoke_void(eng, native::ADD_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                if let Ok(mut s) = hub().snapshot.lock()
                    && let Some(opt) = s.mod_options.iter_mut().find(|o| o.hash == h)
                {
                    opt.fitted = true;
                }
                set_toast(format!("Fitted recipe 0x{h:08X}"));
            }
        }
        Command::RemoveVehicleRecipe(h) => {
            if veh_ref.is_valid() {
                invoke_void(eng, native::REMOVE_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(h)]);
                if let Ok(mut s) = hub().snapshot.lock()
                    && let Some(opt) = s.mod_options.iter_mut().find(|o| o.hash == h)
                {
                    opt.fitted = false;
                }
                set_toast(format!("Removed recipe 0x{h:08X}"));
            }
        }
        Command::MaxUpgradePerformance | Command::MaxUpgradeAll => {
            if veh_ref.is_valid() {
                let perf_only = matches!(cmd, Command::MaxUpgradePerformance);
                let opts = hub().snapshot.lock().map(|s| s.mod_options.clone()).unwrap_or_default();
                let mut applied = 0usize;
                for o in &opts {
                    let lower = o.name.to_ascii_lowercase();
                    let is_perf = lower.contains("engine")
                        || lower.contains("turbo")
                        || lower.contains("brake")
                        || lower.contains("trans")
                        || lower.contains("susp")
                        || lower.contains("armor");
                    if (!perf_only || is_perf) && applied < 24 {
                        invoke_void(eng, native::ADD_VEHICLE_RECIPE, &[veh_ref.lo, veh_ref.hi, u64::from(o.hash)]);
                        applied += 1;
                    }
                }
                set_toast(format!("Applied {applied} upgrades"));
            } else {
                set_toast("Not in a vehicle");
            }
        }
        Command::SetClockHour(hour) => {
            let h = hour.rem_euclid(24) as u64;
            invoke_void(eng, native::SET_CLOCK_TIME, &[h, 0, 0, 0]);
            crate::state::mutate_toggles(|t| t.freeze_hour = h as i32);
            set_toast(format!("Clock -> {h:02}:00"));
        }
        Command::SetWeatherHash { hash, label } => {
            invoke_void(eng, native::SET_WEATHER_NOW, &[u64::from(hash)]);
            set_toast(format!("Weather -> {label}"));
        }
        Command::NextWeather => {
            type CycleFn = unsafe extern "C" fn();
            let f: CycleFn = unsafe { std::mem::transmute(eng.base + eng.offs.weather_cycle) };
            unsafe { f() };
            set_toast("Next weather");
        }
        Command::RefreshWeathers => {
            refresh_weathers(eng, mem);
            set_toast("Refreshed weather list");
        }
        Command::GiveItem { hash, count, label } => {
            let n = count.clamp(1, 50);
            for _ in 0..n {
                give_item_once(eng, ped, hash);
            }
            set_toast(format!("Gave {label} x{n}"));
        }
        Command::RefreshCash => {
            let (hand, total) = read_cash(eng);
            if let Ok(mut s) = hub().snapshot.lock() {
                s.cash_hand = hand;
                s.cash_total = total;
            }
            set_toast(format!("Cash: ${hand} (Total ${total})"));
        }
        Command::AddCash(amount) => {
            let ok = give_cash_amount(eng, mem, ped, amount);
            let (hand, total) = read_cash(eng);
            if let Ok(mut s) = hub().snapshot.lock() {
                s.cash_hand = hand;
                s.cash_total = total;
            }
            if ok {
                set_toast(format!("Added +${amount} -> Hand ${hand}"));
            } else {
                set_toast("Cash add failed: ped inventory unavailable");
            }
        }
        Command::SwapNearestPed => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 150.0)
            {
                let oref = make_script_ref(eng, other);
                if oref.is_valid() {
                    invoke_void(eng, native::CHANGE_PLAYER_PED, &[0, oref.lo, oref.hi, 0, 0, 0]);
                    invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[oref.lo, oref.hi]);
                    set_toast("Swapped to nearest ped");
                }
            } else {
                set_toast("No ped nearby to swap");
            }
        }
        Command::SwapModelHash { hash, label } => {
            invoke_void(eng, native::REQUEST_MODEL, &[hash]);
            // First check if a ped with this archetype hash is already active in the ped pool.
            let peds = collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 256);
            let mut switched = false;
            for other in peds {
                if other == ped {
                    continue;
                }
                if let Some(arch) = mem.read::<usize>(other + 0x20)
                    && arch >= 0x10000
                    && let Some(mh) = mem.read::<u64>(arch + 0x18)
                    && mh == hash
                {
                    let oref = make_script_ref(eng, other);
                    if oref.is_valid() {
                        invoke_void(eng, native::CHANGE_PLAYER_PED, &[0, oref.lo, oref.hi, 0, 0, 0]);
                        invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[oref.lo, oref.hi]);
                        switched = true;
                        break;
                    }
                }
            }
            set_toast(if switched {
                format!("Model switched -> {label}")
            } else {
                format!("Streamed {label} (no live ped of model nearby)")
            });
        }
        Command::ReadMyPieces => read_wardrobe_pieces(eng, mem, ped, "Me"),
        Command::ReadNearestPieces => {
            if let Some(my_pos) = read_entity_pos(mem, ped)
                && let Some(other) = find_nearest_entity(mem, eng.base + eng.offs.ped_pool, my_pos, ped, 100.0)
            {
                read_wardrobe_pieces(eng, mem, other, "Nearest Ped");
            } else {
                set_toast("No ped nearby");
            }
        }
        Command::ExplodeAhead(dist) => {
            if let Some(pos) = read_entity_pos(mem, veh.unwrap_or(ped)) {
                let fwd = read_cam_basis(mem, eng.base + eng.offs.cam_mgr)
                    .map(|(_, f)| f)
                    .or_else(|| read_entity_forward(mem, ped))
                    .unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                let blast = Vec3::new(pos.x + fwd.x * dist, pos.y + fwd.y * dist, pos.z + 1.0);
                // Impulse shockwave on all nearby vehicles & peds within 18m of blast center.
                let mut hit = 0usize;
                for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 128) {
                    if Some(v) == veh {
                        continue;
                    }
                    if let Some(vp) = read_entity_pos(mem, v)
                        && vp.dist(blast) < 18.0
                    {
                        let r = make_script_ref(eng, v);
                        let dx = vp.x - blast.x;
                        let dy = vp.y - blast.y;
                        let inv = 1.0 / (dx * dx + dy * dy + 0.5).sqrt();
                        set_entity_velocity(eng, r, Vec3::new(dx * inv * 28.0, dy * inv * 28.0, 16.0));
                        hit += 1;
                    }
                }
                for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 128) {
                    if p_ent == ped {
                        continue;
                    }
                    if let Some(pp) = read_entity_pos(mem, p_ent)
                        && pp.dist(blast) < 18.0
                    {
                        let r = make_script_ref(eng, p_ent);
                        set_entity_velocity(eng, r, Vec3::new((pp.x - blast.x) * 4.0, (pp.y - blast.y) * 4.0, 18.0));
                        hit += 1;
                    }
                }
                set_toast(format!("Blast {dist:.0}m ahead ({hit} entities launched)"));
            }
        }
        Command::ExplodeAllVehicles => {
            let mut count = 0usize;
            for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 128) {
                if Some(v) == veh {
                    continue;
                }
                let r = make_script_ref(eng, v);
                if r.is_valid() {
                    for part in 0..4u64 {
                        invoke_void(eng, native::BREAK_VEHICLE_PART, &[r.lo, r.hi, part]);
                    }
                    set_entity_velocity(eng, r, Vec3::new(0.0, 0.0, 22.0));
                    count += 1;
                }
            }
            set_toast(format!("Blasted {count} vehicles"));
        }
        Command::KillAllPeds => {
            let mut count = 0usize;
            for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 128) {
                if p_ent == ped {
                    continue;
                }
                let r = make_script_ref(eng, p_ent);
                if r.is_valid() {
                    invoke_void(eng, native::CLEAR_PED_TASKS_IMMEDIATELY, &[r.lo, r.hi]);
                    set_entity_velocity(eng, r, Vec3::new(0.0, 0.0, -45.0));
                    count += 1;
                }
            }
            set_toast(format!("Cleared {count} nearby peds"));
        }
        Command::DeleteNearbyVehicles(radius) => {
            if let Some(my_pos) = read_entity_pos(mem, ped) {
                let mut removed = 0usize;
                type DelVehFn = unsafe extern "C" fn(usize, u8);
                let del: DelVehFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_vehicle) };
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
                set_toast(format!("Deleted {removed} vehicles within {radius:.0}m"));
            }
        }
        Command::ClearArea(radius) => {
            if let Some(my_pos) = read_entity_pos(mem, ped) {
                let mut v_del = 0usize;
                type DelVehFn = unsafe extern "C" fn(usize, u8);
                let del: DelVehFn = unsafe { std::mem::transmute(eng.base + eng.offs.delete_vehicle) };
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
                let mut p_clr = 0usize;
                for p_ent in collect_pool_entities(mem, eng.base + eng.offs.ped_pool, 128) {
                    if p_ent == ped {
                        continue;
                    }
                    if let Some(pp) = read_entity_pos(mem, p_ent)
                        && pp.dist(my_pos) <= radius
                    {
                        teleport_entity(mem, p_ent, Vec3::new(pp.x, pp.y, pp.z - 250.0));
                        p_clr += 1;
                    }
                }
                set_toast(format!("Cleared area: {v_del} vehs, {p_clr} peds"));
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
                set_toast("Ped cannon!");
            } else {
                set_toast("No ped within 60m");
            }
        }
    }
}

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
    }

    // Vehicle god mode.
    if t.veh_god_mode && veh_ref.is_valid() {
        invoke_void(eng, native::SET_ENTITY_INVINCIBLE, &[veh_ref.lo, veh_ref.hi, 1]);
    }

    // Infinite stamina.
    if t.inf_stamina && ped_ref.is_valid() {
        invoke_void(eng, native::SET_PED_STAMINA_RATIO, &[ped_ref.lo, ped_ref.hi, f32_slot(1.0)]);
    }

    // Super run speed multiplier (edge-applied when changed or active).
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

    // Ped & vehicle densities (only override when user adjusted from 1.0).
    if (t.ped_density - 1.0).abs() > 0.01 {
        let s = f32_slot(t.ped_density);
        invoke_void(eng, native::SET_PED_DENSITY_1, &[s]);
        invoke_void(eng, native::SET_PED_DENSITY_2, &[s]);
        invoke_void(eng, native::SET_PED_DENSITY_3, &[s]);
    }
    if (t.veh_density - 1.0).abs() > 0.01 {
        let s = f32_slot(t.veh_density);
        invoke_void(eng, native::SET_VEH_DENSITY_1, &[s]);
        invoke_void(eng, native::SET_VEH_DENSITY_2, &[s]);
        invoke_void(eng, native::SET_VEH_DENSITY_3, &[s]);
    }

    // No-Clip fly mode (camera-relative WASD/LeftStick + Space/R2 up + Ctrl/L2 down + Shift/L3 fast).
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
            let (right, fwd) = read_cam_basis(mem, eng.base + eng.offs.cam_mgr)
                .unwrap_or_else(|| {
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
                if (pad.buttons & 0x1000) != 0 { fast = true; } // L3 fast boost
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

    // Super Jump (Space on keyboard or X/Square on pad while on foot).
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

    // Black Hole: pull nearby vehicles and peds toward a point 14m in front of the player.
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
                set_entity_velocity(eng, r, Vec3::new((center.x - pp.x) * 1.8, (center.y - pp.y) * 1.8, (center.z - pp.z) * 1.8 + 2.5));
            }
        }
    }

    // Meteor Shower: periodically slam nearby vehicles & peds from above.
    if t.meteor_shower {
        if st.meteor_cooldown == 0 {
            st.meteor_cooldown = 35;
            if let Some(pos) = read_entity_pos(mem, target) {
                for v in collect_pool_entities(mem, eng.base + eng.offs.veh_pool, 32) {
                    if Some(v) == veh {
                        continue;
                    }
                    if let Some(vp) = read_entity_pos(mem, v)
                        && vp.dist(pos) < 80.0
                    {
                        let r = make_script_ref(eng, v);
                        set_entity_velocity(eng, r, Vec3::new(0.0, 0.0, 24.0));
                        break;
                    }
                }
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
