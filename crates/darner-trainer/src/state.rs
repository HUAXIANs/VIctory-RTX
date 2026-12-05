//! Thread-safe state shared between the D3D12 overlay UI (`darner-gpu`),
//! input capture (`darner-hle`), and the RAGE main-thread tick engine.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::memory::Vec3;
use crate::presets::{CompanionPresets, LocationEntry, load_saved_locations};

/// True while the PC Americas Trainer menu (`F4` / `R3 + Right`) is open.
/// Checked by `darner-hle/gameinput.rs` to swallow title keyboard & nav buttons.
pub static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// True while the user is actively typing in an in-overlay search/name prompt.
pub static TEXT_INPUT_OPEN: AtomicBool = AtomicBool::new(false);

/// Live gamepad sample forwarded from `darner-hle` for No-Clip & Super Jump.
#[derive(Debug, Clone, Copy, Default)]
pub struct PadSample {
    pub left_x: f32,
    pub left_y: f32,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub buttons: u32,
    pub connected: bool,
}

/// High-level gamepad navigation events dispatched from `darner-hle` to the F4 overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadAction {
    ToggleMenu,
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Search,
    PagePrev,
    PageNext,
}

/// Continuous toggles applied every tick on the RAGE update thread.
#[derive(Debug, Clone)]
pub struct Toggles {
    pub god_mode: bool,
    pub auto_revive: bool,
    pub no_clip: bool,
    pub no_clip_speed: f32,
    pub super_jump: bool,
    pub inf_stamina: bool,
    pub sprint_mult: f32,
    pub never_wanted: bool,
    pub invisible: bool,
    pub veh_god_mode: bool,
    pub spawn_inside_veh: bool,
    pub freeze_time: bool,
    pub freeze_hour: i32,
    pub time_scale: f32,
    pub ped_density: f32,
    pub veh_density: f32,
    pub meteor_shower: bool,
    pub black_hole: bool,
    pub explosion_type: i32,
    pub spawn_as_npc: bool,
    pub always_spawn_new_ped: bool,
    pub remove_old_ped: bool,
    pub boost_speed: f32,
}

impl Default for Toggles {
    fn default() -> Self {
        Self {
            god_mode: false,
            auto_revive: true,
            no_clip: false,
            no_clip_speed: 25.0,
            super_jump: false,
            inf_stamina: false,
            sprint_mult: 1.0,
            never_wanted: false,
            invisible: false,
            veh_god_mode: false,
            spawn_inside_veh: true,
            freeze_time: false,
            freeze_hour: 12,
            time_scale: 1.0,
            ped_density: 1.0,
            veh_density: 1.0,
            meteor_shower: false,
            black_hole: false,
            explosion_type: 0,
            spawn_as_npc: false,
            always_spawn_new_ped: true,
            remove_old_ped: false,
            boost_speed: 65.0,
        }
    }
}

/// One-shot commands queued by the F4 overlay and executed on the RAGE update thread.
#[derive(Debug, Clone)]
pub enum Command {
    // Player
    HealAndRepair,
    RefillStamina,
    PoliceOff,
    SetWanted(i32),
    WantedUp,
    ClearPedTasks,

    // Teleport
    TeleportCoords { x: f32, y: f32, z: f32, label: String },
    TeleportForward(f32),
    TeleportUp(f32),
    TeleportNearestPed,
    SaveCurrentLocation,

    // Vehicle
    SpawnVehicle { hash: u64, label: String },
    WarpNearestVehicle,
    WarpLastVehicle,
    FixVehicle,
    FlipVehicle,
    SpeedBoost(f32),
    VehicleJump(f32),
    SetEngineOn(bool),
    NextVehiclePreset,
    ApplyVehiclePreset(u32),
    OpenVehicleDoor(i32),
    CloseVehicleDoor(i32),
    OpenAllDoors,
    ShutAllDoors,
    BreakVehiclePart(i32),
    SpinVehicle,

    // Mod Shop
    LoadModShop,
    ForceRefreshVehicle,
    AddVehicleRecipe(u32),
    RemoveVehicleRecipe(u32),
    MaxUpgradePerformance,
    MaxUpgradeAll,

    // World
    SetClockHour(i32),
    SetWeatherHash { hash: u32, label: String },
    NextWeather,
    RefreshWeathers,

    // Weapons & Items
    LoadLiveItems,
    GiveItem { hash: u32, count: u32, label: String },

    // Money
    RefreshCash,
    FillWallet,
    AddCash(i64),
    SetCash(i64),

    // Model Swap
    SwapModelHash { hash: u64, label: String },
    SwapNearestPed,
    SpawnCloneOfMe,

    // Wardrobe / Naked / Clothing / Outfits
    StripMe,
    StripNearestPed,
    CopyNearestOutfit,
    SaveCurrentOutfit,
    ApplySavedOutfit(usize),
    ReadMyPieces,
    ReadNearestPieces,
    RemoveWardrobeCategory { cat_hash: u32, for_nearest: bool, label: String },
    LoadClothingCatalog,
    EquipClothingPiece { piece_hash: u32, label: String },

    // Fun
    ExplodeAhead(f32),
    ExplodeAllVehicles,
    KillAllPeds,
    DeleteNearbyVehicles(f32),
    DeleteNearbyPeds(f32),
    ClearArea(f32),
    PedCannon,
}

#[derive(Debug, Clone)]
pub struct ModOption {
    pub hash: u32,
    pub name: String,
    pub category_hash: u32,
    pub fitted: bool,
}

#[derive(Debug, Clone)]
pub struct WardrobePiece {
    pub category_hash: u32,
    pub piece_hash: u32,
    pub name: String,
    pub is_body: bool,
}

