//! Native PC Americas Mod Menu & Trainer engine for VIctory-RTX.
//!
//! Architecture:
//! - [`engine::install`] scans all self-identifying GTA VI script natives in
//!   the mapped title PE and installs a verified per-frame update hook via
//!   `darner_loader::callhook::hook_entry`.
//! - [`state`] provides the lock-free/mutex bridge shared with `darner-gpu`
//!   (native bilingual D3D12 overlay, `F4` / `R3 + D-Pad Right`) and
//!   `darner-hle` (gamepad shortcut & input capture).
//! - [`presets`] loads optional companion preset catalogs and user saved
//!   locations strictly outside the repository (`%LOCALAPPDATA%\darner\`).

pub mod engine;
pub mod hash;
pub mod memory;
pub mod offsets;
pub mod presets;
pub mod state;

pub use engine::install;
pub use offsets::id;
pub use state::{
    ClothingCatalogItem, Command, LiveItemEntry, MENU_OPEN, ModOption, PadAction, PadSample, SavedOutfit, Snapshot,
    TEXT_INPUT_OPEN, Toggles, WardrobePiece, WeatherItem, drain_pad_actions, is_enabled_env, is_menu_open,
    is_text_input_open, latest_pad_sample, mutate_toggles, presets as companion_presets, push_command,
    push_pad_action, reload_saved_locations, saved_locations, set_menu_open, set_text_input_open, set_toast,
    set_toast_bi, set_toast_level, snapshot, toggles, update_pad_sample,
};
