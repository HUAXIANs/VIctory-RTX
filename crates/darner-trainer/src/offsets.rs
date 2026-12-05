//! Per-build RVAs, prologue signatures, and native interop hashes for the
//! native PC Americas Mod Menu & Trainer.
//!
//! Policy note (`docs/asset-policy.md`): this file stores only per-build RVAs
//! under our own names, short entry-point prologue checks, and small numeric
//! interoperability hashes. No game strings or extracted tables live here.

/// Verified per-build offsets for a supported title executable.
#[derive(Debug, Clone, Copy)]
pub struct BuildOffsets {
    pub label: &'static str,
    pub blake3: &'static str,

    // Per-frame engine update hook site (checked against `tick_prologue` before patching).
    pub tick_rva: usize,
    pub tick_prologue: &'static [u8],

    // Core world & entity globals.
    pub player_ped: usize,
    pub player_vehicle: usize,
    pub cam_mgr: usize,
    pub pools_array: usize,
    pub veh_pool: usize,
    pub ped_pool: usize,

    // Entity / script-ref helpers.
    pub make_script_ref: usize,
    pub handle_to_entity: usize,
    pub resolve_ped_ref: usize,
    pub resolve_veh_ref: usize,
    pub resolve_entity_ref: usize,
    pub resolve_veh_handle: usize,
    pub get_ped_vehicle_by_handle: usize,
    pub get_ped_health_comp: usize,
    pub set_ped_health: usize,
    pub get_physics_comp: usize,
    pub set_velocity_fn: usize,
    pub get_veh_look_comp: usize,
    pub get_ped_comp7: usize,
    pub is_ped_dead: usize,
    pub heal_ped: usize,
    pub heal_ped_aux: usize,

    // Ped appearance / wardrobe pipeline & clothing database.
    pub appearance_new_req: usize,
    pub appearance_lookup_slot: usize,
    pub appearance_capture_ped: usize,
    pub appearance_remove_cat: usize,
    pub appearance_add_piece: usize,
    pub appearance_build: usize,
    pub appearance_apply: usize,
    pub appearance_release: usize,
    pub clothing_db: usize,
    pub cloth_lookup: usize,

    // Built-in cheat & vehicle helpers.
    pub cheat_heal_repair: usize,
    pub cheat_wanted_up: usize,
    pub cheat_spawn_vehicle: usize,
    pub cheat_last_veh_handle: usize,
    pub fix_vehicle: usize,
    pub get_veh_door_comp: usize,
    pub set_veh_door_angle: usize,
    pub delete_entity: usize,

    // Wanted & PlayerInfo helpers.
    pub get_player_info: usize,
    pub set_wanted_level: usize,
    pub clear_wanted_full: usize,
    pub clear_wanted_timers: usize,
    pub set_max_wanted: usize,
    pub max_wanted_global: usize,

    // Weather manager & helpers.
    pub weather_mgr: usize,
    pub weather_now_idx: usize,
    pub weather_override_idx: usize,
    pub weather_hash_to_idx: usize,
    pub weather_set_transition: usize,
    pub weather_cycle: usize,

    // Streaming & archetypes.
    pub archetype_lookup: usize,
    pub stream_request: usize,

    // Mod-shop databases & helpers.
    pub look_set_db: usize,
    pub veh_look_set_db: usize,
    pub expand_look_set: usize,
    pub rage_free: usize,
    pub recipe_db: usize,
    pub veh_recipe_db: usize,
    pub veh_preset_db: usize,

    // Inventory, cash & transaction gate helpers.
    pub inv_catalogue_mgr: usize,
    pub item_def_lookup: usize,
    pub get_ped_inv: usize,
    pub get_cash_at_loc: usize,
    pub get_cash_hand: usize,
    pub get_cash_total: usize,
    pub give_item_core: usize,
    pub tx_gate: usize,

    // Explosion queue.
    pub explosion_add: usize,
    pub explosion_queue_base: usize,
}

