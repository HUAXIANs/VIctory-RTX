//! Native D3D12 bilingual (中文 / English) PC Americas Mod Menu & Trainer overlay.
//!
//! Toggle: `F4` (keyboard) or `R3 + D-Pad Right` (gamepad).
//! Disable completely with `DARNER_TRAINER=0`.
//!
//! Renders over the swapchain backbuffer using `font.rs` (`Microsoft YaHei UI`
//! for Chinese, `Bahnschrift` for headings/UI, `Consolas` for telemetry) and
//! `overlay::draw` (translucent dark glass, HDR PQ + SDR safe), with automatic
//! solid `CopyTextureRegion` fallback.

use std::time::{Duration, Instant};

use darner_core::i18n::{LANGUAGE, saved_language};
use darner_trainer::{
    Command, PadAction, Snapshot, Toggles, companion_presets, drain_pad_actions, hash, id, is_enabled_env,
    is_menu_open, mutate_toggles, push_command, saved_locations, set_menu_open, set_text_input_open, set_toast_bi,
    snapshot, toggles,
};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_BACK, VK_DOWN, VK_ESCAPE, VK_F4, VK_LBUTTON, VK_LEFT, VK_OEM_2, VK_OEM_MINUS, VK_RBUTTON,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};

use super::font::{Canvas, Face, border, bpp, layout_scale, s, shadow, text_px, theme, ui_scale};
use super::{Host, HostList, transition};

const UPLOADS: usize = 4;
const VISIBLE_ROWS: usize = 13;
const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_RATE: Duration = Duration::from_millis(65);
const PANEL_ALPHA: f32 = 0.88;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    Root,
    Player,
    Vehicle,
    SpawnVehicle,
    ModShop,
    Teleport,
    LocationCats,
    LocationCat(String),
    LocationSearchAll,
    SavedLocations,
    World,
    Weathers,
    WeaponsItems,
    ModelSwap,
    Wardrobe,
    Money,
    Fun,
    Credits,
}

#[derive(Clone)]
struct NavFrame {
    page: Page,
    cursor: usize,
    scroll: usize,
    search: String,
}

#[derive(Clone)]
enum RowKind {
    Submenu,
    Toggle(bool),
    Stepper(String),
    Action,
    Info(String),
}

#[derive(Clone)]
struct Row {
    id: RowId,
    label: String,
    kind: RowKind,
}

#[derive(Clone)]
enum RowId {
    // Root
    OpenPage(Page),

    // Player
    ToggleGod,
    ToggleAutoRevive,
    HealRepair,
    RefillStamina,
    ToggleNoClip,
    StepNoClipSpeed,
    ToggleSuperJump,
    ToggleInfStamina,
    StepSprintMult,
    ToggleNeverWanted,
    PoliceOff,
    StepWanted,
    WantedUp,
    ToggleInvisible,
    ClearTasks,

    // Vehicle
    ToggleSpawnInside,
    ToggleVehGod,
    WarpNearestVeh,
    WarpLastVeh,
    FixVeh,
    FlipVeh,
    BoostMed,
    BoostTurbo,
    VehJump,
    NextPreset,
    ShutDoors,
    StepBreakPart,
    SpinCar,
    SpawnTypedVeh,
    SpawnPresetVeh { hash: u64, name: String },

    // Mod Shop
    ModLoad,
    ModMaxPerf,
    ModMaxAll,
    ModToggleRecipe { hash: u32, fitted: bool },

    // Teleport
    TpForward(f32),
    TpUp(f32),
    TpNearestPed,
    TpSaveCurrent,
    TpTo { x: f32, y: f32, z: f32, label: String },
    OpenLocCat(String),

    // World
    StepClockHour,
    ToggleFreezeTime,
    NextWeather,
    RefreshWeathers,
    SetWeather { hash: u32, name: String },
    StepTimeScale,
    StepPedDensity,
    StepVehDensity,

    // Weapons & Items
    StepItemQty,
    GiveTypedItem,
    GivePresetItem { hash: u32, name: String },

    // Model Swap
    ToggleSpawnAsNpc,
    SwapQuickChar { hash: u64, zh: &'static str, en: &'static str },
    SpawnCloneOfMe,
    SwapNearestPed,
    SwapTypedPed,
    SwapPresetPed { hash: u64, name: String },

    // Wardrobe / Naked
    WardrobeStripMe,
    WardrobeStripNearest,
    WardrobeReadMe,
    WardrobeReadNearest,
    WardrobeRemovePiece { cat_hash: u32, for_nearest: bool, label: String },
    StaticInfo,

    // Money
    CashRefresh,
    CashFillWallet,
    CashAdd(i64),
    CashSet(i64),

    // Fun
    StepExplosionType,
    ExplodeAhead,
    ToggleMeteor,
    ToggleBlackHole,
    PedCannon,
    ExplodeAllVehs,
    KillAllPeds,
    DeleteNearVehs,
    DeleteNearPeds,
    ClearArea,

    // Credits / Settings
    ToggleLanguage,
    ReloadPresets,
}

struct Layout {
    pct: u32,
    width: u32,
    height: u32,
    pad_x: u32,
    bar_h: u32,
    header_h: u32,
    telem_h: u32,
    search_h: u32,
    row_h: u32,
    title_px: u32,
    body_px: u32,
    small_px: u32,
    margin_x: u32,
    margin_y: u32,
}

impl Layout {
    fn new(pct: u32) -> Self {
        let lp = layout_scale(pct);
        let pad_x = s(14, lp);
        let bar_h = s(4, lp).max(2);
        let header_h = s(44, lp);
        let telem_h = s(24, lp);
        let search_h = s(26, lp);
        let row_h = s(27, lp);
        let footer_h = s(44, lp);
        let width = s(504, lp);
        let height = bar_h + header_h + telem_h + search_h + row_h * VISIBLE_ROWS as u32 + footer_h + s(10, lp);
        Self {
            pct,
            width,
            height,
            pad_x,
            bar_h,
            header_h,
            telem_h,
            search_h,
            row_h,
            title_px: text_px(18, pct),
            body_px: text_px(14, pct),
            small_px: text_px(12, pct),
            margin_x: s(24, lp),
            margin_y: s(24, lp),
        }
    }

    fn rows_top(&self) -> u32 {
        self.bar_h + self.header_h + self.telem_h + self.search_h
    }
}

struct Buffers {
    blend: bool,
    format: DXGI_FORMAT,
    pct: u32,
    width: u32,
    height: u32,
    pitch: u32,
    uploads: Vec<(ID3D12Resource, *mut u8)>,
    card: ID3D12Resource,
    turn: usize,
    fresh: bool,
    used: bool,
    drawn: Option<(u32, u32)>,
}

// SAFETY: D3D12 resources are free-threaded and written only under the presenter lock.
unsafe impl Send for Buffers {}

impl Buffers {
    fn new(host: &Host, format: DXGI_FORMAT, pct: u32, blend: bool) -> Option<Self> {
        let layout = Layout::new(pct);
        let bytes_each = if blend { 4 } else { bpp(format)? };
        let pitch = (layout.width * bytes_each).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(layout.height);
        let uploads = (0..UPLOADS).map(|_| host.upload_buffer(bytes)).collect::<Option<Vec<_>>>()?;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut card: Option<ID3D12Resource> = None;
        // SAFETY: plain default-heap buffer creation.
        unsafe {
            host.device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut card)
                .ok()?;
        }
        let card = card?;
        crate::cardledger::made(&host.device, &card, crate::cardledger::Kind::OtherLocal);
        Some(Self {
            blend,
            format,
            pct,
            width: layout.width,
            height: layout.height,
            pitch,
            uploads,
            card,
            turn: 0,
            fresh: false,
            used: false,
            drawn: None,
        })
    }

    fn write(&mut self, canvas: &Canvas) {
        if canvas.width != self.width || canvas.height > self.height {
            return;
        }
        let picture = if self.blend {
            canvas.pack_see(self.pitch as usize, theme::BG)
        } else {
            canvas.pack(self.format, self.pitch as usize)
        };
        let Some(picture) = picture else { return };
        self.drawn = Some((canvas.width, canvas.height));
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: mapped upload buffer sized >= picture.len().
        unsafe { std::ptr::copy_nonoverlapping(picture.as_ptr(), self.uploads[self.turn].1, picture.len()) };
        self.fresh = true;
    }
}

pub(super) struct Trainer {
    enabled: bool,
    auto_open_pending: bool,
    zh: bool,
    stack: Vec<NavFrame>,
    searching: bool,
    wanted_pick: i32,
    clock_hour: i32,
    break_part: i32,
    item_qty: u32,
    dirty: bool,
    last_toast_seq: u64,
    last_repaint: Instant,
    prev_keys: [bool; 256],
    repeat_vk: Option<u8>,
    repeat_at: Option<Instant>,
    backbuffer: (u32, u32),
    buffers: Option<Buffers>,
    failed: bool,
    failed_at: Option<(DXGI_FORMAT, u32)>,
}