#[derive(Debug, Clone)]
pub struct ClothingCatalogItem {
    pub piece_hash: u32,
    pub category_hash: u32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SavedOutfit {
    pub name_zh: String,
    pub name_en: String,
    pub piece_hashes: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct LiveItemEntry {
    pub hash: u32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct WeatherItem {
    pub hash: u32,
    pub name: String,
}

/// Live game snapshot read by the F4 overlay UI at ~10 Hz.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub installed: bool,
    pub native_count: usize,
    pub tick_count: u64,
    pub in_world: bool,
    pub player_pos: Vec3,
    pub player_heading: f32,
    pub in_vehicle: bool,
    pub veh_model_name: String,
    pub wanted_level: i32,
    pub cash_hand: i64,
    pub cash_total: i64,
    pub active_peds: usize,
    pub active_vehs: usize,
    pub weathers: Vec<WeatherItem>,
    pub mod_options: Vec<ModOption>,
    pub mod_status_zh: String,
    pub mod_status_en: String,
    pub mod_upgrade_progress: Option<(usize, usize)>,
    pub wardrobe_pieces: Vec<WardrobePiece>,
    pub wardrobe_target_zh: String,
    pub wardrobe_target_en: String,
    pub wardrobe_target_is_nearest: bool,
    pub wardrobe_busy: bool,
    pub clothing_catalog: Vec<ClothingCatalogItem>,
    pub saved_outfits: Vec<SavedOutfit>,
    pub live_items: Vec<LiveItemEntry>,
    pub toast_zh: String,
    pub toast_en: String,
    /// 0 = success/mint, 1 = working/amber, 2 = error/coral
    pub toast_level: u8,
    pub toast_seq: u64,
}

pub struct SharedHub {
    pub toggles: Mutex<Toggles>,
    pub commands: Mutex<VecDeque<Command>>,
    pub snapshot: Mutex<Snapshot>,
    pub pad_sample: Mutex<PadSample>,
    pub pad_actions: Mutex<VecDeque<PadAction>>,
    pub presets: OnceLock<CompanionPresets>,
    pub saved_locations: Mutex<Vec<LocationEntry>>,
}

static HUB: OnceLock<SharedHub> = OnceLock::new();

pub fn hub() -> &'static SharedHub {
    HUB.get_or_init(|| SharedHub {
        toggles: Mutex::new(Toggles::default()),
        commands: Mutex::new(VecDeque::with_capacity(32)),
        snapshot: Mutex::new(Snapshot::default()),
        pad_sample: Mutex::new(PadSample::default()),
        pad_actions: Mutex::new(VecDeque::with_capacity(16)),
        presets: OnceLock::new(),
        saved_locations: Mutex::new(load_saved_locations()),
    })
}

pub fn presets() -> &'static CompanionPresets {
    hub().presets.get_or_init(CompanionPresets::load)
}

pub fn is_menu_open() -> bool {
    MENU_OPEN.load(Ordering::Relaxed)
}

pub fn set_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::Relaxed);
    if !open {
        TEXT_INPUT_OPEN.store(false, Ordering::Relaxed);
    }
}

pub fn is_text_input_open() -> bool {
    TEXT_INPUT_OPEN.load(Ordering::Relaxed)
}

pub fn set_text_input_open(open: bool) {
    TEXT_INPUT_OPEN.store(open, Ordering::Relaxed);
}

pub fn is_enabled_env() -> bool {
    !matches!(std::env::var("DARNER_TRAINER").as_deref(), Ok("0" | "false" | "off" | "OFF"))
}

pub fn push_command(cmd: Command) {
    if let Ok(mut q) = hub().commands.lock() {
        if q.len() < 64 {
            q.push_back(cmd);
        }
    }
}

pub fn set_toast(msg: impl Into<String>) {
    let text = msg.into();
    set_toast_bi(text.clone(), text);
}

pub fn set_toast_bi(zh: impl Into<String>, en: impl Into<String>) {
    set_toast_level(0, zh, en);
}

pub fn set_toast_level(level: u8, zh: impl Into<String>, en: impl Into<String>) {
    if let Ok(mut s) = hub().snapshot.lock() {
        s.toast_zh = zh.into();
        s.toast_en = en.into();
        s.toast_level = level;
        s.toast_seq = s.toast_seq.wrapping_add(1);
    }
}

pub fn update_pad_sample(sample: PadSample) {
    if let Ok(mut p) = hub().pad_sample.lock() {
        *p = sample;
    }
}

pub fn latest_pad_sample() -> PadSample {
    hub().pad_sample.lock().map(|p| *p).unwrap_or_default()
}

pub fn push_pad_action(action: PadAction) {
    if let Ok(mut q) = hub().pad_actions.lock() {
        if q.len() < 32 {
            q.push_back(action);
        }
    }
}

pub fn drain_pad_actions() -> Vec<PadAction> {
    if let Ok(mut q) = hub().pad_actions.lock() {
        q.drain(..).collect()
    } else {
        Vec::new()
    }
}

pub fn snapshot() -> Snapshot {
    hub().snapshot.lock().map(|s| s.clone()).unwrap_or_default()
}

pub fn toggles() -> Toggles {
    hub().toggles.lock().map(|t| t.clone()).unwrap_or_default()
}

pub fn mutate_toggles(f: impl FnOnce(&mut Toggles)) {
    if let Ok(mut t) = hub().toggles.lock() {
        f(&mut t);
    }
}

pub fn saved_locations() -> Vec<LocationEntry> {
    hub().saved_locations.lock().map(|v| v.clone()).unwrap_or_default()
}

pub fn reload_saved_locations() {
    let list = load_saved_locations();
    if let Ok(mut v) = hub().saved_locations.lock() {
        *v = list;
    }
}