/// Xbox Series master v1.0.2.1 offsets (verified from binary analysis).
pub const XBOX_SERIES_MASTER: BuildOffsets = BuildOffsets {
    label: "Xbox Series master",
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",

    // Per-frame weather/world update entry:
    //   push r15; push r14; push r12; push rsi; push rdi; push rbx; sub rsp, 0x48
    tick_rva: 0x52a_9590,
    tick_prologue: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x48],

    player_ped: 0xab5_6e38,
    player_vehicle: 0xab7_60c8,
    cam_mgr: 0x99f_ece8,
    pools_array: 0xabb_e7c0,
    veh_pool: 0xabb_e8c8,
    ped_pool: 0xabb_6918,

    make_script_ref: 0x2a_6520,
    handle_to_entity: 0x43_72d0,
    resolve_ped_ref: 0x526_e340,
    resolve_veh_ref: 0xd3_5050,
    resolve_entity_ref: 0x7b_a630,
    resolve_veh_handle: 0x4dd_0bd0,
    get_ped_vehicle_by_handle: 0x9e_be80,
    get_ped_health_comp: 0x50d_be50,
    set_ped_health: 0x197_1180,
    get_physics_comp: 0x50b_b780,
    set_velocity_fn: 0x16f_f9f0,
    get_veh_look_comp: 0x4e6_8150,
    get_ped_comp7: 0x50a_16e0,
    is_ped_dead: 0x4e3_fa30,
    heal_ped: 0x2b8_3c90,
    heal_ped_aux: 0xc6_5570,

    appearance_new_req: 0x1ad_8d40,
    appearance_lookup_slot: 0x277_2490,
    appearance_capture_ped: 0x1ad_8e10,
    appearance_remove_cat: 0x1ad_8ab0,
    appearance_add_piece: 0x277_5560,
    appearance_build: 0x279_93d0,
    appearance_apply: 0x277_82f0,
    appearance_release: 0x277_24c0,
    clothing_db: 0xab5_66c0,
    cloth_lookup: 0x6_5fb0,

    cheat_heal_repair: 0x301_19e0,
    cheat_wanted_up: 0x301_1bc0,
    cheat_spawn_vehicle: 0x301_1d30,
    cheat_last_veh_handle: 0x6a9_3230,
    fix_vehicle: 0x1d1_b1c0,
    get_veh_door_comp: 0x4f1_bf10,
    set_veh_door_angle: 0x1ab_a480,
    delete_entity: 0x9e_a7e0,

    get_player_info: 0x20a_0320,
    set_wanted_level: 0x236_7480,
    clear_wanted_full: 0x56e_3f90,
    clear_wanted_timers: 0x583_4eb0,
    set_max_wanted: 0x582_f070,
    max_wanted_global: 0xa02_06cc,

    weather_mgr: 0xab4_68c0,
    weather_now_idx: 0xab4_bb04,
    weather_override_idx: 0xab4_bb0c,
    weather_hash_to_idx: 0x68_2040,
    weather_set_transition: 0x434_52a0,
    weather_cycle: 0x237_20a0,

    archetype_lookup: 0xbf_810,
    stream_request: 0x16f_7450,

    look_set_db: 0x856_81b0,
    veh_look_set_db: 0xa92_2f20,
    expand_look_set: 0x32e_c820,
    rage_free: 0x4d9_c130,
    recipe_db: 0xab8_3ec0,
    veh_recipe_db: 0xab8_3eb8,
    veh_preset_db: 0xa92_2f18,

    inv_catalogue_mgr: 0x9df_78e0,
    item_def_lookup: 0xb1_ed80,
    get_ped_inv: 0x50a_b0d0,
    get_cash_at_loc: 0xb1_ef00,
    get_cash_hand: 0xb7_c9e0,
    get_cash_total: 0xb7_ca30,
    give_item_core: 0x4d_d290,
    tx_gate: 0xabb_6920,

    explosion_add: 0xfd_82c0,
    explosion_queue_base: 0xa21_b760,
};

pub fn offsets_for_blake3(blake3_hex: &str) -> Option<&'static BuildOffsets> {
    if blake3_hex.eq_ignore_ascii_case(XBOX_SERIES_MASTER.blake3) {
        Some(&XBOX_SERIES_MASTER)
    } else {
        None
    }
}

/// RAGE 9 script native 64-bit hashes (resolved dynamically at load time).
pub mod native {
    pub const PLAYER_PED_ID: u64 = 0x2dfe_46c8_d8a0_daa1;
    pub const GET_PLAYER_PED: u64 = 0x6471_f11f_f69d_8a77;
    pub const SET_PLAYER_INVINCIBLE: u64 = 0x3cdc_5451_252f_7504;
    pub const SET_ENTITY_INVINCIBLE: u64 = 0x3bd9_0347_5a3c_78c9;
    pub const SET_PED_STAMINA_RATIO: u64 = 0x7640_5de0_98a9_7f2f;
    pub const SET_RUN_SPRINT_MULT: u64 = 0x6a7e_ca88_bd12_56ce;
    pub const SET_MAX_WANTED_LEVEL: u64 = 0x11dc_91e6_d75b_42d3;
    pub const SET_ENTITY_FREEZE: u64 = 0x2142_081b_5b71_b7fe;
    pub const SET_ENTITY_VISIBLE: u64 = 0x46f1_79e0_f2f9_2add;
    pub const SET_TIME_SCALE: u64 = 0xe43a_0faf_d2a6_321a;