impl Trainer {
    pub(super) fn new() -> Self {
        let zh = initial_is_chinese();
        let auto_open = std::env::var("DARNER_TRAINER_AUTOOPEN").is_ok_and(|v| v == "1");
        Self {
            enabled: is_enabled_env(),
            auto_open_pending: auto_open,
            zh,
            stack: vec![NavFrame { page: Page::Root, cursor: 0, scroll: 0, search: String::new() }],
            searching: false,
            wanted_pick: 0,
            clock_hour: 12,
            break_part: 0,
            item_qty: 1,
            dirty: true,
            last_toast_seq: 0,
            last_repaint: Instant::now(),
            prev_keys: [false; 256],
            repeat_vk: None,
            repeat_at: None,
            backbuffer: (1920, 1080),
            buffers: None,
            failed: false,
            failed_at: None,
        }
    }

    fn cur(&self) -> &NavFrame {
        self.stack.last().expect("nav stack never empty")
    }

    fn cur_mut(&mut self) -> &mut NavFrame {
        self.stack.last_mut().expect("nav stack never empty")
    }

    fn tr<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.zh { zh } else { en }
    }

    pub(super) fn frame(&mut self) {
        if !self.enabled {
            return;
        }
        // Optional `DARNER_TRAINER_AUTOOPEN=1` opens once the player enters the world (used for live verification).
        if self.auto_open_pending {
            let snap = snapshot();
            if snap.in_world && snap.tick_count >= 12 {
                self.auto_open_pending = false;
                set_menu_open(true);
                self.dirty = true;
            }
        }

        // Drain gamepad actions (`R3 + Right` toggle + D-Pad / A / B / X / LB / RB).
        for act in drain_pad_actions() {
            match act {
                PadAction::ToggleMenu => self.toggle_open(),
                PadAction::Up => self.move_cursor(-1),
                PadAction::Down => self.move_cursor(1),
                PadAction::Left => self.step_selected(-1),
                PadAction::Right => self.step_selected(1),
                PadAction::Select => self.activate_selected(),
                PadAction::Back => self.go_back(),
                PadAction::Search => self.toggle_search(),
                PadAction::PagePrev => self.move_cursor(-(VISIBLE_ROWS as isize)),
                PadAction::PageNext => self.move_cursor(VISIBLE_ROWS as isize),
            }
        }

        if !our_window_focused() {
            return;
        }

        // Poll F4 toggle edge even while closed.
        let f4_now = key_down(VK_F4 as u8);
        let f4_prev = self.prev_keys[VK_F4 as usize];
        self.prev_keys[VK_F4 as usize] = f4_now;
        if f4_now && !f4_prev && !crate::SETTINGS_MENU_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
            self.toggle_open();
            return;
        }

        if !is_menu_open() {
            self.repeat_vk = None;
            return;
        }

        // Periodic repaint (~6 Hz) for live telemetry (XYZ, wanted, cash) & toast updates.
        let snap = snapshot();
        if snap.toast_seq != self.last_toast_seq || self.last_repaint.elapsed() >= Duration::from_millis(160) {
            self.last_toast_seq = snap.toast_seq;
            self.last_repaint = Instant::now();
            self.dirty = true;
        }

        self.poll_keyboard();
        self.poll_mouse();
    }

    fn toggle_open(&mut self) {
        let next = !is_menu_open();
        set_menu_open(next);
        self.searching = false;
        set_text_input_open(false);
        self.dirty = true;
    }

    fn toggle_search(&mut self) {
        self.searching = !self.searching;
        set_text_input_open(self.searching);
        self.dirty = true;
    }

    fn poll_keyboard(&mut self) {
        let now = Instant::now();
        // Text-input mode captures A-Z, 0-9, space, minus/underscore, Backspace, Enter, Esc, Tab.
        if self.searching {
            let shift = key_down(VK_SHIFT as u8);
            for vk in 0x30u8..=0x39u8 {
                if self.key_edge(vk) {
                    self.cur_mut().search.push(vk as char);
                    self.reset_cursor();
                }
            }
            for vk in b'A'..=b'Z' {
                if self.key_edge(vk) {
                    let ch = if shift { vk as char } else { (vk + 32) as char };
                    self.cur_mut().search.push(ch);
                    self.reset_cursor();
                }
            }
            if self.key_edge(VK_SPACE as u8) {
                self.cur_mut().search.push(' ');
                self.reset_cursor();
            }
            if self.key_edge(VK_OEM_MINUS as u8) {
                self.cur_mut().search.push(if shift { '_' } else { '-' });
                self.reset_cursor();
            }
            if self.key_edge(VK_BACK as u8) {
                self.cur_mut().search.pop();
                self.reset_cursor();
            }
            if self.key_edge(VK_RETURN as u8) || self.key_edge(VK_TAB as u8) {
                self.searching = false;
                set_text_input_open(false);
                self.dirty = true;
            }
            if self.key_edge(VK_ESCAPE as u8) {
                self.cur_mut().search.clear();
                self.searching = false;
                set_text_input_open(false);
                self.reset_cursor();
            }
            return;
        }

        // Normal navigation mode.
        if self.key_edge(VK_TAB as u8) || self.key_edge(VK_OEM_2 as u8) {
            self.toggle_search();
            return;
        }
        if self.key_edge(b'L') {
            self.zh = !self.zh;
            self.dirty = true;
        }
        if self.key_edge(VK_RETURN as u8) {
            self.activate_selected();
        }
        if self.key_edge(VK_ESCAPE as u8) || self.key_edge(VK_BACK as u8) {
            self.go_back();
            return;
        }

        // Repeatable arrow keys (`Up`, `Down`, `Left`, `Right`).
        let nav_keys = [VK_UP as u8, VK_DOWN as u8, VK_LEFT as u8, VK_RIGHT as u8];
        let mut fired_edge = false;
        for &vk in &nav_keys {
            if self.key_edge(vk) {
                self.handle_nav_key(vk);
                self.repeat_vk = Some(vk);
                self.repeat_at = Some(now + REPEAT_DELAY);
                fired_edge = true;
            }
        }
        if !fired_edge
            && let Some(vk) = self.repeat_vk
        {
            if key_down(vk) {
                if self.repeat_at.is_some_and(|t| now >= t) {
                    self.handle_nav_key(vk);
                    self.repeat_at = Some(now + REPEAT_RATE);
                }
            } else {
                self.repeat_vk = None;
                self.repeat_at = None;
            }
        }
    }

    fn handle_nav_key(&mut self, vk: u8) {
        match u16::from(vk) {
            VK_UP => self.move_cursor(-1),
            VK_DOWN => self.move_cursor(1),
            VK_LEFT => self.step_selected(-1),
            VK_RIGHT => self.step_selected(1),
            _ => {}
        }
    }

    fn poll_mouse(&mut self) {
        let l_edge = self.key_edge(VK_LBUTTON as u8);
        let r_edge = self.key_edge(VK_RBUTTON as u8);
        if r_edge {
            self.go_back();
            return;
        }
        if !l_edge {
            return;
        }
        let Some((mx, my)) = client_cursor_pos(self.backbuffer) else {
            return;
        };
        let layout = Layout::new(ui_scale(self.backbuffer.1));
        let x0 = layout.margin_x as i32;
        let y0 = layout.margin_y as i32;
        if mx < x0 || mx >= x0 + layout.width as i32 || my < y0 || my >= y0 + layout.height as i32 {
            return;
        }
        let rel_y = (my - y0) as u32;
        let search_top = layout.bar_h + layout.header_h + layout.telem_h;
        if rel_y >= search_top && rel_y < search_top + layout.search_h {
            self.toggle_search();
            return;
        }
        let rows_top = layout.rows_top();
        if rel_y >= rows_top && rel_y < rows_top + layout.row_h * VISIBLE_ROWS as u32 {
            let vis_idx = ((rel_y - rows_top) / layout.row_h) as usize;
            let idx = self.cur().scroll + vis_idx;
            let total = self.build_rows(&toggles(), &snapshot()).len();
            if idx < total {
                self.cur_mut().cursor = idx;
                self.activate_selected();
            }
        }
    }

    fn key_edge(&mut self, vk: u8) -> bool {
        let now = key_down(vk);
        let prev = self.prev_keys[vk as usize];
        self.prev_keys[vk as usize] = now;
        now && !prev
    }

    fn reset_cursor(&mut self) {
        self.cur_mut().cursor = 0;
        self.cur_mut().scroll = 0;
        self.dirty = true;
    }

    fn move_cursor(&mut self, delta: isize) {
        let total = self.build_rows(&toggles(), &snapshot()).len();
        if total == 0 {
            return;
        }
        let frame = self.cur_mut();
        let next = if delta < 0 {
            if frame.cursor == 0 {
                total - 1
            } else {
                frame.cursor.saturating_sub((-delta) as usize)
            }
        } else if frame.cursor + (delta as usize) >= total {
            if delta == 1 { 0 } else { total - 1 }
        } else {
            frame.cursor + (delta as usize)
        };
        frame.cursor = next;
        if frame.cursor < frame.scroll {
            frame.scroll = frame.cursor;
        } else if frame.cursor >= frame.scroll + VISIBLE_ROWS {
            frame.scroll = frame.cursor + 1 - VISIBLE_ROWS;
        }
        self.dirty = true;
    }

    fn go_back(&mut self) {
        if self.searching {
            self.searching = false;
            set_text_input_open(false);
            self.dirty = true;
            return;
        }
        if self.stack.len() > 1 {
            self.stack.pop();
            self.dirty = true;
        } else {
            set_menu_open(false);
            self.dirty = true;
        }
    }

    fn push_page(&mut self, page: Page) {
        self.searching = false;
        set_text_input_open(false);
        self.stack.push(NavFrame { page, cursor: 0, scroll: 0, search: String::new() });
        self.dirty = true;
    }

    fn step_selected(&mut self, dir: i32) {
        let t = toggles();
        let snap = snapshot();
        let rows = self.build_rows(&t, &snap);
        let Some(row) = rows.get(self.cur().cursor) else { return };
        match row.id {
            RowId::StepNoClipSpeed => {
                mutate_toggles(|tg| tg.no_clip_speed = (tg.no_clip_speed + (dir as f32) * 5.0).clamp(5.0, 150.0));
            }
            RowId::StepSprintMult => {
                mutate_toggles(|tg| tg.sprint_mult = ((tg.sprint_mult + (dir as f32) * 0.1) * 10.0).round().clamp(10.0, 15.0) / 10.0);
            }
            RowId::StepWanted => {
                self.wanted_pick = (self.wanted_pick + dir).clamp(0, 5);
            }
            RowId::StepClockHour => {
                self.clock_hour = (self.clock_hour + dir).rem_euclid(24);
                push_command(Command::SetClockHour(self.clock_hour));
            }
            RowId::StepTimeScale => {
                mutate_toggles(|tg| tg.time_scale = ((tg.time_scale + (dir as f32) * 0.1) * 10.0).round().clamp(1.0, 20.0) / 10.0);
            }
            RowId::StepPedDensity => {
                mutate_toggles(|tg| tg.ped_density = ((tg.ped_density + (dir as f32) * 0.25) * 100.0).round().clamp(0.0, 200.0) / 100.0);
            }
            RowId::StepVehDensity => {
                mutate_toggles(|tg| tg.veh_density = ((tg.veh_density + (dir as f32) * 0.25) * 100.0).round().clamp(0.0, 200.0) / 100.0);
            }
            RowId::StepBreakPart => {
                self.break_part = (self.break_part + dir).rem_euclid(8);
            }
            RowId::StepExplosionType => {
                mutate_toggles(|tg| tg.explosion_type = (tg.explosion_type + dir).rem_euclid(71));
            }
            RowId::StepItemQty => {
                self.item_qty = match (self.item_qty, dir > 0) {
                    (1, true) => 5,
                    (5, true) => 10,
                    (10, true) => 1,
                    (1, false) => 10,
                    (5, false) => 1,
                    _ => 5,
                };
            }
            RowId::ToggleLanguage => self.zh = !self.zh,
            _ => return,
        }
        self.dirty = true;
    }

    fn activate_selected(&mut self) {
        let t = toggles();
        let snap = snapshot();
        let rows = self.build_rows(&t, &snap);
        let Some(row) = rows.get(self.cur().cursor).cloned() else { return };
        match row.id {
            RowId::OpenPage(p) => {
                if p == Page::ModShop {
                    push_command(Command::LoadModShop);
                } else if p == Page::Money {
                    push_command(Command::RefreshCash);
                } else if p == Page::Weathers && snap.weathers.is_empty() {
                    push_command(Command::RefreshWeathers);
                }
                self.push_page(p);
            }
            RowId::OpenLocCat(cat) => self.push_page(Page::LocationCat(cat)),

            // Player
            RowId::ToggleGod => mutate_toggles(|tg| tg.god_mode = !tg.god_mode),
            RowId::ToggleAutoRevive => mutate_toggles(|tg| tg.auto_revive = !tg.auto_revive),
            RowId::HealRepair => push_command(Command::HealAndRepair),
            RowId::RefillStamina => push_command(Command::RefillStamina),
            RowId::ToggleNoClip => mutate_toggles(|tg| tg.no_clip = !tg.no_clip),
            RowId::StepNoClipSpeed => self.step_selected(1),
            RowId::ToggleSuperJump => mutate_toggles(|tg| tg.super_jump = !tg.super_jump),
            RowId::ToggleInfStamina => mutate_toggles(|tg| tg.inf_stamina = !tg.inf_stamina),
            RowId::StepSprintMult => self.step_selected(1),
            RowId::ToggleNeverWanted => mutate_toggles(|tg| tg.never_wanted = !tg.never_wanted),
            RowId::PoliceOff => push_command(Command::PoliceOff),
            RowId::StepWanted => push_command(Command::SetWanted(self.wanted_pick)),
            RowId::WantedUp => push_command(Command::WantedUp),
            RowId::ToggleInvisible => mutate_toggles(|tg| tg.invisible = !tg.invisible),
            RowId::ClearTasks => push_command(Command::ClearPedTasks),

            // Vehicle
            RowId::ToggleSpawnInside => mutate_toggles(|tg| tg.spawn_inside_veh = !tg.spawn_inside_veh),
            RowId::ToggleVehGod => mutate_toggles(|tg| tg.veh_god_mode = !tg.veh_god_mode),
            RowId::WarpNearestVeh => push_command(Command::WarpNearestVehicle),
            RowId::WarpLastVeh => push_command(Command::WarpLastVehicle),
            RowId::FixVeh => push_command(Command::FixVehicle),
            RowId::FlipVeh => push_command(Command::FlipVehicle),
            RowId::BoostMed => push_command(Command::SpeedBoost(45.0)),
            RowId::BoostTurbo => push_command(Command::SpeedBoost(90.0)),
            RowId::VehJump => push_command(Command::VehicleJump(14.0)),
            RowId::NextPreset => push_command(Command::NextVehiclePreset),
            RowId::ShutDoors => push_command(Command::ShutAllDoors),
            RowId::StepBreakPart => push_command(Command::BreakVehiclePart(self.break_part)),
            RowId::SpinCar => push_command(Command::SpinVehicle),
            RowId::SpawnTypedVeh => {
                let q = self.cur().search.trim().to_string();
                if q.is_empty() {
                    self.toggle_search();
                } else {
                    let h = hash::parse_hex_or_model(&q);
                    push_command(Command::SpawnVehicle { hash: h, label: q });
                }
            }
            RowId::SpawnPresetVeh { hash, name } => push_command(Command::SpawnVehicle { hash, label: name }),

            // Mod Shop
            RowId::ModLoad => push_command(Command::LoadModShop),
            RowId::ModMaxPerf => push_command(Command::MaxUpgradePerformance),
            RowId::ModMaxAll => push_command(Command::MaxUpgradeAll),
            RowId::ModToggleRecipe { hash, fitted } => {
                if fitted {
                    push_command(Command::RemoveVehicleRecipe(hash));
                } else {
                    push_command(Command::AddVehicleRecipe(hash));
                }
            }

            // Teleport
            RowId::TpForward(d) => push_command(Command::TeleportForward(d)),
            RowId::TpUp(dz) => push_command(Command::TeleportUp(dz)),
            RowId::TpNearestPed => push_command(Command::TeleportNearestPed),
            RowId::TpSaveCurrent => push_command(Command::SaveCurrentLocation),
            RowId::TpTo { x, y, z, label } => push_command(Command::TeleportCoords { x, y, z, label }),

            // World
            RowId::StepClockHour => push_command(Command::SetClockHour(self.clock_hour)),
            RowId::ToggleFreezeTime => mutate_toggles(|tg| {
                tg.freeze_time = !tg.freeze_time;
                tg.freeze_hour = self.clock_hour;
            }),
            RowId::NextWeather => push_command(Command::NextWeather),
            RowId::RefreshWeathers => push_command(Command::RefreshWeathers),
            RowId::SetWeather { hash, name } => push_command(Command::SetWeatherHash { hash, label: name }),
            RowId::StepTimeScale => self.step_selected(1),
            RowId::StepPedDensity => self.step_selected(1),
            RowId::StepVehDensity => self.step_selected(1),

            // Weapons & Items
            RowId::StepItemQty => self.step_selected(1),
            RowId::GiveTypedItem => {
                let q = self.cur().search.trim().to_string();
                if q.is_empty() {
                    self.toggle_search();
                } else {
                    let h = hash::parse_hex_or_joaat(&q);
                    push_command(Command::GiveItem { hash: h, count: self.item_qty, label: q });
                }
            }
            RowId::GivePresetItem { hash, name } => {
                push_command(Command::GiveItem { hash, count: self.item_qty, label: name });
            }

            // Model Swap
            RowId::ToggleSpawnAsNpc => mutate_toggles(|tg| tg.spawn_as_npc = !tg.spawn_as_npc),
            RowId::SwapQuickChar { hash, zh, en } => {
                let label = self.tr(zh, en).to_string();
                push_command(Command::SwapModelHash { hash, label });
            }
            RowId::SpawnCloneOfMe => push_command(Command::SpawnCloneOfMe),
            RowId::SwapNearestPed => push_command(Command::SwapNearestPed),
            RowId::SwapTypedPed => {
                let q = self.cur().search.trim().to_string();
                if q.is_empty() {
                    self.toggle_search();
                } else {
                    let h = hash::parse_hex_or_model(&q);
                    push_command(Command::SwapModelHash { hash: h, label: q });
                }
            }
            RowId::SwapPresetPed { hash, name } => push_command(Command::SwapModelHash { hash, label: name }),

            // Wardrobe / Naked
            RowId::WardrobeStripMe => push_command(Command::StripMe),
            RowId::WardrobeStripNearest => push_command(Command::StripNearestPed),
            RowId::WardrobeReadMe => push_command(Command::ReadMyPieces),
            RowId::WardrobeReadNearest => push_command(Command::ReadNearestPieces),
            RowId::WardrobeRemovePiece { cat_hash, for_nearest, label } => {
                push_command(Command::RemoveWardrobeCategory { cat_hash, for_nearest, label });
            }
            RowId::StaticInfo => {}

            // Money
            RowId::CashRefresh => push_command(Command::RefreshCash),
            RowId::CashFillWallet => push_command(Command::FillWallet),
            RowId::CashAdd(amt) => push_command(Command::AddCash(amt)),
            RowId::CashSet(amt) => push_command(Command::SetCash(amt)),

            // Fun
            RowId::StepExplosionType => self.step_selected(1),
            RowId::ExplodeAhead => push_command(Command::ExplodeAhead(10.0)),
            RowId::ToggleMeteor => mutate_toggles(|tg| tg.meteor_shower = !tg.meteor_shower),
            RowId::ToggleBlackHole => mutate_toggles(|tg| tg.black_hole = !tg.black_hole),
            RowId::PedCannon => push_command(Command::PedCannon),
            RowId::ExplodeAllVehs => push_command(Command::ExplodeAllVehicles),
            RowId::KillAllPeds => push_command(Command::KillAllPeds),
            RowId::DeleteNearVehs => push_command(Command::DeleteNearbyVehicles(80.0)),
            RowId::DeleteNearPeds => push_command(Command::DeleteNearbyPeds(80.0)),
            RowId::ClearArea => push_command(Command::ClearArea(100.0)),

            // Credits
            RowId::ToggleLanguage => self.zh = !self.zh,
            RowId::ReloadPresets => {
                darner_trainer::reload_saved_locations();
                set_toast_bi("已重新加载保存坐标列表", "Reloaded saved locations");
            }
        }
        self.dirty = true;
    }

    fn page_title(&self) -> String {
        match &self.cur().page {
            Page::Root => self.tr("GTA VI 全功能修改器", "AMERICAS PC MENU").to_string(),
            Page::Player => self.tr("玩家选项", "Player").to_string(),
            Page::Vehicle => self.tr("载具控制", "Vehicle").to_string(),
            Page::SpawnVehicle => self.tr("刷出载具", "Spawn Vehicle").to_string(),
            Page::ModShop => self.tr("载具改装店", "Mod Shop").to_string(),
            Page::Teleport => self.tr("位置传送", "Teleport").to_string(),
            Page::LocationCats => self.tr("地标分类", "Location Categories").to_string(),
            Page::LocationCat(c) => translate_loc_cat(c, self.zh),
            Page::LocationSearchAll => self.tr("搜索全部地标", "All Locations").to_string(),
            Page::SavedLocations => self.tr("已保存位置", "Saved Locations").to_string(),
            Page::World => self.tr("世界与天气", "World").to_string(),
            Page::Weathers => self.tr("天气列表", "Weather Types").to_string(),
            Page::WeaponsItems => self.tr("武器与物品", "Weapons & Items").to_string(),
            Page::ModelSwap => self.tr("角色模型替换", "Model Swap").to_string(),
            Page::Wardrobe => self.tr("衣柜与脱衣", "Wardrobe & Naked").to_string(),
            Page::Money => self.tr("金钱管理", "Money").to_string(),
            Page::Fun => self.tr("趣味娱乐", "Fun & Chaos").to_string(),
            Page::Credits => self.tr("设置与致谢", "Settings & Credits").to_string(),
        }
    }

    fn build_rows(&self, t: &Toggles, snap: &Snapshot) -> Vec<Row> {
        let q = self.cur().search.trim().to_ascii_lowercase();
        let presets = companion_presets();
        let row = |id: RowId, zh: &str, en: &str, kind: RowKind| Row {
            id,
            label: self.tr(zh, en).to_string(),
            kind,
        };

        let mut list = match &self.cur().page {
            Page::Root => vec![
                row(RowId::OpenPage(Page::Player), "玩家选项", "Player", RowKind::Submenu),
                row(RowId::OpenPage(Page::Wardrobe), "衣柜与脱衣", "Wardrobe & Naked", RowKind::Submenu),
                row(RowId::OpenPage(Page::WeaponsItems), "武器与物品", "Weapons & Items", RowKind::Submenu),
                row(RowId::OpenPage(Page::Vehicle), "载具控制", "Vehicle", RowKind::Submenu),
                row(RowId::OpenPage(Page::ModShop), "载具改装店", "Mod Shop", RowKind::Submenu),
                row(RowId::OpenPage(Page::Teleport), "位置传送", "Teleport", RowKind::Submenu),
                row(RowId::OpenPage(Page::World), "世界与天气", "World", RowKind::Submenu),
                row(RowId::OpenPage(Page::ModelSwap), "角色模型替换", "Model Swap", RowKind::Submenu),
                row(RowId::OpenPage(Page::Money), "金钱管理", "Money", RowKind::Submenu),
                row(RowId::OpenPage(Page::Fun), "趣味娱乐", "Fun & Chaos", RowKind::Submenu),
                row(RowId::OpenPage(Page::Credits), "设置与致谢", "Settings & Credits", RowKind::Submenu),
            ],
            Page::Player => vec![
                row(RowId::ToggleGod, "无敌模式", "God Mode", RowKind::Toggle(t.god_mode)),
                row(RowId::ToggleAutoRevive, "倒地自动复活", "Auto-Revive", RowKind::Toggle(t.auto_revive)),
                row(RowId::HealRepair, "一键回血并修车", "Heal + Repair Car", RowKind::Action),
                row(RowId::RefillStamina, "一键回满体力", "Refill Stamina", RowKind::Action),
                row(RowId::ToggleNoClip, "自由飞行 (WASD/摇杆 + 空格/Ctrl)", "No-Clip Fly", RowKind::Toggle(t.no_clip)),
                row(
                    RowId::StepNoClipSpeed,
                    "飞行速度",
                    "No-Clip Speed",
                    RowKind::Stepper(if self.zh {
                        format!("< {:.0} 米/秒 >", t.no_clip_speed)
                    } else {
                        format!("< {:.0} m/s >", t.no_clip_speed)
                    }),
                ),
                row(RowId::ToggleSuperJump, "超级跳跃 (空格 / 手柄X)", "Super Jump", RowKind::Toggle(t.super_jump)),
                row(RowId::ToggleInfStamina, "无限体力", "Infinite Stamina", RowKind::Toggle(t.inf_stamina)),
                row(
                    RowId::StepSprintMult,
                    "奔跑速度倍率",
                    "Super Run",
                    RowKind::Stepper(if self.zh {
                        format!("< {:.1}倍 >", t.sprint_mult)
                    } else {
                        format!("< {:.1}x >", t.sprint_mult)
                    }),
                ),
                row(RowId::ToggleNeverWanted, "永不通缉", "Never Wanted", RowKind::Toggle(t.never_wanted)),
                row(RowId::PoliceOff, "立即消除通缉", "Police Off (0 Stars)", RowKind::Action),
                row(
                    RowId::StepWanted,
                    "设置通缉星级 (回车生效)",
                    "Set Wanted Level",
                    RowKind::Stepper(if self.zh {
                        format!("< {} 星 >", self.wanted_pick)
                    } else {
                        format!("< {} ★ >", self.wanted_pick)
                    }),
                ),
                row(RowId::WantedUp, "通缉等级 +1 星", "Wanted +1 Star", RowKind::Action),
                row(RowId::ToggleInvisible, "角色隐身", "Invisibility", RowKind::Toggle(t.invisible)),
                row(RowId::ClearTasks, "清除动作 / 解除卡死", "Clear Ped Tasks", RowKind::Action),
            ],
            Page::Vehicle => vec![
                row(
                    RowId::OpenPage(Page::SpawnVehicle),
                    &format!("刷出载具 ({} 种 + 搜索)", presets.vehicles.len()),
                    &format!("Spawn Vehicle ({} + Search)", presets.vehicles.len()),
                    RowKind::Submenu,
                ),
                row(RowId::ToggleSpawnInside, "刷出后自动上车", "Spawn Inside Vehicle", RowKind::Toggle(t.spawn_inside_veh)),
                row(RowId::ToggleVehGod, "载具无敌", "Vehicle God Mode", RowKind::Toggle(t.veh_god_mode)),
                row(RowId::WarpNearestVeh, "瞬移进最近载具", "Warp Into Nearest Car", RowKind::Action),
                row(RowId::WarpLastVeh, "瞬移回上一辆载具", "Warp Into Last Car", RowKind::Action),
                row(RowId::FixVeh, "瞬间修复载具", "Repair Vehicle", RowKind::Action),
                row(RowId::FlipVeh, "翻正载具", "Flip Upright", RowKind::Action),
                row(RowId::BoostMed, "中速氮气推进 (45 米/秒)", "Speed Boost (45 m/s)", RowKind::Action),
                row(RowId::BoostTurbo, "极速氮气推进 (90 米/秒)", "Turbo Boost (90 m/s)", RowKind::Action),
                row(RowId::VehJump, "载具跳跃", "Vehicle Jump", RowKind::Action),
                row(RowId::NextPreset, "切换下一个预设涂装", "Next Preset Look", RowKind::Action),
                row(RowId::ShutDoors, "关闭全部车门", "Shut All Doors", RowKind::Action),
                row(
                    RowId::StepBreakPart,
                    "拆卸载具部件 (回车生效)",
                    "Break Vehicle Part",
                    RowKind::Stepper(if self.zh {
                        format!("< 第 {} 号 >", self.break_part)
                    } else {
                        format!("< #{} >", self.break_part)
                    }),
                ),
                row(RowId::SpinCar, "旋转飞车", "Spin Car", RowKind::Action),
            ],
            Page::SpawnVehicle => {
                let mut v = vec![row(
                    RowId::SpawnTypedVeh,
                    "按载具名称或 0x哈希 刷出 (按 / 输入)",
                    "Spawn by Typed Name / 0xHash (Press /)",
                    RowKind::Action,
                )];
                for entry in &presets.vehicles {
                    if q.is_empty() || entry.name.to_ascii_lowercase().contains(&q) {
                        v.push(Row {
                            id: RowId::SpawnPresetVeh { hash: entry.hash, name: entry.name.clone() },
                            label: entry.name.clone(),
                            kind: RowKind::Action,
                        });
                    }
                }
                v
            }
            Page::ModShop => {
                let mut v = vec![
                    row(RowId::ModLoad, "重新读取当前载具改装件", "Load Current Car Options", RowKind::Action),
                    row(RowId::ModMaxPerf, "一键性能拉满", "Max Upgrade (Performance)", RowKind::Action),
                    row(RowId::ModMaxAll, "一键全套拉满", "Max Upgrade (All)", RowKind::Action),
                ];
                let status = if self.zh { &snap.mod_status_zh } else { &snap.mod_status_en };
                if !status.is_empty() {
                    v.push(Row {
                        id: RowId::StaticInfo,
                        label: status.clone(),
                        kind: RowKind::Info(if self.zh {
                            format!("{} 项", snap.mod_options.len())
                        } else {
                            format!("{} items", snap.mod_options.len())
                        }),
                    });
                }
                for opt in &snap.mod_options {
                    let disp = decorate_mod_name(&opt.name, self.zh);
                    if q.is_empty()
                        || opt.name.to_ascii_lowercase().contains(&q)
                        || disp.to_ascii_lowercase().contains(&q)
                    {
                        v.push(Row {
                            id: RowId::ModToggleRecipe { hash: opt.hash, fitted: opt.fitted },
                            label: disp,
                            kind: RowKind::Toggle(opt.fitted),
                        });
                    }
                }
                v
            }
            Page::Teleport => vec![
                row(
                    RowId::OpenPage(Page::LocationCats),
                    &format!("分类地标 ({} 类 / {} 处)", presets.location_categories.len(), presets.locations.len()),
                    &format!("Categorized Locations ({} cats / {})", presets.location_categories.len(), presets.locations.len()),
                    RowKind::Submenu,
                ),
                row(
                    RowId::OpenPage(Page::LocationSearchAll),
                    "全局搜索全部地标 (按 / 检索)",
                    "Search All Locations (Press /)",
                    RowKind::Submenu,
                ),
                row(RowId::TpForward(5.0), "向前传送 5 米", "Teleport Forward 5 m", RowKind::Action),
                row(RowId::TpForward(25.0), "向前传送 25 米", "Teleport Forward 25 m", RowKind::Action),
                row(RowId::TpUp(50.0), "向上传送 50 米", "Teleport Up 50 m", RowKind::Action),
                row(RowId::TpNearestPed, "传送至最近行人旁", "Teleport to Nearest Ped", RowKind::Action),
                row(RowId::TpSaveCurrent, "保存当前坐标到本地收藏", "Save Current Location", RowKind::Action),
                row(
                    RowId::OpenPage(Page::SavedLocations),
                    &format!("已保存位置 ({} 处)", saved_locations().len()),
                    &format!("Saved Locations ({})", saved_locations().len()),
                    RowKind::Submenu,
                ),
            ],
            Page::LocationCats => {
                let mut v = Vec::new();
                for cat in &presets.location_categories {
                    let disp = translate_loc_cat(cat, self.zh);
                    if q.is_empty()
                        || cat.to_ascii_lowercase().contains(&q)
                        || disp.to_ascii_lowercase().contains(&q)
                    {
                        let cnt = presets.locations.iter().filter(|l| &l.category == cat).count();
                        v.push(Row {
                            id: RowId::OpenLocCat(cat.clone()),
                            label: if self.zh {
                                format!("{disp} ({cnt} 处)")
                            } else {
                                format!("{disp} ({cnt})")
                            },
                            kind: RowKind::Submenu,
                        });
                    }
                }
                if v.is_empty() {
                    v.push(row(
                        RowId::StaticInfo,
                        "未找到预设文件 (请放入 %LOCALAPPDATA%\\darner\\)",
                        "Place americas_presets.json in %LOCALAPPDATA%\\darner\\",
                        RowKind::Info("0".to_string()),
                    ));
                }
                v
            }
            Page::LocationCat(cat) => presets
                .locations_in_category(cat)
                .into_iter()
                .filter(|l| q.is_empty() || l.name.to_ascii_lowercase().contains(&q))
                .map(|l| Row {
                    id: RowId::TpTo { x: l.x, y: l.y, z: l.z, label: l.name.clone() },
                    label: l.name.clone(),
                    kind: RowKind::Info(format!("{:.0},{:.0}", l.x, l.y)),
                })
                .collect(),
            Page::LocationSearchAll => presets
                .locations
                .iter()
                .filter(|l| {
                    let cat_zh = translate_loc_cat(&l.category, true);
                    q.is_empty()
                        || l.name.to_ascii_lowercase().contains(&q)
                        || l.category.to_ascii_lowercase().contains(&q)
                        || cat_zh.to_ascii_lowercase().contains(&q)
                })
                .take(400)
                .map(|l| Row {
                    id: RowId::TpTo { x: l.x, y: l.y, z: l.z, label: l.name.clone() },
                    label: l.name.clone(),
                    kind: RowKind::Info(translate_loc_cat(&l.category, self.zh)),
                })
                .collect(),
            Page::SavedLocations => {
                let saved = saved_locations();
                if saved.is_empty() {
                    vec![row(RowId::TpSaveCurrent, "暂无保存点 — 按回车保存当前位置", "None yet — Enter to save current spot", RowKind::Action)]
                } else {
                    saved
                        .into_iter()
                        .map(|l| Row {
                            id: RowId::TpTo { x: l.x, y: l.y, z: l.z, label: l.name.clone() },
                            label: l.name,
                            kind: RowKind::Info(format!("{:.0},{:.0}", l.x, l.y)),
                        })
                        .collect()
                }
            }
            Page::World => vec![
                row(RowId::StepClockHour, "设置游戏时间 (左右调参 / 回车)", "Set Clock Hour", RowKind::Stepper(format!("< {:02}:00 >", self.clock_hour))),
                row(RowId::ToggleFreezeTime, "锁定当前时间", "Freeze Time", RowKind::Toggle(t.freeze_time)),
                row(
                    RowId::OpenPage(Page::Weathers),
                    &format!("天气列表 ({} 种)", snap.weathers.len()),
                    &format!("Weather List ({})", snap.weathers.len()),
                    RowKind::Submenu,
                ),
                row(RowId::NextWeather, "切换下一种天气", "Next Weather", RowKind::Action),
                row(
                    RowId::StepTimeScale,
                    "世界时间流速",
                    "Time Scale",
                    RowKind::Stepper(if self.zh {
                        format!("< {:.1}倍 >", t.time_scale)
                    } else {
                        format!("< {:.1}x >", t.time_scale)
                    }),
                ),
                row(
                    RowId::StepPedDensity,
                    "行人密度",
                    "Ped Density",
                    RowKind::Stepper(if self.zh {
                        format!("< {:.2}倍 >", t.ped_density)
                    } else {
                        format!("< {:.2}x >", t.ped_density)
                    }),
                ),
                row(
                    RowId::StepVehDensity,
                    "载具密度",
                    "Vehicle Density",
                    RowKind::Stepper(if self.zh {
                        format!("< {:.2}倍 >", t.veh_density)
                    } else {
                        format!("< {:.2}x >", t.veh_density)
                    }),
                ),
            ],
            Page::Weathers => {
                let mut v = vec![row(RowId::RefreshWeathers, "刷新引擎天气表", "Refresh Live Weather Table", RowKind::Action)];
                for w in &snap.weathers {
                    let disp = translate_weather_name(&w.name, self.zh);
                    if q.is_empty()
                        || w.name.to_ascii_lowercase().contains(&q)
                        || disp.to_ascii_lowercase().contains(&q)
                    {
                        v.push(Row {
                            id: RowId::SetWeather { hash: w.hash, name: disp.clone() },
                            label: disp,
                            kind: RowKind::Info(format!("0x{:08X}", w.hash)),
                        });
                    }
                }
                v
            }
            Page::WeaponsItems => {
                let mut v = vec![
                    row(
                        RowId::StepItemQty,
                        "每次发放数量",
                        "Give Quantity",
                        RowKind::Stepper(if self.zh {
                            format!("< {} 个 >", self.item_qty)
                        } else {
                            format!("< {}x >", self.item_qty)
                        }),
                    ),
                    row(RowId::GiveTypedItem, "按名称或 0x哈希 发放 (按 / 输入)", "Give by Name / 0xHash (Press /)", RowKind::Action),
                ];
                for it in presets
                    .items
                    .iter()
                    .filter(|i| {
                        let disp = decorate_item_name(&i.name, self.zh);
                        q.is_empty()
                            || i.name.to_ascii_lowercase().contains(&q)
                            || disp.to_ascii_lowercase().contains(&q)
                    })
                    .take(400)
                {
                    v.push(Row {
                        id: RowId::GivePresetItem { hash: it.hash, name: it.name.clone() },
                        label: decorate_item_name(&it.name, self.zh),
                        kind: RowKind::Info(format!("0x{:08X}", it.hash)),
                    });
                }
                v
            }
            Page::ModelSwap => {
                let mut v = vec![
                    row(RowId::ToggleSpawnAsNpc, "作为 NPC 刷出 (不替换自己)", "Spawn as NPC (Don't Swap)", RowKind::Toggle(t.spawn_as_npc)),
                    row(
                        RowId::SwapQuickChar { hash: id::PED_LUCIA, zh: "露西亚", en: "Lucia" },
                        "快速切换：露西亚 (女主)",
                        "Quick Character: Lucia",
                        RowKind::Action,
                    ),
                    row(
                        RowId::SwapQuickChar { hash: id::PED_JASON, zh: "杰森", en: "Jason" },
                        "快速切换：杰森 (男主)",
                        "Quick Character: Jason",
                        RowKind::Action,
                    ),
                    row(
                        RowId::SwapQuickChar { hash: id::PED_MANDY, zh: "曼迪", en: "Mandy" },
                        "快速切换：曼迪 (剧情角色)",
                        "Quick Character: Mandy",
                        RowKind::Action,
                    ),
                    row(RowId::SpawnCloneOfMe, "克隆自己 (在面前刷出分身 NPC)", "Spawn Clone of Me", RowKind::Action),
                    row(RowId::SwapNearestPed, "接管最近行人角色", "Become Nearest Ped", RowKind::Action),
                    row(RowId::ClearTasks, "清除动作 (切换后卡死点此)", "Clear Ped Tasks (Unstick)", RowKind::Action),
                    row(RowId::SwapTypedPed, "按模型名或 0x哈希 切换 (按 / 输入)", "Swap by Name / 0xHash (Press /)", RowKind::Action),
                ];
                for ped in presets.peds.iter().filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q)).take(400) {
                    v.push(Row {
                        id: RowId::SwapPresetPed { hash: ped.hash, name: ped.name.clone() },
                        label: ped.name.clone(),
                        kind: RowKind::Action,
                    });
                }
                v
            }
            Page::Wardrobe => {
                let mut v = vec![
                    row(RowId::WardrobeStripMe, "一键脱光自己 (仅留身体/头/头发)", "Strip Me (Body/Head/Hair Only)", RowKind::Action),
                    row(RowId::WardrobeStripNearest, "一键脱光最近行人 (50米内)", "Strip Nearest Ped (50m)", RowKind::Action),
                    row(RowId::WardrobeReadMe, "读取自己当前穿戴部件 (单件脱除)", "Read My Pieces (Remove Single)", RowKind::Action),
                    row(RowId::WardrobeReadNearest, "读取最近行人部件 (单件脱除)", "Read Nearest Ped's Pieces", RowKind::Action),
                ];
                if snap.wardrobe_busy {
                    v.push(row(
                        RowId::StaticInfo,
                        "外观正在构建加载中，请稍候...",
                        "Building appearance, please wait...",
                        RowKind::Info(self.tr("加载中", "Loading").to_string()),
                    ));
                } else if !snap.wardrobe_pieces.is_empty() {
                    let tgt = if self.zh { &snap.wardrobe_target_zh } else { &snap.wardrobe_target_en };
                    v.push(Row {
                        id: RowId::StaticInfo,
                        label: if self.zh {
                            format!("当前已读取目标：{tgt}（选中部件按回车单件脱除）")
                        } else {
                            format!("Target: {tgt} (Enter piece to remove)")
                        },
                        kind: RowKind::Info(if self.zh {
                            format!("{} 件", snap.wardrobe_pieces.len())
                        } else {
                            format!("{} pcs", snap.wardrobe_pieces.len())
                        }),
                    });
                }
                for piece in &snap.wardrobe_pieces {
                    if q.is_empty() || piece.name.to_ascii_lowercase().contains(&q) {
                        let tag = if piece.is_body {
                            self.tr("[身体] ", "[body] ")
                        } else {
                            ""
                        };
                        let badge = if piece.is_body {
                            self.tr("基础身体", "Body").to_string()
                        } else {
                            self.tr("按回车脱除", "Remove").to_string()
                        };
                        v.push(Row {
                            id: RowId::WardrobeRemovePiece {
                                cat_hash: piece.category_hash,
                                for_nearest: snap.wardrobe_target_is_nearest,
                                label: piece.name.clone(),
                            },
                            label: format!("{tag}{}", piece.name),
                            kind: RowKind::Info(badge),
                        });
                    }
                }
                v
            }
            Page::Money => vec![
                row(RowId::StaticInfo, "手头现金", "Cash In Hand", RowKind::Info(format!("${}", snap.cash_hand))),
                row(RowId::StaticInfo, "总计资产", "Total Cash", RowKind::Info(format!("${}", snap.cash_total))),
                row(RowId::CashRefresh, "刷新现金余额", "Refresh Cash Balance", RowKind::Action),
                row(RowId::CashFillWallet, "装满钱包 ($20,000 剧情上限)", "Fill Wallet ($20,000 Cap)", RowKind::Action),
                row(RowId::CashAdd(1_000), "增加 $1,000", "Add $1,000", RowKind::Action),
                row(RowId::CashAdd(5_000), "增加 $5,000", "Add $5,000", RowKind::Action),
                row(RowId::CashAdd(10_000), "增加 $10,000", "Add $10,000", RowKind::Action),
                row(RowId::CashAdd(100_000), "增加 $100,000 (突破钱包上限)", "Add $100,000 (Direct Write)", RowKind::Action),
                row(RowId::CashAdd(1_000_000), "增加 $1,000,000 (直写背包内存)", "Add $1,000,000 (Direct Write)", RowKind::Action),
                row(RowId::CashSet(0), "清空手头现金 ($0)", "Reset Hand Cash ($0)", RowKind::Action),
            ],
            Page::Fun => vec![
                row(
                    RowId::StepExplosionType,
                    "爆炸效果类型 (左右切换 0-70)",
                    "Explosion Type (0-70)",
                    RowKind::Stepper(if self.zh {
                        format!("< 第 {} 号 >", t.explosion_type)
                    } else {
                        format!("< Type #{} >", t.explosion_type)
                    }),
                ),
                row(RowId::ExplodeAhead, "前方 10 米真实爆炸", "Explode 10 m Ahead", RowKind::Action),
                row(RowId::ToggleMeteor, "流星火雨 (周围随机真实爆炸)", "Meteor Shower (Explosions)", RowKind::Toggle(t.meteor_shower)),
                row(RowId::ToggleBlackHole, "黑洞引力 (牵引周围单位)", "Black Hole", RowKind::Toggle(t.black_hole)),
                row(RowId::PedCannon, "行人加农炮 (弹飞最近行人)", "Ped Cannon", RowKind::Action),
                row(RowId::ExplodeAllVehs, "引爆周围全部载具", "Explode All Vehicles", RowKind::Action),
                row(RowId::KillAllPeds, "击倒周围全部行人", "Kill All Nearby Peds", RowKind::Action),
                row(RowId::DeleteNearVehs, "删除 80 米内载具", "Delete Nearby Vehicles (80m)", RowKind::Action),
                row(RowId::DeleteNearPeds, "删除 80 米内行人", "Delete Nearby Peds (80m)", RowKind::Action),
                row(RowId::ClearArea, "清空 100 米全部载具与行人", "Clear Area (100m)", RowKind::Action),
            ],
            Page::Credits => vec![
                row(
                    RowId::ToggleLanguage,
                    "界面语言 (按 L 随时切换)",
                    "Interface Language (Press L)",
                    RowKind::Stepper(if self.zh { "< 简体中文 >".to_string() } else { "< English >".to_string() }),
                ),
                row(RowId::ReloadPresets, "重新加载保存坐标文件", "Reload Saved Locations", RowKind::Action),
                row(RowId::StaticInfo, "已扫描原生函数数量", "Resolved GTA VI Natives", RowKind::Info(format!("{}", snap.native_count))),
                row(RowId::StaticInfo, "引擎每帧钩子计数", "Engine Hook Ticks", RowKind::Info(format!("{}", snap.tick_count))),
                row(
                    RowId::StaticInfo,
                    "伴生预设库统计",
                    "Companion Presets",
                    RowKind::Info(if self.zh {
                        format!("{}地标 / {}载具 / {}模型", presets.locations.len(), presets.vehicles.len(), presets.peds.len())
                    } else {
                        format!("{} locs / {} veh / {} ped", presets.locations.len(), presets.vehicles.len(), presets.peds.len())
                    }),
                ),
                row(RowId::StaticInfo, "PS5 原版作者致谢", "Original PS5 Menu", RowKind::Info("XeMo & James Reborn".to_string())),
                row(RowId::StaticInfo, "PC 原生完整适配", "PC Native Port", RowKind::Info("VIctory-RTX v4.2.1".to_string())),
            ],
        };

        // Keep top-level filter responsive on shorter menus if search query is set.
        if !q.is_empty()
            && matches!(self.cur().page, Page::Root | Page::Player | Page::Vehicle | Page::Teleport | Page::World | Page::Money | Page::Fun)
        {
            list.retain(|r| r.label.to_ascii_lowercase().contains(&q));
        }
        list
    }

    fn render(&self, layout: &Layout, t: &Toggles, snap: &Snapshot) -> Option<Canvas> {
        let mut canvas = Canvas::new(layout.width, layout.height)?;
        canvas.clear(theme::BG);
        canvas.top_gradient_bar(layout.width, layout.bar_h, theme::PINK, theme::CYAN);
        canvas.stroke_border(border(layout.pct), layout.height, theme::BORDER);

        let sh = shadow(layout.pct);
        let title_face = Face::ui(layout.title_px, true);
        let body_face = Face::ui(layout.body_px, false);
        let body_bold = Face::ui(layout.body_px, true);
        let small_face = Face::mono(layout.small_px, false);
        let pad_x = layout.pad_x as i32;
        let right_x = (layout.width - layout.pad_x) as i32;

        // 1. Header banner.
        let hy = layout.bar_h as i32;
        canvas.fill_rect(1, layout.bar_h, layout.width - 1, layout.bar_h + layout.header_h, (24, 18, 40));
        let title = self.page_title();
        canvas.text(pad_x, hy + s(7, layout.pct) as i32, &title, title_face, theme::TEXT, sh);
        let rows = self.build_rows(t, snap);
        let count_str = if rows.is_empty() {
            "0 / 0".to_string()
        } else {
            format!("{} / {}", self.cur().cursor.min(rows.len() - 1) + 1, rows.len())
        };
        canvas.text_right(right_x, hy + s(11, layout.pct) as i32, &count_str, small_face, theme::CYAN, sh);
        canvas.text(
            pad_x,
            hy + s(27, layout.pct) as i32,
            self.tr("F4 / 右摇杆+右 开关  |  L 切换中英", "F4 / R3+Right Toggle  |  L Lang"),
            small_face,
            theme::MUTED,
            0,
        );

        // 2. Live telemetry strip.
        let ty = layout.bar_h + layout.header_h;
        canvas.fill_rect(1, ty, layout.width - 1, ty + layout.telem_h, (13, 10, 22));
        let telem = if snap.in_world {
            if self.zh {
                format!(
                    "坐标 {:.0},{:.0},{:.0}  |  通缉{}星  |  现金${}  |  行人:{} 载具:{}",
                    snap.player_pos.x,
                    snap.player_pos.y,
                    snap.player_pos.z,
                    snap.wanted_level,
                    snap.cash_hand,
                    snap.active_peds,
                    snap.active_vehs
                )
            } else {
                format!(
                    "XYZ {:.0},{:.0},{:.0}  |  ★{}  |  ${}  |  P:{} V:{}",
                    snap.player_pos.x,
                    snap.player_pos.y,
                    snap.player_pos.z,
                    snap.wanted_level,
                    snap.cash_hand,
                    snap.active_peds,
                    snap.active_vehs
                )
            }
        } else if snap.installed {
            if self.zh {
                format!("引擎钩子就绪（已解析 {} 个原生函数）— 等待进入世界...", snap.native_count)
            } else {
                format!("Engine Hook Ready ({} natives) — waiting for world...", snap.native_count)
            }
        } else {
            self.tr("修改器界面就绪（未连接游戏引擎）", "Trainer UI Ready (engine hook inactive)").to_string()
        };
        let fitted_telem = canvas.fitted(&telem, small_face, (layout.width - layout.pad_x * 2) as i32).to_string();
        canvas.text(pad_x, (ty + s(5, layout.pct)) as i32, &fitted_telem, small_face, theme::MINT, 0);

        // 3. Search / input strip.
        let sy = ty + layout.telem_h;
        let search_bg = if self.searching { (40, 28, 66) } else { (19, 15, 32) };
        canvas.fill_rect(1, sy, layout.width - 1, sy + layout.search_h, search_bg);
        let search_txt = if self.searching {
            format!("{} {}_", self.tr("搜索/输入:", "Search/Type:"), self.cur().search)
        } else if !self.cur().search.is_empty() {
            format!("{} {}  ({})", self.tr("筛选:", "Filter:"), self.cur().search, self.tr("/ 修改", "/ Edit"))
        } else {
            self.tr("按 / 或 Tab 键搜索过滤或输入名称", "Press / or Tab to search or type name").to_string()
        };
        let search_col = if self.searching { theme::CYAN } else { theme::MUTED };
        let fitted_search = canvas.fitted(&search_txt, small_face, (layout.width - layout.pad_x * 2) as i32).to_string();
        canvas.text(pad_x, (sy + s(6, layout.pct)) as i32, &fitted_search, small_face, search_col, 0);

        // Divider line.
        let ry0 = layout.rows_top();
        canvas.fill_rect(1, ry0.saturating_sub(1), layout.width - 1, ry0, theme::DIVIDER);

        // 4. Visible menu rows.
        let cursor = self.cur().cursor.min(rows.len().saturating_sub(1));
        let scroll = self.cur().scroll.min(rows.len().saturating_sub(1));
        for vis in 0..VISIBLE_ROWS {
            let idx = scroll + vis;
            let y = ry0 + (vis as u32) * layout.row_h;
            let Some(item) = rows.get(idx) else { continue };
            let selected = idx == cursor;
            if selected {
                canvas.fill_rect(2, y, layout.width - 2, y + layout.row_h, theme::ROW_HI);
                canvas.fill_rect(2, y, 2 + s(4, layout.pct).max(3), y + layout.row_h, theme::CYAN);
            }

            let badge = match &item.kind {
                RowKind::Submenu => (">>".to_string(), theme::CYAN),
                RowKind::Toggle(true) => (self.tr("[开]", "[ON]").to_string(), theme::MINT),
                RowKind::Toggle(false) => (self.tr("[关]", "[OFF]").to_string(), theme::MUTED),
                RowKind::Stepper(s_txt) => (s_txt.clone(), theme::AMBER),
                RowKind::Action => (String::new(), theme::TEXT),
                RowKind::Info(v) => (v.clone(), theme::LABEL),
            };

            let badge_w = if badge.0.is_empty() { 0 } else { canvas.text_width(&badge.0, small_face) + s(10, layout.pct) as i32 };
            let max_lbl_w = (layout.width as i32) - (layout.pad_x as i32) * 2 - badge_w - s(6, layout.pct) as i32;
            let face = if selected { body_bold } else { body_face };
            let lbl_col = if selected { theme::TEXT } else { theme::LABEL };
            let lbl = canvas.fitted(&item.label, face, max_lbl_w.max(40)).to_string();
            canvas.text(pad_x + s(4, layout.pct) as i32, (y + s(5, layout.pct)) as i32, &lbl, face, lbl_col, sh);
            if !badge.0.is_empty() {
                canvas.text_right(right_x, (y + s(6, layout.pct)) as i32, &badge.0, small_face, badge.1, 0);
            }
        }

        // 5. Footer: live toast + controls legend.
        let fy = ry0 + layout.row_h * VISIBLE_ROWS as u32 + s(2, layout.pct);
        canvas.fill_rect(1, fy, layout.width - 1, fy + 1, theme::DIVIDER);
        let raw_toast = if self.zh { &snap.toast_zh } else { &snap.toast_en };
        let toast_line = if !raw_toast.is_empty() {
            raw_toast.clone()
        } else {
            self.tr("就绪 — 回车确认 / 左右调参 / Esc 返回", "Ready — Enter Select / Left-Right Step / Esc Back").to_string()
        };
        let fitted_toast = canvas.fitted(&toast_line, small_face, (layout.width - layout.pad_x * 2) as i32).to_string();
        canvas.text(pad_x, (fy + s(6, layout.pct)) as i32, &fitted_toast, small_face, theme::AMBER, 0);
        let hint = self.tr("↑↓选择  ←→调参  回车/A确认  Esc/B返回  /搜索", "Arrows Nav  Enter/A OK  Esc/B Back  / Search");
        let fitted_hint = canvas.fitted(hint, small_face, (layout.width - layout.pad_x * 2) as i32).to_string();
        canvas.text(pad_x, (fy + s(23, layout.pct)) as i32, &fitted_hint, small_face, theme::MUTED, 0);

        Some(canvas)
    }

    pub(super) fn draw(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource, (width, height): (u32, u32), format: DXGI_FORMAT) {
        if !self.enabled || !is_menu_open() {
            return;
        }
        self.backbuffer = (width, height);
        let pct = ui_scale(height);
        if self.failed && self.failed_at == Some((format, pct)) {
            return;
        }

        #[cfg(any(feature = "diagnostics", feature = "record"))]
        let _ours = crate::replay::record::unrecorded();

        let want_blend = super::overlay::takes(format);
        if self.buffers.as_ref().is_none_or(|b| (b.format, b.pct, b.blend) != (format, pct, want_blend)) {
            std::mem::forget(self.buffers.take());
            self.buffers = Buffers::new(host, format, pct, want_blend);
            self.failed = self.buffers.is_none();
            self.failed_at = self.failed.then_some((format, pct));
            self.dirty = true;
        }

        let layout = Layout::new(pct);
        if std::mem::take(&mut self.dirty) {
            let t = toggles();
            let snap = snapshot();
            if let Some(canvas) = self.render(&layout, &t, &snap)
                && let Some(buffers) = &mut self.buffers
            {
                buffers.write(&canvas);
            }
        }

        let Some(buffers) = &mut self.buffers else { return };
        let Some(drawn) = buffers.drawn else { return };
        let (w, h) = (drawn.0.min(width), drawn.1.min(height));
        let at = (layout.margin_x.min(width.saturating_sub(w)), layout.margin_y.min(height.saturating_sub(h)));

        if buffers.blend {
            // SAFETY: open command list and live upload/default buffers.
            unsafe {
                if std::mem::take(&mut buffers.fresh) {
                    if std::mem::replace(&mut buffers.used, true) {
                        crate::barstat::rb(&list.list, &[transition(&buffers.card, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
                    }
                    list.list.CopyResource(&buffers.card, &buffers.uploads[buffers.turn].0);
                    crate::barstat::rb(&list.list, &[transition(&buffers.card, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)]);
                }
            }
            if !super::overlay::draw(host, list, back, format, (width, height), &buffers.card, buffers.pitch, at, (w, h), PANEL_ALPHA) {
                self.buffers = None;
                self.dirty = true;
            }
            return;
        }

        // Solid CopyTextureRegion fallback when overlay pipeline is unavailable.
        let cmd = &list.list;
        // SAFETY: open list, live resources, box clamped within both.
        unsafe {
            if std::mem::take(&mut buffers.fresh) {
                if std::mem::replace(&mut buffers.used, true) {
                    crate::barstat::rb(cmd, &[transition(&buffers.card, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
                }
                cmd.CopyResource(&buffers.card, &buffers.uploads[buffers.turn].0);
                crate::barstat::rb(cmd, &[transition(&buffers.card, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            }
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffers.card),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: format,
                            Width: buffers.width,
                            Height: buffers.height,
                            Depth: 1,
                            RowPitch: buffers.pitch,
                        },
                    },
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(back),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let part = D3D12_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
            cmd.CopyTextureRegion(&to, at.0, at.1, 0, &from, Some(&part));
        }
    }
}

// ---------------------------------------------------------------------------
// Generic Chinese display translations for categories, weather & tags.
// ---------------------------------------------------------------------------

fn translate_loc_cat(cat: &str, zh: bool) -> String {
    if !zh {
        return cat.to_string();
    }
    match cat {
        "Saved" => "已保存坐标",
        "Abandoned" => "废弃建筑",
        "Airports / hangars" => "机场与机库",
        "Auto shops" => "汽修与改装店",
        "Banks" => "银行",
        "Barbers / salons" => "理发与美容院",
        "Bars / clubs" => "酒吧与夜店",
        "Clothing" => "服装店",
        "Convenience stores" => "便利店",
        "Fences" => "黑市销赃点",
        "Food and drink" => "餐饮美食",
        "Gas stations" => "加油站",
        "Gun shops" => "武器店",
        "Hotels / motels" => "酒店与旅馆",
        "Houses / apartments" => "住宅与公寓",
        "Jewellers" => "珠宝店",
        "Leisure" => "休闲娱乐",
        "Liquor stores" => "酒类专卖店",
        "Marinas / boats" => "码头与游艇",
        "Military" => "军事区域",
        "Offices" => "办公大楼",
        "Other places" => "其他地点",
        "Pawn shops" => "典当行",
        "Police / fire / medical" => "警局 / 消防 / 医院",
        "Stores" => "综合商店",
        "Tattoo parlours" => "纹身店",
        "Warehouses / industrial" => "仓库与工业区",
        other => other,
    }
    .to_string()
}

fn translate_weather_name(name: &str, zh: bool) -> String {
    if !zh {
        return name.to_string();
    }
    let key = name.trim().to_ascii_lowercase();
    let zh_label = match key.as_str() {
        "sunny" => Some("晴天"),
        "clear" => Some("晴朗"),
        "extrasunny" => Some("烈日晴空"),
        "clouds" => Some("多云"),
        "cloudy" => Some("阴云"),
        "overcast" => Some("阴天"),
        "rain" => Some("降雨"),
        "drizzle" => Some("毛毛雨"),
        "clearing" => Some("雨后初晴"),
        "thunder" => Some("雷雨"),
        "thunderstorm" => Some("雷暴"),
        "storm" => Some("暴风雨"),
        "smog" => Some("薄雾"),
        "foggy" => Some("大雾"),
        "fog" => Some("浓雾"),
        "misty" => Some("轻雾"),
        "haze" => Some("雾霾"),
        "hail" => Some("冰雹"),
        "hurricane" => Some("飓风"),
        "tropical_storm" => Some("热带风暴"),
        "snow" => Some("降雪"),
        "snowlight" => Some("小雪"),
        "blizzard" => Some("暴风雪"),
        "xmas" => Some("圣诞雪景"),
        "halloween" => Some("万圣夜"),
        "neutral" => Some("中性天气"),
        "humid" => Some("闷热潮湿"),
        "heatwave" => Some("热浪"),
        "sandstorm" => Some("沙尘暴"),
        "windy" => Some("大风"),
        "lightning" => Some("闪电"),
        "sunset" => Some("日落黄昏"),
        "sunrise" => Some("日出清晨"),
        "night" => Some("夜晚"),
        "rainbow" => Some("彩虹"),
        _ => None,
    };
    match zh_label {
        Some(cn) => format!("{cn} ({name})"),
        None => name.to_string(),
    }
}

fn decorate_mod_name(name: &str, zh: bool) -> String {
    if !zh {
        return name.to_string();
    }
    let low = name.to_ascii_lowercase();
    let tag = if low.contains("engine") {
        "[引擎] "
    } else if low.contains("turbo") {
        "[涡轮] "
    } else if low.contains("brake") {
        "[刹车] "
    } else if low.contains("trans") {
        "[变速箱] "
    } else if low.contains("susp") {
        "[悬挂] "
    } else if low.contains("armor") || low.contains("armour") {
        "[装甲] "
    } else if low.contains("exhaust") {
        "[排气] "
    } else if low.contains("spoiler") || low.contains("wing") {
        "[尾翼] "
    } else if low.contains("bumper") {
        "[保险杠] "
    } else if low.contains("hood") || low.contains("bonnet") {
        "[机盖] "
    } else if low.contains("wheel") || low.contains("rim") || low.contains("tire") {
        "[轮毂] "
    } else if low.contains("livery") || low.contains("paint") {
        "[涂装] "
    } else if low.contains("tint") || low.contains("window") {
        "[车窗] "
    } else if low.contains("neon") || low.contains("light") {
        "[灯光] "
    } else if low.contains("horn") {
        "[喇叭] "
    } else {
        ""
    };
    format!("{tag}{name}")
}

fn decorate_item_name(name: &str, zh: bool) -> String {
    if !zh {
        return name.to_string();
    }
    let low = name.to_ascii_lowercase();
    let tag = if low.contains("pistol") || low.contains("revolver") {
        "[手枪] "
    } else if low.contains("rifle") || low.contains("carbine") || low.contains("ak") {
        "[步枪] "
    } else if low.contains("shotgun") {
        "[霰弹] "
    } else if low.contains("smg") || low.contains("mg") {
        "[冲锋/机枪] "
    } else if low.contains("sniper") {
        "[狙击] "
    } else if low.contains("rpg") || low.contains("launcher") || low.contains("minigun") {
        "[重武器] "
    } else if low.contains("grenade") || low.contains("molotov") || low.contains("c4") || low.contains("bomb") {
        "[投掷/爆破] "
    } else if low.contains("knife") || low.contains("bat") || low.contains("melee") || low.contains("machete") {
        "[近战] "
    } else if low.contains("ammo") {
        "[弹药] "
    } else if low.contains("weapon") {
        "[武器] "
    } else if low.contains("armor") || low.contains("vest") {
        "[护甲] "
    } else if low.contains("med") || low.contains("health") || low.contains("bandage") {
        "[医疗] "
    } else if low.contains("key") || low.contains("card") {
        "[钥匙/门禁] "
    } else {
        ""
    };
    format!("{tag}{name}")
}

fn initial_is_chinese() -> bool {
    if let Ok(lang) = std::env::var(LANGUAGE) {
        return lang.to_ascii_lowercase().starts_with("zh");
    }
    if let Some(saved) = saved_language() {
        return saved.to_ascii_lowercase().starts_with("zh");
    }
    true
}

fn key_down(vk: u8) -> bool {
    // SAFETY: plain virtual-key query.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

fn our_window_focused() -> bool {
    // SAFETY: queries foreground window and its owning PID.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        pid == std::process::id()
    }
}

fn client_cursor_pos(backbuffer: (u32, u32)) -> Option<(i32, i32)> {
    // SAFETY: queries foreground client rect and screen cursor pos.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let _ = ScreenToClient(fg, &mut pt);
        let mut rc = RECT::default();
        GetClientRect(fg, &mut rc).ok()?;
        let cw = (rc.right - rc.left).max(1);
        let ch = (rc.bottom - rc.top).max(1);
        let bx = (i64::from(pt.x) * i64::from(backbuffer.0) / i64::from(cw)) as i32;
        let by = (i64::from(pt.y) * i64::from(backbuffer.1) / i64::from(ch)) as i32;
        Some((bx, by))
    }
}