    pub const SET_PED_DENSITY_1: u64 = 0x68ef_9b06_b887_1b09;
    pub const SET_PED_DENSITY_2: u64 = 0x9949_3085_d9fe_3483;
    pub const SET_PED_DENSITY_3: u64 = 0x2fa6_1552_07fe_6d2e;
    pub const SET_VEH_DENSITY_1: u64 = 0x281f_2aea_2300_c516;
    pub const SET_VEH_DENSITY_2: u64 = 0xf9fd_66af_8509_b6c3;
    pub const SET_VEH_DENSITY_3: u64 = 0x4b75_5579_7dc8_6c67;

    pub const GET_VEHICLE_PED_IS_IN: u64 = 0x1baf_6545_a8d3_4cfd;
    pub const GET_VEHICLE_PED_IS_USING: u64 = 0xe5d1_5782_9f6b_52fe;
    pub const IS_PED_IN_ANY_VEHICLE: u64 = 0x24a8_c3d7_1998_ef09;
    pub const SET_PED_INTO_VEHICLE: u64 = 0xee3a_097b_6582_f6eb;
    pub const SET_VEHICLE_FIXED: u64 = 0x562e_51a9_867e_ed7d;
    pub const SET_VEHICLE_PRESET: u64 = 0x6641_a3e9_5c5a_9bcf;
    pub const ADD_VEHICLE_RECIPE: u64 = 0xf8d9_720a_b963_3c40;
    pub const REMOVE_VEHICLE_RECIPE: u64 = 0xbaf4_5734_dd93_7c4e;
    pub const HAS_VEHICLE_RECIPE: u64 = 0x2a3e_f9b7_c56c_783a;
    pub const BREAK_VEHICLE_PART: u64 = 0xe96d_f8fd_94b9_3678;
    pub const SET_VEHICLE_DOOR_SHUT: u64 = 0xa4ee_0da5_5b00_329b;
    pub const SET_VEHICLE_ENGINE_ON: u64 = 0x3465_d187_49b3_05eb;

    pub const GET_ENTITY_COORDS: u64 = 0x6c66_0bb2_5792_a0f9;
    pub const SET_ENTITY_COORDS: u64 = 0x0121_bbe1_6337_ceb2;
    pub const SET_ENTITY_VELOCITY: u64 = 0x6c02_4422_f1ca_c1ea;
    pub const GET_ENTITY_HEADING: u64 = 0x91d0_aaf8_3dcf_226a;

    pub const SET_CLOCK_TIME: u64 = 0x04d2_1127_c5ad_3a60;
    pub const GET_MS_PER_GAME_MIN: u64 = 0x9afe_13ad_1b34_72ed;
    pub const SET_MS_PER_GAME_MIN: u64 = 0xb725_3097_fb11_24c7;
    pub const SET_WEATHER_NOW: u64 = 0xdf6b_189f_ebc2_f881;

    pub const REQUEST_MODEL: u64 = 0x9db9_03cf_05d7_01c5;
    pub const CREATE_PED: u64 = 0xb6c9_bc96_1ebc_05dd;
    pub const CHANGE_PLAYER_PED: u64 = 0x0ab7_68c9_0340_657c;
    pub const CLEAR_PED_TASKS_IMMEDIATELY: u64 = 0x8a09_47b3_918c_d635;

    pub const ADD_OWNED_EXPLOSION: u64 = 0x9b2b_2fe9_27b5_6e85;
    pub const ADD_EXPLOSION: u64 = 0xc598_5661_ac45_da60;

    pub const GET_GAMEPLAY_CAM_COORD: u64 = 0xf467_a691_a6ac_dfdf;
}

/// Small numeric interop constants for inventory, currency, appearance, and quick characters.
pub mod id {
    pub const CASH_ITEM: u32 = 0x7c40_7083;
    pub const CASH_LOC_HAND: u32 = 0x96f2_de61;
    pub const CASH_LOC_STASH: u32 = 0x0606_76cb;
    pub const CASH_WALLET_CAP: i64 = 20_000;
    pub const TXN_GIVE_ITEM: u32 = 0x0665_32dd;
    pub const INV_OWNER_MAIN: u32 = 0xc000_0001;
    pub const CAT_HEAD: u32 = 0x378a_d10c;
    pub const ENTITY_TYPE_VEH: u8 = 2;
    pub const ENTITY_TYPE_PED: u8 = 3;
    pub const ENTITY_TYPE_OBJ: u8 = 4;

    pub const PED_LUCIA: u64 = 0x6b13_b6b4_3f95_9856;
    pub const PED_JASON: u64 = 0xfbf1_dae4_1545_b75d;
    pub const PED_MANDY: u64 = 0x9546_0bfd_b390_7738;
}
