//! Native D3D12 bilingual (中文 / English) PC Americas Mod Menu & Trainer overlay.
//!
//! Toggle: `F4` (keyboard) or `R3 + D-Pad Right` (gamepad).
//! Disable completely with `DARNER_TRAINER=0`.
//!
//! Renders over the swapchain backbuffer as a frosted obsidian-glass rounded HUD
//! (`Microsoft YaHei UI` for Chinese, `Bahnschrift` for headings/UI, `Consolas`
//! for telemetry) using true per-pixel anti-aliased alpha compositing
//! (`overlay::draw_alpha`, HDR PQ + SDR safe), with automatic solid fallback.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use darner_core::i18n::{LANGUAGE, saved_language};
use darner_trainer::{
    Command, PadAction, Snapshot, Toggles, companion_presets, drain_pad_actions, hash, id, is_enabled_env,
    is_menu_open, mutate_toggles, push_command, saved_locations, set_menu_open, set_text_input_open, set_toast_level,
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

use super::font::{Canvas, Face, Rgb, bpp, layout_scale, s, shadow, text_px, ui_scale};
use super::{Host, HostList, transition};

const UPLOADS: usize = 4;
const VISIBLE_ROWS: usize = 12;
const REPEAT_DELAY: Duration = Duration::from_millis(320);
const REPEAT_RATE: Duration = Duration::from_millis(65);
const GLASS_BG_ALPHA: u8 = 228;

/// Restrained aerospace-glass color system ("自然 · 科技 · 优雅").
mod ui {
    use super::Rgb;

    pub const BG_TOP: Rgb = (13, 19, 32);
    pub const BG_BOT: Rgb = (8, 12, 21);
    pub const HEADER_TOP: Rgb = (18, 29, 48);
    pub const HEADER_BOT: Rgb = (12, 19, 33);

    pub const SURFACE: Rgb = (19, 28, 44);
    pub const RECESSED: Rgb = (10, 15, 26);

    pub const RIM_GLOW: Rgb = (112, 196, 240);
    pub const RIM_SPEC: Rgb = (224, 242, 255);
    pub const DIVIDER: Rgb = (128, 166, 214);

    pub const AURORA_L: Rgb = (56, 189, 248);
    pub const AURORA_M: Rgb = (108, 232, 248);
    pub const AURORA_R: Rgb = (78, 226, 192);

    pub const ACCENT: Rgb = (104, 224, 252);
    pub const ROW_SEL_L: Rgb = (32, 62, 92);
    pub const ROW_SEL_R: Rgb = (18, 30, 49);
    pub const ROW_HOV: Rgb = (25, 38, 59);

    pub const MINT: Rgb = (82, 236, 188);
    pub const AMBER: Rgb = (246, 202, 114);
    pub const CORAL: Rgb = (246, 122, 146);

    pub const TEXT_HI: Rgb = (244, 248, 255);
    pub const TEXT: Rgb = (210, 222, 238);
    pub const TEXT_SUB: Rgb = (146, 165, 192);
    pub const TEXT_MUTED: Rgb = (106, 124, 150);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    Root,
    Player,
    Vehicle,
    DoorsParts,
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
    ModelAdvanced,
    Wardrobe,
    Outfits,
    ClothingPicker,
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
    desc: String,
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

    // Vehicle & Doors/Parts
    ToggleSpawnInside,
    ToggleVehGod,
    WarpNearestVeh,
    WarpLastVeh,
    FixVeh,
    FlipVeh,
    EngineOn,
    EngineOff,
    StepBoostSpeed,
    BoostNow,
    VehJump,
    NextPreset,
    SpinCar,
    StepDoorPick,
    OpenPickedDoor,
    ClosePickedDoor,
    BreakPickedPart,
    OpenAllDoors,
    ShutAllDoors,
    SpawnTypedVeh,
    SpawnPresetVeh { hash: u64, name: String },

    // Mod Shop
    ModLoad,
    ModForceRefresh,
    ModMaxPerf,
    ModMaxAll,
    StepModFilter,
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
    StepItemFilter,
    StepItemQty,
    LoadLiveItems,
    GiveTypedItem,
    GivePresetItem { hash: u32, name: String },

    // Model Swap
    ToggleSpawnAsNpc,
    ToggleAlwaysSpawnNewPed,
    ToggleRemoveOldPed,
    SwapQuickChar { hash: u64, zh: &'static str, en: &'static str },
    SpawnCloneOfMe,
    SwapNearestPed,
    SwapTypedPed,
    SwapPresetPed { hash: u64, name: String },

    // Wardrobe / Naked / Outfits / Clothing Picker
    WardrobeStripMe,
    WardrobeStripNearest,
    WardrobeCopyNearest,
    WardrobeReadMe,
    WardrobeReadNearest,
    WardrobeRemovePiece { cat_hash: u32, for_nearest: bool, label: String },
    OutfitSaveCurrent,
    OutfitApply(usize),
    ClothingLoadCatalog,
    StepClothFilter,
    ClothingEquip { piece_hash: u32, label: String },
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

const MOD_FILTER_ZH: &[&str] = &["全部改装件", "性能强化", "车身外观", "轮毂轮胎", "涂装车漆", "车窗灯光", "其他项"];
const MOD_FILTER_EN: &[&str] = &["All Mods", "Performance", "Body & Aero", "Wheels", "Paint & Livery", "Glass & Lights", "Other"];

const ITEM_FILTER_ZH: &[&str] = &[
    "全部物品", "手枪", "步枪", "霰弹枪", "冲锋/机枪", "狙击枪", "重武器", "投掷/爆破", "近战武器", "弹药", "医疗/护甲", "钥匙/道具",
];
const ITEM_FILTER_EN: &[&str] = &[
    "All Items", "Pistols", "Rifles", "Shotguns", "SMG / MG", "Snipers", "Heavy", "Throwables", "Melee", "Ammo", "Med & Armor", "Keys & Gear",
];

const CLOTH_FILTER_ZH: &[&str] = &["全部服装", "上装外套", "下装裤裙", "鞋靴袜", "帽子头饰", "眼镜面具", "配饰挂件"];
const CLOTH_FILTER_EN: &[&str] = &["All Pieces", "Tops", "Bottoms", "Footwear", "Headwear", "Eyewear & Mask", "Accessories"];

const DOOR_NAMES_ZH: &[&str] = &["主驾车门", "副驾车门", "左后车门", "右后车门", "引擎盖", "后备箱", "附加部件 6", "附加部件 7"];
const DOOR_NAMES_EN: &[&str] = &["Driver Door", "Passenger Door", "Rear Left", "Rear Right", "Hood", "Trunk", "Extra Part 6", "Extra Part 7"];

const BOOST_PRESETS: &[f32] = &[30.0, 45.0, 65.0, 95.0, 130.0];

struct Layout {
    pct: u32,
    lp: u32,
    inset: u32,
    radius: f32,
    shadow_spread: f32,
    width: u32,
    height: u32,
    card_w: u32,
    card_h: u32,
    pad_x: u32,
    header_h: u32,
    telem_h: u32,
    search_h: u32,
    row_h: u32,
    desc_h: u32,
    title_px: u32,
    body_px: u32,
    small_px: u32,
    micro_px: u32,
    margin_x: u32,
    margin_y: u32,
}

impl Layout {
    fn new(pct: u32) -> Self {
        let lp = layout_scale(pct);
        let inset = s(10, lp).max(6);
        let pad_x = s(16, lp);
        let header_h = s(58, lp);
        let telem_h = s(34, lp);
        let search_h = s(34, lp);
        let row_h = s(31, lp);
        let list_pad = s(8, lp);
        let desc_h = s(28, lp);
        let footer_h = s(54, lp);
        let card_w = s(548, lp);
        let card_h = header_h + telem_h + search_h + list_pad + row_h * VISIBLE_ROWS as u32 + desc_h + footer_h;
        Self {
            pct,
            lp,
            inset,
            radius: s(14, lp) as f32,
            shadow_spread: s(10, lp).max(6) as f32,
            width: card_w + inset * 2,
            height: card_h + inset * 2,
            card_w,
            card_h,
            pad_x,
            header_h,
            telem_h,
            search_h,
            row_h,
            desc_h,
            title_px: text_px(18, pct),
            body_px: text_px(14, pct),
            small_px: text_px(12, pct),
            micro_px: text_px(11, pct),
            margin_x: s(20, lp),
            margin_y: s(20, lp),
        }
    }

    fn card_x0(&self) -> u32 {
        self.inset
    }

    fn card_y0(&self) -> u32 {
        self.inset
    }

    fn card_x1(&self) -> u32 {
        self.inset + self.card_w
    }

    fn card_y1(&self) -> u32 {
        self.inset + self.card_h
    }

    fn telem_top(&self) -> u32 {
        self.card_y0() + self.header_h
    }

    fn search_top(&self) -> u32 {
        self.telem_top() + self.telem_h
    }

    fn rows_top(&self) -> u32 {
        self.search_top() + self.search_h + s(5, self.lp)
    }

    fn desc_top(&self) -> u32 {
        self.rows_top() + self.row_h * VISIBLE_ROWS as u32 + s(3, self.lp)
    }

    fn footer_top(&self) -> u32 {
        self.desc_top() + self.desc_h
    }

    /// Clickable hit-box `(x0, y0, x1, y1)` for the top-right language toggle pill.
    fn lang_pill_rect(&self) -> (u32, u32, u32, u32) {
        let w = s(56, self.lp);
        let h = s(22, self.lp);
        let x1 = self.card_x1() - self.pad_x;
        let x0 = x1.saturating_sub(w);
        let y0 = self.card_y0() + s(13, self.lp);
        (x0, y0, x1, y0 + h)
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

    fn write(&mut self, canvas: &Canvas, layout: &Layout) {
        if canvas.width != self.width || canvas.height > self.height {
            return;
        }
        let picture = if self.blend {
            canvas.pack_glass_rgba(self.pitch as usize, layout.inset as f32, layout.radius, GLASS_BG_ALPHA, layout.shadow_spread)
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
    door_pick: i32,
    item_qty: u32,
    mod_filter: usize,
    item_filter: usize,
    cloth_filter: usize,
    hover_vis: Option<usize>,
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
            door_pick: 0,
            item_qty: 1,
            mod_filter: 0,
            item_filter: 0,
            cloth_filter: 0,
            hover_vis: None,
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
        if self.auto_open_pending {
            let snap = snapshot();
            if snap.in_world && snap.tick_count >= 12 {
                self.auto_open_pending = false;
                set_menu_open(true);
                self.dirty = true;
            }
        }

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
        self.hover_vis = None;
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
        let Some((mx, my)) = client_cursor_pos(self.backbuffer) else {
            return;
        };
        let layout = Layout::new(ui_scale(self.backbuffer.1));
        let x0 = layout.margin_x as i32;
        let y0 = layout.margin_y as i32;

        // Track hover highlight inside the menu row list.
        let mut next_hover = None;
        if mx >= x0 + layout.card_x0() as i32
            && mx < x0 + layout.card_x1() as i32
            && my >= y0 + layout.rows_top() as i32
            && my < y0 + (layout.rows_top() + layout.row_h * VISIBLE_ROWS as u32) as i32
        {
            next_hover = Some(((my - y0 - layout.rows_top() as i32) as u32 / layout.row_h) as usize);
        }
        if next_hover != self.hover_vis {
            self.hover_vis = next_hover;
            self.dirty = true;
        }

        if !l_edge {
            return;
        }
        if mx < x0 || mx >= x0 + layout.width as i32 || my < y0 || my >= y0 + layout.height as i32 {
            return;
        }
        let rel_x = (mx - x0) as u32;
        let rel_y = (my - y0) as u32;

        // Top-right clickable language capsule (`中文` / `EN`).
        let (lx0, ly0, lx1, ly1) = layout.lang_pill_rect();
        if rel_x >= lx0 && rel_x <= lx1 && rel_y >= ly0 && rel_y <= ly1 {
            self.zh = !self.zh;
            self.dirty = true;
            return;
        }

        // Clickable search capsule.
        let search_top = layout.search_top();
        if rel_y >= search_top && rel_y < search_top + layout.search_h {
            self.toggle_search();
            return;
        }

        // Clickable menu rows.
        let rows_top = layout.rows_top();
        if rel_y >= rows_top && rel_y < rows_top + layout.row_h * VISIBLE_ROWS as u32 {
            let vis_idx = ((rel_y - rows_top) / layout.row_h) as usize;
            let idx = self.cur().scroll + vis_idx;
            let rows = self.build_rows(&toggles(), &snapshot());
            if idx < rows.len() {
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
            self.hover_vis = None;
            self.dirty = true;
        } else {
            set_menu_open(false);
            self.dirty = true;
        }
    }

    fn push_page(&mut self, page: Page) {
        self.searching = false;
        self.hover_vis = None;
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
            RowId::StepBoostSpeed => {
                mutate_toggles(|tg| {
                    let cur = BOOST_PRESETS
                        .iter()
                        .position(|&v| (v - tg.boost_speed).abs() < 1.0)
                        .unwrap_or(2) as i32;
                    let next = (cur + dir).rem_euclid(BOOST_PRESETS.len() as i32) as usize;
                    tg.boost_speed = BOOST_PRESETS[next];
                });
            }
            RowId::StepDoorPick => {
                self.door_pick = (self.door_pick + dir).rem_euclid(DOOR_NAMES_ZH.len() as i32);
            }
            RowId::StepModFilter => {
                let len = MOD_FILTER_ZH.len() as i32;
                self.mod_filter = (self.mod_filter as i32 + dir).rem_euclid(len) as usize;
            }
            RowId::StepItemFilter => {
                let len = ITEM_FILTER_ZH.len() as i32;
                self.item_filter = (self.item_filter as i32 + dir).rem_euclid(len) as usize;
            }
            RowId::StepClothFilter => {
                let len = CLOTH_FILTER_ZH.len() as i32;
                self.cloth_filter = (self.cloth_filter as i32 + dir).rem_euclid(len) as usize;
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
            RowId::StepExplosionType => {
                mutate_toggles(|tg| tg.explosion_type = (tg.explosion_type + dir).rem_euclid(71));
            }
            RowId::StepItemQty => {
                const QTYS: &[u32] = &[1, 5, 10, 50];
                let idx = QTYS.iter().position(|&v| v == self.item_qty).unwrap_or(0) as i32;
                let next = (idx + dir).rem_euclid(QTYS.len() as i32) as usize;
                self.item_qty = QTYS[next];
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
                } else if p == Page::WeaponsItems && snap.live_items.is_empty() {
                    push_command(Command::LoadLiveItems);
                } else if p == Page::ClothingPicker && snap.clothing_catalog.is_empty() {
                    push_command(Command::LoadClothingCatalog);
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

            // Vehicle & Doors/Parts
            RowId::ToggleSpawnInside => mutate_toggles(|tg| tg.spawn_inside_veh = !tg.spawn_inside_veh),
            RowId::ToggleVehGod => mutate_toggles(|tg| tg.veh_god_mode = !tg.veh_god_mode),
            RowId::WarpNearestVeh => push_command(Command::WarpNearestVehicle),
            RowId::WarpLastVeh => push_command(Command::WarpLastVehicle),
            RowId::FixVeh => push_command(Command::FixVehicle),
            RowId::FlipVeh => push_command(Command::FlipVehicle),
            RowId::EngineOn => push_command(Command::SetEngineOn(true)),
            RowId::EngineOff => push_command(Command::SetEngineOn(false)),
            RowId::StepBoostSpeed => self.step_selected(1),
            RowId::BoostNow => push_command(Command::SpeedBoost(t.boost_speed)),
            RowId::VehJump => push_command(Command::VehicleJump(14.0)),
            RowId::NextPreset => push_command(Command::NextVehiclePreset),
            RowId::SpinCar => push_command(Command::SpinVehicle),
            RowId::StepDoorPick => self.step_selected(1),
            RowId::OpenPickedDoor => push_command(Command::OpenVehicleDoor(self.door_pick)),
            RowId::ClosePickedDoor => push_command(Command::CloseVehicleDoor(self.door_pick)),
            RowId::BreakPickedPart => push_command(Command::BreakVehiclePart(self.door_pick)),
            RowId::OpenAllDoors => push_command(Command::OpenAllDoors),
            RowId::ShutAllDoors => push_command(Command::ShutAllDoors),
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
            RowId::ModForceRefresh => push_command(Command::ForceRefreshVehicle),
            RowId::ModMaxPerf => push_command(Command::MaxUpgradePerformance),
            RowId::ModMaxAll => push_command(Command::MaxUpgradeAll),
            RowId::StepModFilter => self.step_selected(1),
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
            RowId::StepItemFilter => self.step_selected(1),
            RowId::StepItemQty => self.step_selected(1),
            RowId::LoadLiveItems => push_command(Command::LoadLiveItems),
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
            RowId::ToggleAlwaysSpawnNewPed => mutate_toggles(|tg| tg.always_spawn_new_ped = !tg.always_spawn_new_ped),
            RowId::ToggleRemoveOldPed => mutate_toggles(|tg| tg.remove_old_ped = !tg.remove_old_ped),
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

            // Wardrobe / Outfits / Clothing Picker
            RowId::WardrobeStripMe => push_command(Command::StripMe),
            RowId::WardrobeStripNearest => push_command(Command::StripNearestPed),
            RowId::WardrobeCopyNearest => push_command(Command::CopyNearestOutfit),
            RowId::WardrobeReadMe => push_command(Command::ReadMyPieces),
            RowId::WardrobeReadNearest => push_command(Command::ReadNearestPieces),
            RowId::WardrobeRemovePiece { cat_hash, for_nearest, label } => {
                push_command(Command::RemoveWardrobeCategory { cat_hash, for_nearest, label });
            }
            RowId::OutfitSaveCurrent => push_command(Command::SaveCurrentOutfit),
            RowId::OutfitApply(idx) => push_command(Command::ApplySavedOutfit(idx)),
            RowId::ClothingLoadCatalog => push_command(Command::LoadClothingCatalog),
            RowId::StepClothFilter => self.step_selected(1),
            RowId::ClothingEquip { piece_hash, label } => push_command(Command::EquipClothingPiece { piece_hash, label }),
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
                set_toast_level(0, "已重新加载本地保存坐标", "Reloaded saved locations");
            }
        }
        self.dirty = true;
    }

    fn page_label(&self, page: &Page) -> String {
        match page {
            Page::Root => self.tr("主菜单", "Home").to_string(),
            Page::Player => self.tr("玩家选项", "Player").to_string(),
            Page::Vehicle => self.tr("载具控制", "Vehicle").to_string(),
            Page::DoorsParts => self.tr("车门与部件", "Doors & Parts").to_string(),
            Page::SpawnVehicle => self.tr("刷出载具", "Spawn Vehicle").to_string(),
            Page::ModShop => self.tr("载具改装店", "Mod Shop").to_string(),
            Page::Teleport => self.tr("位置传送", "Teleport").to_string(),
            Page::LocationCats => self.tr("分类地标", "Categories").to_string(),
            Page::LocationCat(c) => translate_loc_cat(c, self.zh),
            Page::LocationSearchAll => self.tr("搜索全部地标", "All Locations").to_string(),
            Page::SavedLocations => self.tr("已保存位置", "Saved Spots").to_string(),
            Page::World => self.tr("世界与天气", "World").to_string(),
            Page::Weathers => self.tr("天气列表", "Weathers").to_string(),
            Page::WeaponsItems => self.tr("武器与物品", "Weapons & Items").to_string(),
            Page::ModelSwap => self.tr("角色模型替换", "Model Swap").to_string(),
            Page::ModelAdvanced => self.tr("高级切换选项", "Advanced").to_string(),
            Page::Wardrobe => self.tr("衣柜与穿搭", "Wardrobe").to_string(),
            Page::Outfits => self.tr("穿搭套装管理", "Outfits").to_string(),
            Page::ClothingPicker => self.tr("单件服装搭配", "Clothing Picker").to_string(),
            Page::Money => self.tr("金钱管理", "Money").to_string(),
            Page::Fun => self.tr("趣味娱乐", "Fun & Chaos").to_string(),
            Page::Credits => self.tr("设置与致谢", "Settings").to_string(),
        }
    }

    fn page_title(&self) -> String {
        if self.cur().page == Page::Root {
            self.tr("GTA VI 全功能修改器", "AMERICAS PC SUITE").to_string()
        } else {
            self.page_label(&self.cur().page)
        }
    }

    fn breadcrumb_line(&self) -> String {
        if self.stack.len() <= 1 {
            return self
                .tr("VIctory-RTX v4.2.2  ·  按 F4 / 右摇杆+右 呼出隐藏", "VIctory-RTX v4.2.2  ·  F4 / R3+Right Toggle")
                .to_string();
        }
        self.stack
            .iter()
            .map(|f| self.page_label(&f.page))
            .collect::<Vec<_>>()
            .join("  ›  ")
    }

    fn build_rows(&self, t: &Toggles, snap: &Snapshot) -> Vec<Row> {
        let q = self.cur().search.trim().to_ascii_lowercase();
        let presets = companion_presets();
        let row = |id: RowId, zh: &str, en: &str, desc_zh: &str, desc_en: &str, kind: RowKind| Row {
            id,
            label: self.tr(zh, en).to_string(),
            desc: self.tr(desc_zh, desc_en).to_string(),
            kind,
        };

        let mut list = match &self.cur().page {
            Page::Root => vec![
                row(RowId::OpenPage(Page::Player), "玩家选项", "Player", "无敌、自由飞行、超级跳跃、奔跑倍率、通缉星级与隐身", "God mode, no-clip fly, super jump, sprint boost, wanted & invisibility", RowKind::Submenu),
                row(RowId::OpenPage(Page::Wardrobe), "衣柜与穿搭", "Wardrobe & Naked", "脱衣与单件脱除、复制路人穿搭、保存/恢复套装与服装库搭配", "Strip, remove pieces, copy ped outfit, save/apply outfits & clothing DB", RowKind::Submenu),
                row(RowId::OpenPage(Page::WeaponsItems), "武器与物品", "Weapons & Items", "按分类筛选或实时同步游戏物品目录，自定义数量一键发放", "Filter by category or sync live game catalogue and grant items", RowKind::Submenu),
                row(RowId::OpenPage(Page::Vehicle), "载具控制", "Vehicle", "刷车、瞬移进车、开关引擎、车门与部件控制、无敌与氮气推进", "Spawn, warp, engine on/off, doors & parts, god mode & nitro boost", RowKind::Submenu),
                row(RowId::OpenPage(Page::ModShop), "载具改装店", "Mod Shop", "读取当前座驾全套改装件、按分类筛选、性能/全套一键拉满", "Inspect vehicle recipes, filter categories, force refresh & max upgrade", RowKind::Submenu),
                row(RowId::OpenPage(Page::Teleport), "位置传送", "Teleport", "按分类或全局检索地标传送、前方/高空短距传送与本地收藏夹", "Categorized & searchable landmarks, directional hop & saved spots", RowKind::Submenu),
                row(RowId::OpenPage(Page::World), "世界与天气", "World", "时间小时调节与锁时、引擎实时天气切换、流速与人群/车流密度", "Clock hour, freeze time, live weather list, timescale & traffic density", RowKind::Submenu),
                row(RowId::OpenPage(Page::ModelSwap), "角色模型替换", "Model Swap", "快速切换露西亚/杰森/曼迪、克隆分身、接管路人与全模型库", "Quick swap Lucia/Jason/Mandy, clone, take over ped & full model list", RowKind::Submenu),
                row(RowId::OpenPage(Page::Money), "金钱管理", "Money", "直写背包余额，支持装满 $20,000 钱包或突破上限写入百万现金", "Direct inventory cash write — fill wallet cap or write millions", RowKind::Submenu),
                row(RowId::OpenPage(Page::Fun), "趣味娱乐", "Fun & Chaos", "71 种真实爆炸、流星火雨、黑洞牵引、行人加农炮与区域清空", "71 explosion types, meteor shower, black hole, ped cannon & area clear", RowKind::Submenu),
                row(RowId::OpenPage(Page::Credits), "设置与致谢", "Settings & Credits", "中英双语即时切换、重载收藏坐标与原生引擎实时状态统计", "Toggle language, reload saved spots & inspect engine telemetry", RowKind::Submenu),
            ],
            Page::Player => vec![
                row(RowId::ToggleGod, "无敌模式", "God Mode", "免疫所有伤害并每帧锁定满血满甲", "Negate all damage and lock health/armor at max", RowKind::Toggle(t.god_mode)),
                row(RowId::ToggleAutoRevive, "倒地自动复活", "Auto-Revive", "濒死或失血时自动回满状态防止黑屏读档", "Automatically recover before lethal state triggers", RowKind::Toggle(t.auto_revive)),
                row(RowId::HealRepair, "一键回血并修车", "Heal + Repair Car", "瞬间回满生命与体力，若在车内同时完美修复座驾", "Restore full health/stamina and repair current vehicle", RowKind::Action),
                row(RowId::RefillStamina, "一键回满体力", "Refill Stamina", "立刻将角色体力条恢复至 100%", "Refill player stamina to 100% immediately", RowKind::Action),
                row(RowId::ToggleNoClip, "自由飞行 (WASD/摇杆 + 空格/Ctrl)", "No-Clip Fly", "穿墙自由飞行；按 Shift 或 RT 冲刺加速，空格上升 Ctrl 下降", "Fly freely through geometry; Shift/RT sprint, Space up, Ctrl down", RowKind::Toggle(t.no_clip)),
                row(
                    RowId::StepNoClipSpeed,
                    "飞行速度",
                    "No-Clip Speed",
                    "左右键调节自由飞行基础巡航速度（5 - 150 米/秒）",
                    "Adjust base no-clip flight speed (5 - 150 m/s)",
                    RowKind::Stepper(if self.zh { format!("{:.0} 米/秒", t.no_clip_speed) } else { format!("{:.0} m/s", t.no_clip_speed) }),
                ),
                row(RowId::ToggleSuperJump, "超级跳跃 (空格 / 手柄X)", "Super Jump", "起跳时施加高空冲量，轻松跃上屋顶", "Apply high vertical impulse when jumping", RowKind::Toggle(t.super_jump)),
                row(RowId::ToggleInfStamina, "无限体力", "Infinite Stamina", "持续奔跑、游泳与攀爬永不消耗体力", "Never lose stamina while sprinting or swimming", RowKind::Toggle(t.inf_stamina)),
                row(
                    RowId::StepSprintMult,
                    "奔跑速度倍率",
                    "Super Run",
                    "左右键调整陆地奔跑速度倍率（1.0x - 1.5x）",
                    "Adjust on-foot sprint multiplier (1.0x - 1.5x)",
                    RowKind::Stepper(if self.zh { format!("{:.1} 倍", t.sprint_mult) } else { format!("{:.1}x", t.sprint_mult) }),
                ),
                row(RowId::ToggleNeverWanted, "永不通缉", "Never Wanted", "锁定通缉星级为 0，彻底屏蔽警方追捕", "Lock wanted rating at 0 stars continuously", RowKind::Toggle(t.never_wanted)),
                row(RowId::PoliceOff, "立即消除通缉", "Police Off (0 Stars)", "单次清除当前所有通缉星级并遣散追警", "Clear active wanted rating immediately", RowKind::Action),
                row(
                    RowId::StepWanted,
                    "设置通缉星级",
                    "Set Wanted Level",
                    "左右选择 0-5 星后按回车立即生效",
                    "Pick 0-5 stars with Left/Right, press Enter to apply",
                    RowKind::Stepper(if self.zh { format!("{} 星", self.wanted_pick) } else { format!("{} ★", self.wanted_pick) }),
                ),
                row(RowId::WantedUp, "通缉等级 +1 星", "Wanted +1 Star", "在当前星级基础上追加 1 星警力", "Raise current wanted rating by one star", RowKind::Action),
                row(RowId::ToggleInvisible, "角色隐身", "Invisibility", "隐藏玩家实体渲染，关闭后立刻恢复可见", "Toggle player entity visibility cleanly", RowKind::Toggle(t.invisible)),
                row(RowId::ClearTasks, "清除动作 / 解除卡死", "Clear Ped Tasks", "强制打断卡住的动画或受击状态", "Cancel stuck animations or ragdoll tasks immediately", RowKind::Action),
            ],
            Page::Vehicle => vec![
                row(
                    RowId::OpenPage(Page::SpawnVehicle),
                    &format!("刷出载具 ({} 种)", presets.vehicles.len()),
                    &format!("Spawn Vehicle ({})", presets.vehicles.len()),
                    "从预设库或直接输入载具名/哈希在前方刷出载具",
                    "Spawn from preset list or typed model name / hash",
                    RowKind::Submenu,
                ),
                row(
                    RowId::OpenPage(Page::DoorsParts),
                    "车门与部件控制",
                    "Doors & Parts",
                    "单独开关主驾/副驾/后门/引擎盖/后备箱、全开全关与拆卸部件",
                    "Open/close individual doors, hood, trunk, all doors or detach parts",
                    RowKind::Submenu,
                ),
                row(RowId::ToggleSpawnInside, "刷出后自动上车", "Spawn Inside Vehicle", "刷出新载具后自动瞬移进入驾驶位", "Automatically seat player inside newly spawned vehicle", RowKind::Toggle(t.spawn_inside_veh)),
                row(RowId::ToggleVehGod, "载具无敌", "Vehicle God Mode", "座驾防爆防损且每帧自动保持巅峰状态", "Keep current vehicle impervious to collisions and fire", RowKind::Toggle(t.veh_god_mode)),
                row(RowId::WarpNearestVeh, "瞬移进最近载具", "Warp Into Nearest Car", "直接坐入 50 米内距离最近的一辆载具驾驶位", "Seat directly into the closest vehicle within 50 m", RowKind::Action),
                row(RowId::WarpLastVeh, "瞬移回上一辆载具", "Warp Into Last Car", "瞬间返回你刚才驾驶过的上一辆座驾", "Warp straight back into your previous vehicle", RowKind::Action),
                row(RowId::FixVeh, "瞬间修复载具", "Repair Vehicle", "完整修复车体凹陷、玻璃、轮胎与引擎耐久", "Restore bodywork, glass, tires and engine health", RowKind::Action),
                row(RowId::FlipVeh, "翻正载具", "Flip Upright", "翻车时一键扶正车身并放平落地", "Right an overturned vehicle back onto its wheels", RowKind::Action),
                row(RowId::EngineOn, "启动引擎", "Engine On", "立即点火启动当前载具发动机并保持运转", "Ignite and keep current vehicle engine running", RowKind::Action),
                row(RowId::EngineOff, "关闭引擎", "Engine Off", "立刻熄火切断当前载具动力输出", "Cut ignition and turn off current vehicle engine", RowKind::Action),
                row(
                    RowId::StepBoostSpeed,
                    "氮气推进档位",
                    "Boost Speed Preset",
                    "左右切换推进速度档位（30 / 45 / 65 / 95 / 130 米/秒）",
                    "Choose forward boost velocity preset (30 - 130 m/s)",
                    RowKind::Stepper(if self.zh { format!("{:.0} 米/秒", t.boost_speed) } else { format!("{:.0} m/s", t.boost_speed) }),
                ),
                row(RowId::BoostNow, "立即向前氮气推进", "Activate Speed Boost", "按当前选定档位沿车头方向瞬间弹射加速", "Launch vehicle forward at selected boost speed", RowKind::Action),
                row(RowId::VehJump, "载具跳跃", "Vehicle Jump", "给车身施加垂直起跳冲量，轻松飞跃路障", "Launch vehicle vertically over obstacles", RowKind::Action),
                row(RowId::NextPreset, "切换下一个预设涂装", "Next Preset Look", "循环应用载具官方多套预置改装与涂装外观", "Cycle built-in vehicle look & livery presets", RowKind::Action),
                row(RowId::SpinCar, "旋转飞车", "Spin Car", "让当前载具原地高速旋转起舞", "Apply rapid yaw spin impulse to current vehicle", RowKind::Action),
            ],
            Page::DoorsParts => {
                let d_idx = (self.door_pick as usize).min(DOOR_NAMES_ZH.len() - 1);
                let door_badge = if self.zh {
                    format!("#{} {}", d_idx, DOOR_NAMES_ZH[d_idx])
                } else {
                    format!("#{} {}", d_idx, DOOR_NAMES_EN[d_idx])
                };
                vec![
                    row(RowId::StepDoorPick, "选择目标车门 / 部件", "Target Door / Part", "左右键选择要操作的车门、引擎盖、后备箱或部件编号", "Pick specific door, hood, trunk or extra part index (0-7)", RowKind::Stepper(door_badge)),
                    row(RowId::OpenPickedDoor, "打开选中车门", "Open Selected Door", "通过引擎车门组件将选中车门平滑打开至最大角度", "Swing selected door open via vehicle door component", RowKind::Action),
                    row(RowId::ClosePickedDoor, "关闭选中车门", "Close Selected Door", "立即合上当前选中的车门、引擎盖或后备箱", "Shut selected door, hood or trunk immediately", RowKind::Action),
                    row(RowId::BreakPickedPart, "拆掉选中部件", "Break Selected Part", "将选中的车门或覆盖件直接拆卸脱落", "Detach the currently selected door or panel", RowKind::Action),
                    row(RowId::OpenAllDoors, "打开全部车门", "Open All Doors", "一键同时展开当前载具的所有车门、机盖与尾门", "Open every door, hood and trunk simultaneously", RowKind::Action),
                    row(RowId::ShutAllDoors, "关闭全部车门", "Shut All Doors", "一键合拢当前载具的全部车门与覆盖件", "Close all doors, hood and trunk cleanly", RowKind::Action),
                ]
            }
            Page::SpawnVehicle => {
                let mut v = vec![row(
                    RowId::SpawnTypedVeh,
                    "按载具名称或 0x哈希 刷出",
                    "Spawn by Name / 0xHash",
                    "按 / 输入英文模型名或 0x 哈希后按回车刷出",
                    "Press / to type a model name or 0xHash, then Enter",
                    RowKind::Action,
                )];
                for entry in &presets.vehicles {
                    if q.is_empty() || entry.name.to_ascii_lowercase().contains(&q) {
                        v.push(Row {
                            id: RowId::SpawnPresetVeh { hash: entry.hash, name: entry.name.clone() },
                            label: entry.name.clone(),
                            desc: self.tr("按回车在前方刷出该载具", "Press Enter to spawn this vehicle ahead").to_string(),
                            kind: RowKind::Action,
                        });
                    }
                }
                v
            }
            Page::ModShop => {
                let filter_lbl = if self.zh { MOD_FILTER_ZH[self.mod_filter] } else { MOD_FILTER_EN[self.mod_filter] };
                let mut v = vec![
                    row(RowId::ModLoad, "重新读取当前载具改装件", "Load Current Car Mods", "扫描当前座驾支持的所有引擎改装配方并刷新列表", "Scan available look recipes for current vehicle", RowKind::Action),
                    row(RowId::ModForceRefresh, "强制刷新载具外观", "Force Refresh Vehicle", "触发载具外观组件重建，确保已装配件立刻渲染生效", "Rebuild look component so fitted mods render immediately", RowKind::Action),
                    row(RowId::ModMaxPerf, "一键性能拉满", "Max Upgrade (Performance)", "分帧安全安装最高级引擎、涡轮、刹车、变速箱、悬挂与装甲", "Paced sequential install of top engine/turbo/brakes/trans/susp/armor", RowKind::Action),
                    row(RowId::ModMaxAll, "一键全套拉满", "Max Upgrade (All)", "分帧安全装齐所有分类的最高级改装件并自动刷新外观", "Paced install of top recipe in every category + auto refresh", RowKind::Action),
                    row(RowId::FixVeh, "修复座驾外观", "Repair Vehicle", "改装前后一键修复划痕与车损", "Quickly repair body damage inside Mod Shop", RowKind::Action),
                    row(RowId::NextPreset, "切换下一个预设涂装", "Next Preset Look", "快速预览载具内置预设外观组合", "Cycle built-in vehicle look presets", RowKind::Action),
                    row(RowId::StepModFilter, "改装分类筛选", "Category Filter", "左右切换只看性能件、外观车身、轮毂、涂装或灯光", "Filter recipes by performance, body, wheels, paint or lights", RowKind::Stepper(filter_lbl.to_string())),
                ];
                if let Some((done, total)) = snap.mod_upgrade_progress {
                    v.push(Row {
                        id: RowId::StaticInfo,
                        label: if self.zh { format!("正在分帧安全安装改装件...") } else { "Installing upgrades safely...".to_string() },
                        desc: self.tr("每 8 帧安装 1 项并在完成后自动强制刷新外观", "Installs 1 recipe every 8 ticks and auto-refreshes").to_string(),
                        kind: RowKind::Info(format!("{done} / {total}")),
                    });
                } else {
                    let status = if self.zh { &snap.mod_status_zh } else { &snap.mod_status_en };
                    if !status.is_empty() {
                        v.push(Row {
                            id: RowId::StaticInfo,
                            label: status.clone(),
                            desc: self.tr("选中下方任意改装件按回车即可安装或卸载", "Press Enter on any recipe below to install or remove").to_string(),
                            kind: RowKind::Info(if self.zh { format!("{} 项", snap.mod_options.len()) } else { format!("{} items", snap.mod_options.len()) }),
                        });
                    }
                }
                for opt in &snap.mod_options {
                    if !matches_mod_filter(&opt.name, self.mod_filter) {
                        continue;
                    }
                    let disp = decorate_mod_name(&opt.name, self.zh);
                    if q.is_empty() || opt.name.to_ascii_lowercase().contains(&q) || disp.to_ascii_lowercase().contains(&q) {
                        v.push(Row {
                            id: RowId::ModToggleRecipe { hash: opt.hash, fitted: opt.fitted },
                            label: disp,
                            desc: if opt.fitted {
                                self.tr("当前已安装 — 按回车卸载此改装件", "Currently fitted — Enter to remove").to_string()
                            } else {
                                self.tr("按回车安装此改装件并自动刷新车身", "Press Enter to install this mod recipe").to_string()
                            },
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
                    &format!("Categorized Locations ({} / {})", presets.location_categories.len(), presets.locations.len()),
                    "按建筑与功能分类浏览全地图室内外地标",
                    "Browse map landmarks organized by venue category",
                    RowKind::Submenu,
                ),
                row(RowId::OpenPage(Page::LocationSearchAll), "全局搜索全部地标", "Search All Locations", "按 / 输入关键词跨全部分类即时检索地标", "Press / to filter across every landmark at once", RowKind::Submenu),
                row(RowId::TpForward(5.0), "向前传送 5 米", "Teleport Forward 5 m", "沿面朝方向短距穿墙前进 5 米", "Blink 5 meters forward through doors or walls", RowKind::Action),
                row(RowId::TpForward(25.0), "向前传送 25 米", "Teleport Forward 25 m", "沿面朝方向快速跨越 25 米", "Blink 25 meters forward along current heading", RowKind::Action),
                row(RowId::TpUp(50.0), "向上传送 50 米", "Teleport Up 50 m", "垂直跃升至 50 米高空", "Teleport 50 meters straight up", RowKind::Action),
                row(RowId::TpNearestPed, "传送至最近行人旁", "Teleport to Nearest Ped", "瞬间闪现到附近最近一名 NPC 身边", "Warp next to the closest nearby ped", RowKind::Action),
                row(RowId::TpSaveCurrent, "保存当前坐标到本地收藏", "Save Current Location", "将脚下精准坐标写入本地收藏文件", "Append current XYZ coordinates to saved locations file", RowKind::Action),
                row(
                    RowId::OpenPage(Page::SavedLocations),
                    &format!("已保存位置 ({} 处)", saved_locations().len()),
                    &format!("Saved Locations ({})", saved_locations().len()),
                    "随时回传到你收藏过的任意自定义坐标点",
                    "Teleport back to any spot you saved locally",
                    RowKind::Submenu,
                ),
            ],
            Page::LocationCats => {
                let mut v = Vec::new();
                for cat in &presets.location_categories {
                    let disp = translate_loc_cat(cat, self.zh);
                    if q.is_empty() || cat.to_ascii_lowercase().contains(&q) || disp.to_ascii_lowercase().contains(&q) {
                        let cnt = presets.locations.iter().filter(|l| &l.category == cat).count();
                        v.push(Row {
                            id: RowId::OpenLocCat(cat.clone()),
                            label: if self.zh { format!("{disp} ({cnt} 处)") } else { format!("{disp} ({cnt})") },
                            desc: self.tr("按回车查看此分类下的全部传送坐标", "Enter to browse teleport spots in this category").to_string(),
                            kind: RowKind::Submenu,
                        });
                    }
                }
                if v.is_empty() {
                    v.push(row(
                        RowId::StaticInfo,
                        "未检测到预设文件 (%LOCALAPPDATA%\\darner\\)",
                        "Place americas_presets.json in %LOCALAPPDATA%\\darner\\",
                        "放入伴生预设文件后自动加载完整地标与载具库",
                        "Drop companion preset JSON to populate landmarks",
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
                    desc: if self.zh { format!("按回车传送至 ({:.1}, {:.1}, {:.1})", l.x, l.y, l.z) } else { format!("Teleport to ({:.1}, {:.1}, {:.1})", l.x, l.y, l.z) },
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
                    desc: if self.zh { format!("坐标 ({:.0}, {:.0}, {:.0}) — 按回车直达", l.x, l.y, l.z) } else { format!("Coords ({:.0}, {:.0}, {:.0}) — Enter to teleport", l.x, l.y, l.z) },
                    kind: RowKind::Info(translate_loc_cat(&l.category, self.zh)),
                })
                .collect(),
            Page::SavedLocations => {
                let saved = saved_locations();
                if saved.is_empty() {
                    vec![row(RowId::TpSaveCurrent, "暂无保存点 — 按回车保存当前位置", "None yet — Enter to save current spot", "记录当前坐标到 %LOCALAPPDATA%\\darner\\saved_locations.json", "Saves current coordinates to local JSON", RowKind::Action)]
                } else {
                    saved
                        .into_iter()
                        .map(|l| Row {
                            id: RowId::TpTo { x: l.x, y: l.y, z: l.z, label: l.name.clone() },
                            label: l.name,
                            desc: if self.zh { format!("按回车传送至 ({:.1}, {:.1}, {:.1})", l.x, l.y, l.z) } else { format!("Teleport to ({:.1}, {:.1}, {:.1})", l.x, l.y, l.z) },
                            kind: RowKind::Info(format!("{:.0},{:.0}", l.x, l.y)),
                        })
                        .collect()
                }
            }
            Page::World => vec![
                row(RowId::StepClockHour, "设置游戏时间", "Set Clock Hour", "左右键即时调整当前世界时间（00:00 - 23:00）", "Step world clock hour immediately (00:00 - 23:00)", RowKind::Stepper(format!("{:02}:00", self.clock_hour))),
                row(RowId::ToggleFreezeTime, "锁定当前时间", "Freeze Time", "固定太阳与天空光照在当前小时不再流逝", "Freeze time of day at the selected hour", RowKind::Toggle(t.freeze_time)),
                row(RowId::OpenPage(Page::Weathers), &format!("天气列表 ({} 种)", snap.weathers.len()), &format!("Weather List ({})", snap.weathers.len()), "浏览引擎实时天气表并切换任意晴雨雷暴天气", "Browse live engine weather table and switch instantly", RowKind::Submenu),
                row(RowId::NextWeather, "切换下一种天气", "Next Weather", "顺序循环切换至引擎列表中的下一种天气", "Cycle forward to the next live weather preset", RowKind::Action),
                row(RowId::StepTimeScale, "世界时间流速", "Time Scale", "调节全局慢动作或快进倍率（0.1x - 2.0x）", "Scale world simulation speed (0.1x - 2.0x)", RowKind::Stepper(if self.zh { format!("{:.1} 倍", t.time_scale) } else { format!("{:.1}x", t.time_scale) })),
                row(RowId::StepPedDensity, "行人密度", "Ped Density", "调节街头行人刷新密度（0.00x 空城 - 2.00x 繁华）", "Scale street pedestrian density (0.00x - 2.00x)", RowKind::Stepper(if self.zh { format!("{:.2} 倍", t.ped_density) } else { format!("{:.2}x", t.ped_density) })),
                row(RowId::StepVehDensity, "载具密度", "Vehicle Density", "调节道路车流刷新密度（0.00x 清路 - 2.00x 车海）", "Scale road traffic vehicle density (0.00x - 2.00x)", RowKind::Stepper(if self.zh { format!("{:.2} 倍", t.veh_density) } else { format!("{:.2}x", t.veh_density) })),
            ],
            Page::Weathers => {
                let mut v = vec![row(RowId::RefreshWeathers, "刷新引擎天气表", "Refresh Live Weather Table", "从运行中的引擎动态读取完整天气列表", "Read live weather definitions from engine memory", RowKind::Action)];
                for w in &snap.weathers {
                    let disp = translate_weather_name(&w.name, self.zh);
                    if q.is_empty() || w.name.to_ascii_lowercase().contains(&q) || disp.to_ascii_lowercase().contains(&q) {
                        v.push(Row {
                            id: RowId::SetWeather { hash: w.hash, name: disp.clone() },
                            label: disp,
                            desc: self.tr("按回车立即切换至此天气并保留持久生效", "Press Enter to force this weather persistently").to_string(),
                            kind: RowKind::Info(format!("0x{:08X}", w.hash)),
                        });
                    }
                }
                v
            }
            Page::WeaponsItems => {
                let f_lbl = if self.zh { ITEM_FILTER_ZH[self.item_filter] } else { ITEM_FILTER_EN[self.item_filter] };
                let mut v = vec![
                    row(RowId::StepItemFilter, "物品分类筛选", "Item Category", "左右按枪械、近战、爆破、弹药、医疗或道具分类筛选", "Filter weapons, melee, throwables, ammo, meds & gear", RowKind::Stepper(f_lbl.to_string())),
                    row(RowId::StepItemQty, "每次发放数量", "Give Quantity", "左右切换单次发放件数（1 / 5 / 10 / 50）", "Choose quantity granted per activation (1 / 5 / 10 / 50)", RowKind::Stepper(if self.zh { format!("{} 个", self.item_qty) } else { format!("{}x", self.item_qty) })),
                    row(
                        RowId::LoadLiveItems,
                        &format!("同步游戏实时物品目录 ({} 项)", snap.live_items.len()),
                        &format!("Sync Live Item Catalogue ({})", snap.live_items.len()),
                        "直接从引擎 CInventoryCatalogueManager 读取完整物品哈希表",
                        "Enumerate live entries from engine CInventoryCatalogueManager",
                        RowKind::Action,
                    ),
                    row(RowId::GiveTypedItem, "按名称或 0x哈希 发放", "Give by Name / 0xHash", "按 / 输入任意物品名或 0x 哈希后按回车直接入包", "Press / to type an item name or 0xHash, then Enter", RowKind::Action),
                ];

                // Merge companion presets + live engine catalogue (deduplicated by hash).
                let mut seen: HashSet<u32> = HashSet::new();
                let mut count = 0usize;
                for it in &presets.items {
                    if !seen.insert(it.hash) || !matches_item_filter(&it.name, self.item_filter) {
                        continue;
                    }
                    let disp = decorate_item_name(&it.name, self.zh);
                    if q.is_empty() || it.name.to_ascii_lowercase().contains(&q) || disp.to_ascii_lowercase().contains(&q) {
                        v.push(Row {
                            id: RowId::GivePresetItem { hash: it.hash, name: it.name.clone() },
                            label: disp,
                            desc: if self.zh { format!("按回车发放 {} 个至玩家背包", self.item_qty) } else { format!("Enter to grant {}x to player inventory", self.item_qty) },
                            kind: RowKind::Info(format!("0x{:08X}", it.hash)),
                        });
                        count += 1;
                        if count >= 400 {
                            break;
                        }
                    }
                }
                if count < 400 {
                    for it in &snap.live_items {
                        if !seen.insert(it.hash) || !matches_item_filter(&it.name, self.item_filter) {
                            continue;
                        }
                        let disp = decorate_item_name(&it.name, self.zh);
                        if q.is_empty() || it.name.to_ascii_lowercase().contains(&q) || disp.to_ascii_lowercase().contains(&q) {
                            v.push(Row {
                                id: RowId::GivePresetItem { hash: it.hash, name: it.name.clone() },
                                label: disp,
                                desc: self.tr("引擎实时目录项 — 按回车直接发放", "Live engine catalogue entry — Enter to grant").to_string(),
                                kind: RowKind::Info(format!("0x{:08X}", it.hash)),
                            });
                            count += 1;
                            if count >= 400 {
                                break;
                            }
                        }
                    }
                }
                v
            }
            Page::ModelSwap => {
                let mut v = vec![
                    row(RowId::OpenPage(Page::ModelAdvanced), "高级切换选项", "Advanced Swap Options", "控制切换角色时是否总是生成新实体以及是否清理旧身体", "Configure fresh ped spawning & old body cleanup", RowKind::Submenu),
                    row(RowId::ToggleSpawnAsNpc, "作为 NPC 刷出 (不替换自己)", "Spawn as NPC (Don't Swap)", "开启后选择下方任意模型会在面前生成友军 NPC 而非切换主角", "Spawn chosen models as NPCs in front instead of swapping", RowKind::Toggle(t.spawn_as_npc)),
                    row(RowId::SwapQuickChar { hash: id::PED_LUCIA, zh: "露西亚", en: "Lucia" }, "快速切换：露西亚 (女主)", "Quick Character: Lucia", "一键切换操控女主露西亚（开启刷 NPC 模式则刷出同伴）", "Switch to Lucia (or spawn her as NPC if toggle is ON)", RowKind::Action),
                    row(RowId::SwapQuickChar { hash: id::PED_JASON, zh: "杰森", en: "Jason" }, "快速切换：杰森 (男主)", "Quick Character: Jason", "一键切换操控男主杰森（开启刷 NPC 模式则刷出同伴）", "Switch to Jason (or spawn him as NPC if toggle is ON)", RowKind::Action),
                    row(RowId::SwapQuickChar { hash: id::PED_MANDY, zh: "曼迪", en: "Mandy" }, "快速切换：曼迪 (剧情角色)", "Quick Character: Mandy", "一键切换操控剧情角色曼迪", "Switch to story character Mandy", RowKind::Action),
                    row(RowId::SpawnCloneOfMe, "克隆自己 (刷出分身 NPC)", "Spawn Clone of Me", "在正前方 2 米生成与你外观一致的分身 NPC", "Spawn an NPC clone of your current model ahead", RowKind::Action),
                    row(RowId::SwapNearestPed, "接管最近行人角色", "Become Nearest Ped", "直接切换操控附近最近的一名路人角色", "Swap into the closest nearby pedestrian", RowKind::Action),
                    row(RowId::ClearTasks, "清除动作 (切换后卡死点此)", "Clear Ped Tasks (Unstick)", "切换模型后若动作僵直，点此立刻恢复行动自由", "Unstick ped tasks immediately after a model swap", RowKind::Action),
                    row(RowId::SwapTypedPed, "按模型名或 0x哈希 切换", "Swap by Name / 0xHash", "按 / 输入模型名或 0x 哈希后按回车切换或刷出", "Press / to type a ped model name or 0xHash", RowKind::Action),
                ];
                for ped in presets.peds.iter().filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q)).take(400) {
                    v.push(Row {
                        id: RowId::SwapPresetPed { hash: ped.hash, name: ped.name.clone() },
                        label: ped.name.clone(),
                        desc: if t.spawn_as_npc {
                            self.tr("按回车在前方刷出该角色 NPC", "Enter to spawn this ped model as an NPC").to_string()
                        } else {
                            self.tr("按回车切换主角为该角色模型", "Enter to swap player into this ped model").to_string()
                        },
                        kind: RowKind::Action,
                    });
                }
                v
            }
            Page::ModelAdvanced => vec![
                row(RowId::ToggleAlwaysSpawnNewPed, "总是生成全新行人实体", "Always Spawn New Ped", "开启时切换同模型也会新建干净实体；关闭时可复用现有实体", "Create a fresh ped entity on every swap for clean state", RowKind::Toggle(t.always_spawn_new_ped)),
                row(RowId::ToggleRemoveOldPed, "切换后自动删除旧身体", "Remove Old Ped After Switch", "开启时接管新角色后立即移除原主角身体，防止原地留分身", "Delete the previous player ped immediately after switching", RowKind::Toggle(t.remove_old_ped)),
            ],
            Page::Wardrobe => {
                let mut v = vec![
                    row(RowId::OpenPage(Page::ClothingPicker), "单件服装与配饰搭配 (服装库)", "Clothing Picker (Live DB)", "直接读取引擎 g_ClothingDB 服装库，按部位搜索并单件穿上", "Browse engine g_ClothingDB and equip individual clothing pieces", RowKind::Submenu),
                    row(
                        RowId::OpenPage(Page::Outfits),
                        &format!("穿搭套装管理 (已存 {} 套)", snap.saved_outfits.len()),
                        &format!("Saved Outfits ({})", snap.saved_outfits.len()),
                        "脱衣前先保存当前整套穿搭，随时一键还原穿回衣服",
                        "Save current outfit snapshot before stripping & restore in 1 click",
                        RowKind::Submenu,
                    ),
                    row(RowId::WardrobeStripMe, "一键脱光自己 (仅留身体/头/头发)", "Strip Me (Body/Head/Hair Only)", "卸除身上所有衣物配饰，仅保留基础身体、头模与发型", "Remove all clothing categories while preserving body, head & hair", RowKind::Action),
                    row(RowId::WardrobeStripNearest, "一键脱光最近行人 (50米内)", "Strip Nearest Ped (50m)", "卸除 50 米内最近一名路人的全部衣物配饰", "Strip clothing off the closest ped within 50 m", RowKind::Action),
                    row(RowId::WardrobeCopyNearest, "复制最近行人整套穿搭", "Copy Nearest Ped's Outfit", "将附近最近路人身上穿的衣物整套复制到自己身上", "Copy all clothing pieces from the nearest ped onto yourself", RowKind::Action),
                    row(RowId::WardrobeReadMe, "读取自己当前穿戴部件 (单件脱除)", "Read My Pieces (Remove Single)", "列出当前穿着的所有部位，选中任意单项按回车单独脱掉", "Inspect your worn pieces and press Enter to strip one by one", RowKind::Action),
                    row(RowId::WardrobeReadNearest, "读取最近行人部件 (单件脱除)", "Read Nearest Ped's Pieces", "列出最近路人穿着的所有部位并支持逐件脱除", "Inspect nearest ped's pieces to remove individually", RowKind::Action),
                ];
                if snap.wardrobe_busy {
                    v.push(row(RowId::StaticInfo, "外观模型正在重建中，请稍候...", "Rebuilding appearance, please wait...", "引擎外观组件正在异步流式加载，数秒内完成", "Appearance component is rebuilding asynchronously", RowKind::Info(self.tr("构建中", "Busy").to_string())));
                } else if !snap.wardrobe_pieces.is_empty() {
                    let tgt = if self.zh { &snap.wardrobe_target_zh } else { &snap.wardrobe_target_en };
                    v.push(Row {
                        id: RowId::StaticInfo,
                        label: if self.zh { format!("已读取：{tgt}（选中下方部件按回车单件脱除）") } else { format!("Target: {tgt} (Enter piece below to remove)") },
                        desc: self.tr("标记 [身体] 的基础部件会被脱光功能自动保护", "Body slots are preserved during Strip").to_string(),
                        kind: RowKind::Info(if self.zh { format!("{} 件", snap.wardrobe_pieces.len()) } else { format!("{} pcs", snap.wardrobe_pieces.len()) }),
                    });
                }
                for piece in &snap.wardrobe_pieces {
                    if q.is_empty() || piece.name.to_ascii_lowercase().contains(&q) {
                        let tag = if piece.is_body { self.tr("[身体] ", "[Body] ") } else { "" };
                        let badge = if piece.is_body { self.tr("基础身体", "Body") } else { self.tr("按回车脱除", "Remove") };
                        v.push(Row {
                            id: RowId::WardrobeRemovePiece {
                                cat_hash: piece.category_hash,
                                for_nearest: snap.wardrobe_target_is_nearest,
                                label: piece.name.clone(),
                            },
                            label: format!("{tag}{}", piece.name),
                            desc: if piece.is_body {
                                self.tr("基础身体部件（按回车也可强制移除该槽位）", "Base body slot (Enter still removes category)").to_string()
                            } else {
                                self.tr("按回车单独脱除该部位衣物", "Press Enter to remove this clothing category").to_string()
                            },
                            kind: RowKind::Info(badge.to_string()),
                        });
                    }
                }
                v
            }
            Page::Outfits => {
                let mut v = vec![row(
                    RowId::OutfitSaveCurrent,
                    "保存当前穿搭快照",
                    "Save Current Outfit Snapshot",
                    "记录当前身上所有衣物配饰哈希，脱衣后可随时一键穿回",
                    "Snapshot all currently worn piece hashes for 1-click re-equip",
                    RowKind::Action,
                )];
                if snap.saved_outfits.is_empty() {
                    v.push(row(
                        RowId::StaticInfo,
                        "暂未保存穿搭 — 先按上方回车保存当前着装",
                        "No saved outfits yet — save current look above",
                        "建议在使用一键脱光前先保存一套默认穿搭",
                        "Save your default outfit before using Strip Me",
                        RowKind::Info("0".to_string()),
                    ));
                } else {
                    for (idx, outfit) in snap.saved_outfits.iter().enumerate() {
                        v.push(Row {
                            id: RowId::OutfitApply(idx),
                            label: if self.zh { outfit.name_zh.clone() } else { outfit.name_en.clone() },
                            desc: self.tr("按回车立即换回这套已保存的完整穿搭", "Press Enter to equip all pieces from this saved outfit").to_string(),
                            kind: RowKind::Info(if self.zh { format!("{} 件", outfit.piece_hashes.len()) } else { format!("{} pcs", outfit.piece_hashes.len()) }),
                        });
                    }
                }
                v
            }
            Page::ClothingPicker => {
                let f_lbl = if self.zh { CLOTH_FILTER_ZH[self.cloth_filter] } else { CLOTH_FILTER_EN[self.cloth_filter] };
                let mut v = vec![
                    row(
                        RowId::ClothingLoadCatalog,
                        &format!("读取游戏服装库 ({} 件)", snap.clothing_catalog.len()),
                        &format!("Reload g_ClothingDB ({} pcs)", snap.clothing_catalog.len()),
                        "扫描引擎 g_ClothingDB 哈希表并加载全部可穿戴单件",
                        "Scan engine g_ClothingDB SwissTable for equippable pieces",
                        RowKind::Action,
                    ),
                    row(RowId::StepClothFilter, "服装部位筛选", "Slot Filter", "左右切换筛选上装、下装、鞋靴、帽子、眼镜或配饰", "Filter catalog pieces by clothing slot", RowKind::Stepper(f_lbl.to_string())),
                ];
                let mut count = 0usize;
                for item in &snap.clothing_catalog {
                    if !matches_cloth_filter(&item.name, self.cloth_filter) {
                        continue;
                    }
                    if q.is_empty() || item.name.to_ascii_lowercase().contains(&q) {
                        v.push(Row {
                            id: RowId::ClothingEquip { piece_hash: item.piece_hash, label: item.name.clone() },
                            label: item.name.clone(),
                            desc: self.tr("按回车立即试穿此件服装并重建角色外观", "Press Enter to equip this piece onto your player").to_string(),
                            kind: RowKind::Info(format!("0x{:08X}", item.piece_hash)),
                        });
                        count += 1;
                        if count >= 400 {
                            break;
                        }
                    }
                }
                v
            }
            Page::Money => vec![
                row(RowId::StaticInfo, "手头现金余额", "Cash In Hand", "直接从玩家主背包 CInventory 槽位实时读取", "Live value read directly from player CInventory slot", RowKind::Info(format!("${}", fmt_commas(snap.cash_hand)))),
                row(RowId::StaticInfo, "总计现金资产", "Total Cash", "包含全部资金槽位的当前总金额", "Combined total across all cash inventory slots", RowKind::Info(format!("${}", fmt_commas(snap.cash_total)))),
                row(RowId::CashRefresh, "刷新现金余额", "Refresh Cash Balance", "重新扫描角色背包同步最新余额显示", "Re-scan inventory table to refresh displayed balance", RowKind::Action),
                row(RowId::CashFillWallet, "装满钱包 ($20,000 剧情上限)", "Fill Wallet ($20,000 Cap)", "通过原生接口一键补齐至标准钱包上限 $20,000", "Fill hand wallet up to the $20,000 story cap", RowKind::Action),
                row(RowId::CashAdd(1_000), "增加 $1,000", "Add $1,000", "立即向当前手头现金追加 $1,000", "Add $1,000 to player hand cash", RowKind::Action),
                row(RowId::CashAdd(5_000), "增加 $5,000", "Add $5,000", "立即向当前手头现金追加 $5,000", "Add $5,000 to player hand cash", RowKind::Action),
                row(RowId::CashAdd(10_000), "增加 $10,000", "Add $10,000", "立即向当前手头现金追加 $10,000", "Add $10,000 to player hand cash", RowKind::Action),
                row(RowId::CashAdd(100_000), "增加 $100,000 (突破上限)", "Add $100,000 (Direct Write)", "直写背包内存跳过 $20,000 钱包上限限制", "Bypass $20,000 cap via direct inventory memory write", RowKind::Action),
                row(RowId::CashAdd(1_000_000), "增加 $1,000,000 (百万直写)", "Add $1,000,000 (Direct Write)", "直写背包内存瞬间追加一百万美元现金", "Direct memory write +$1,000,000 into player inventory", RowKind::Action),
                row(RowId::CashSet(0), "清空手头现金 ($0)", "Reset Hand Cash ($0)", "将玩家手头现金余额归零", "Reset hand cash balance to $0", RowKind::Action),
            ],
            Page::Fun => vec![
                row(
                    RowId::StepExplosionType,
                    "爆炸效果类型 (0 - 70)",
                    "Explosion Type (0 - 70)",
                    "左右切换 71 种游戏内火焰、手雷、导弹与冲击波特效",
                    "Select among 71 in-game explosion visual & blast types",
                    RowKind::Stepper(if self.zh { format!("第 {} 号", t.explosion_type) } else { format!("Type #{}", t.explosion_type) }),
                ),
                row(RowId::ExplodeAhead, "前方 10 米真实爆炸", "Explode 10 m Ahead", "在角色正前方 10 米位置立即引爆选定类型的真实爆炸", "Trigger selected real explosion 10 m in front of player", RowKind::Action),
                row(RowId::ToggleMeteor, "流星火雨 (持续随机爆炸)", "Meteor Shower", "在周围 8 - 35 米空域持续降下真实连环爆炸", "Rain continuous real explosions around player", RowKind::Toggle(t.meteor_shower)),
                row(RowId::ToggleBlackHole, "黑洞引力 (牵引周围单位)", "Black Hole", "在前方形成奇点，把周围行人与车辆吸附盘旋", "Pull surrounding vehicles and peds toward a point ahead", RowKind::Toggle(t.black_hole)),
                row(RowId::PedCannon, "行人加农炮 (弹飞最近行人)", "Ped Cannon", "把最近的一名路人沿前方抛物线高速发射出去", "Launch the nearest pedestrian forward at high speed", RowKind::Action),
                row(RowId::ExplodeAllVehs, "引爆周围全部载具", "Explode All Vehicles", "一次性引爆 100 米范围内除座驾外的全部车辆", "Detonate all surrounding non-player vehicles within 100 m", RowKind::Action),
                row(RowId::KillAllPeds, "击倒周围全部行人", "Kill All Nearby Peds", "清空 100 米内除主角外的全部行人生命值", "Eliminate all nearby NPCs within 100 m", RowKind::Action),
                row(RowId::DeleteNearVehs, "删除 80 米内载具", "Delete Nearby Vehicles (80m)", "瞬间从世界池移除 80 米内周围非玩家车辆", "Cleanly delete surrounding vehicles within 80 m", RowKind::Action),
                row(RowId::DeleteNearPeds, "删除 80 米内行人", "Delete Nearby Peds (80m)", "瞬间移除 80 米内所有周围路人实体", "Cleanly delete surrounding pedestrians within 80 m", RowKind::Action),
                row(RowId::ClearArea, "清空 100 米全部载具与行人", "Clear Area (100m)", "一键清场，获得完全空旷的 100 米测试/拍照空间", "Wipe all nearby vehicles and peds within 100 m", RowKind::Action),
            ],
            Page::Credits => vec![
                row(RowId::ToggleLanguage, "界面显示语言 (按 L 随时切换)", "Interface Language (Press L)", "即时在完整简体中文与 English 之间无缝切换", "Switch instantly between Chinese and English UI", RowKind::Stepper(if self.zh { "简体中文".to_string() } else { "English".to_string() })),
                row(RowId::ReloadPresets, "重载本地保存坐标", "Reload Saved Locations", "重新读取 %LOCALAPPDATA%\\darner\\saved_locations.json", "Re-read local saved_locations.json from disk", RowKind::Action),
                row(RowId::StaticInfo, "已解析 GTA VI 原生函数", "Resolved GTA VI Natives", "通过引擎原生注册表动态解析的可调用原生函数总数", "Total native handlers resolved from RAGE registration table", RowKind::Info(format!("{}", snap.native_count))),
                row(RowId::StaticInfo, "引擎主线程钩子计数", "Engine Hook Ticks", "验证修改器已安全挂载至 RAGE 主更新循环的帧数计数", "Total RAGE update ticks executed by trainer hook", RowKind::Info(format!("{}", snap.tick_count))),
                row(
                    RowId::StaticInfo,
                    "伴生预设数据统计",
                    "Companion Presets",
                    "本地伴生 JSON 提供的地标、载具与角色模型预设数量",
                    "Counts loaded from optional local americas_presets.json",
                    RowKind::Info(if self.zh {
                        format!("{}地标 · {}车 · {}模型", presets.locations.len(), presets.vehicles.len(), presets.peds.len())
                    } else {
                        format!("{} loc · {} veh · {} ped", presets.locations.len(), presets.vehicles.len(), presets.peds.len())
                    }),
                ),
                row(RowId::StaticInfo, "PS5 原版模组致谢", "Original PS5 Menu", "原版 PS5 Americas Menu 设计与逆向社区贡献者", "Original PS5 Americas Menu creators", RowKind::Info("XeMo & James Reborn".to_string())),
                row(RowId::StaticInfo, "PC 原生完整重构版", "PC Native Suite", "VIctory-RTX 原生 D3D12 玻璃拟态 UI 与完整功能移植", "Native D3D12 glass HUD + 100% PC feature parity", RowKind::Info("VIctory-RTX v4.2.2".to_string())),
            ],
        };

        if !q.is_empty()
            && matches!(
                self.cur().page,
                Page::Root
                    | Page::Player
                    | Page::Vehicle
                    | Page::DoorsParts
                    | Page::Teleport
                    | Page::World
                    | Page::Money
                    | Page::Fun
                    | Page::ModelAdvanced
                    | Page::Outfits
            )
        {
            list.retain(|r| r.label.to_ascii_lowercase().contains(&q) || r.desc.to_ascii_lowercase().contains(&q));
        }
        list
    }

    fn render(&self, layout: &Layout, t: &Toggles, snap: &Snapshot) -> Option<Canvas> {
        let mut canvas = Canvas::new(layout.width, layout.height)?;
        let lp = layout.lp;
        let (cx0, cy0, cx1, cy1) = (layout.card_x0(), layout.card_y0(), layout.card_x1(), layout.card_y1());
        let (fx0, fy0, fx1, fy1) = (cx0 as f32, cy0 as f32, cx1 as f32, cy1 as f32);

        // 0. Deep obsidian-sapphire vertical glass canvas (masked to AA rounded card in `pack_glass_rgba`).
        canvas.fill_rect_vgrad(0, 0, layout.width, layout.height, ui::BG_TOP, ui::BG_BOT);

        // Soft frosted canopy behind header.
        canvas.fill_rect_vgrad(cx0, cy0, cx1, cy0 + layout.header_h, ui::HEADER_TOP, ui::HEADER_BOT);

        // Whisper-thin aurora specular sheen along top glass rim.
        let sheen_pad = layout.radius * 0.72;
        let sheen_h = s(3, lp).max(2) as f32;
        canvas.aurora_strip((fx0 + sheen_pad, fy0 + 0.5, fx1 - sheen_pad, fy0 + 0.5 + sheen_h), ui::AURORA_L, ui::AURORA_M, ui::AURORA_R, 0.92);
        // Ultra-subtle ambient aura wash right below the top light edge.
        canvas.aurora_strip((fx0 + sheen_pad, fy0 + sheen_h, fx1 - sheen_pad, fy0 + sheen_h + s(12, lp) as f32), ui::AURORA_L, ui::AURORA_M, ui::AURORA_R, 0.08);

        let sh = shadow(layout.pct);
        let title_face = Face::ui(layout.title_px, true);
        let body_face = Face::ui(layout.body_px, false);
        let body_bold = Face::ui(layout.body_px, true);
        let small_face = Face::ui(layout.small_px, false);
        let small_bold = Face::ui(layout.small_px, true);
        let mono_face = Face::mono(layout.micro_px, false);
        let mono_bold = Face::mono(layout.micro_px, true);

        let inner_x0 = (cx0 + layout.pad_x) as i32;
        let inner_x1 = (cx1 - layout.pad_x) as i32;
        let inner_w = (inner_x1 - inner_x0).max(60);

        let rows = self.build_rows(t, snap);
        let cursor = self.cur().cursor.min(rows.len().saturating_sub(1));
        let scroll = self.cur().scroll.min(rows.len().saturating_sub(1));

        // 1. Header: luminous emblem dot + title + breadcrumb + right-aligned index & language capsules.
        let dot_r = s(4, lp).max(3) as f32;
        let title_y = cy0 + s(13, lp);
        let dot_cy = title_y as f32 + layout.title_px as f32 * 0.58;
        canvas.fill_circle((inner_x0 as f32) + dot_r + 1.0, dot_cy, dot_r + 2.8, ui::ACCENT, 0.20);
        canvas.fill_circle((inner_x0 as f32) + dot_r + 1.0, dot_cy, dot_r, ui::ACCENT, 0.96);

        let (lx0, ly0, lx1, ly1) = layout.lang_pill_rect();
        // Language pill (`中文` / `EN`).
        canvas.round_rect((lx0 as f32, ly0 as f32, lx1 as f32, ly1 as f32), (ly1 - ly0) as f32 / 2.0, ui::SURFACE, ui::ROW_SEL_L, 0.85, None);
        canvas.round_rect((lx0 as f32, ly0 as f32, lx1 as f32, ly1 as f32), (ly1 - ly0) as f32 / 2.0, ui::ACCENT, ui::AURORA_R, 0.42, Some(1.0));
        let lang_lbl = if self.zh { "中文" } else { "EN" };
        let lang_w = canvas.text_width(lang_lbl, small_bold);
        canvas.text_mid(((lx0 + lx1) as i32 - lang_w) / 2, ((ly0 + ly1) / 2) as i32, lang_lbl, small_bold, ui::ACCENT, false);

        // Counter capsule (`1 / 11`) left of language pill.
        let count_str = if rows.is_empty() { "0 / 0".to_string() } else { format!("{} / {}", cursor + 1, rows.len()) };
        let cnt_tw = canvas.text_width(&count_str, mono_bold);
        let cnt_pad = s(10, lp) as i32;
        let cnt_x1 = (lx0 as i32) - s(8, lp) as i32;
        let cnt_x0 = cnt_x1 - cnt_tw - cnt_pad * 2;
        canvas.round_rect((cnt_x0 as f32, ly0 as f32, cnt_x1 as f32, ly1 as f32), (ly1 - ly0) as f32 / 2.0, ui::RECESSED, ui::SURFACE, 0.88, None);
        canvas.round_rect((cnt_x0 as f32, ly0 as f32, cnt_x1 as f32, ly1 as f32), (ly1 - ly0) as f32 / 2.0, ui::DIVIDER, ui::DIVIDER, 0.28, Some(1.0));
        canvas.text_mid(cnt_x0 + cnt_pad, ((ly0 + ly1) / 2) as i32, &count_str, mono_bold, ui::TEXT, false);

        let title_x = inner_x0 + s(16, lp) as i32;
        let title_room = (cnt_x0 - title_x - s(10, lp) as i32).max(60);
        let title = self.page_title();
        let fitted_title = canvas.fitted(&title, title_face, title_room).to_string();
        canvas.text(title_x, title_y as i32, &fitted_title, title_face, ui::TEXT_HI, sh);

        let crumb = self.breadcrumb_line();
        let fitted_crumb = canvas.fitted(&crumb, small_face, inner_w).to_string();
        canvas.text(inner_x0, (cy0 + s(37, lp)) as i32, &fitted_crumb, small_face, ui::TEXT_SUB, 0);

        // Hairline divider under header.
        let ty = layout.telem_top();
        canvas.shade((fx0 + layout.pad_x as f32, ty as f32, fx1 - layout.pad_x as f32, ty as f32 + 1.0), ui::DIVIDER, ui::DIVIDER, 0.16, 0.16);

        // 2. Telemetry Dock: 4 balanced glass stat pills (or 1 sleek waiting pill).
        let pill_y0 = (ty + s(5, lp)) as f32;
        let pill_y1 = (ty + layout.telem_h - s(4, lp)) as f32;
        let pill_mid = ((pill_y0 + pill_y1) * 0.5).round() as i32;
        let pill_r = ((pill_y1 - pill_y0) * 0.36).max(5.0);

        if snap.in_world {
            let gap = s(7, lp) as f32;
            let total_w = (inner_x1 - inner_x0) as f32;
            let w0 = (total_w - gap * 3.0) * 0.34;
            let w1 = (total_w - gap * 3.0) * 0.18;
            let w2 = (total_w - gap * 3.0) * 0.25;
            let w3 = total_w - gap * 3.0 - w0 - w1 - w2;
            let widths = [w0, w1, w2, w3];
            let wanted_col = if snap.wanted_level > 0 { ui::CORAL } else { ui::MINT };
            let chips: [(Rgb, String); 4] = if self.zh {
                [
                    (ui::ACCENT, format!("坐标 {:.0},{:.0},{:.0}", snap.player_pos.x, snap.player_pos.y, snap.player_pos.z)),
                    (wanted_col, format!("通缉 {}星", snap.wanted_level)),
                    (ui::MINT, format!("现金 ${}", fmt_commas(snap.cash_hand))),
                    (ui::TEXT_SUB, format!("{}人 · {}车", snap.active_peds, snap.active_vehs)),
                ]
            } else {
                [
                    (ui::ACCENT, format!("XYZ {:.0},{:.0},{:.0}", snap.player_pos.x, snap.player_pos.y, snap.player_pos.z)),
                    (wanted_col, format!("★ {}", snap.wanted_level)),
                    (ui::MINT, format!("${}", fmt_commas(snap.cash_hand))),
                    (ui::TEXT_SUB, format!("{}P · {}V", snap.active_peds, snap.active_vehs)),
                ]
            };
            let mut px = inner_x0 as f32;
            for (i, (dot_col, txt)) in chips.into_iter().enumerate() {
                let cw = widths[i];
                canvas.round_rect((px, pill_y0, px + cw, pill_y1), pill_r, ui::RECESSED, ui::SURFACE, 0.78, None);
                canvas.round_rect((px, pill_y0, px + cw, pill_y1), pill_r, ui::DIVIDER, ui::DIVIDER, 0.22, Some(1.0));
                let dot_x = px + s(9, lp) as f32;
                canvas.fill_circle(dot_x, (pill_y0 + pill_y1) * 0.5, s(3, lp).max(2) as f32, dot_col, 0.92);
                let tx = (dot_x + s(7, lp) as f32).round() as i32;
                let room = ((px + cw) as i32 - tx - s(6, lp) as i32).max(20);
                let fitted = canvas.fitted(&txt, mono_face, room).to_string();
                canvas.text_mid(tx, pill_mid, &fitted, mono_face, ui::TEXT, false);
                px += cw + gap;
            }
        } else {
            let (dot_col, status_txt) = if snap.installed {
                (
                    ui::MINT,
                    if self.zh {
                        format!("引擎原生钩子就绪（已解析 {} 项原生函数）· 等待进入游戏世界", snap.native_count)
                    } else {
                        format!("Engine Hook Ready ({} natives resolved) · Waiting for world", snap.native_count)
                    },
                )
            } else {
                (
                    ui::AMBER,
                    self.tr("修改器界面预览就绪 · 等待游戏主线程挂载", "Trainer HUD Ready · Waiting for game hook").to_string(),
                )
            };
            canvas.round_rect((inner_x0 as f32, pill_y0, inner_x1 as f32, pill_y1), pill_r, ui::RECESSED, ui::SURFACE, 0.80, None);
            canvas.round_rect((inner_x0 as f32, pill_y0, inner_x1 as f32, pill_y1), pill_r, dot_col, ui::DIVIDER, 0.30, Some(1.0));
            let dot_x = inner_x0 as f32 + s(11, lp) as f32;
            canvas.fill_circle(dot_x, (pill_y0 + pill_y1) * 0.5, s(3, lp).max(2) as f32, dot_col, 0.95);
            let tx = (dot_x + s(9, lp) as f32).round() as i32;
            let fitted = canvas.fitted(&status_txt, small_face, inner_x1 - tx - s(8, lp) as i32).to_string();
            canvas.text_mid(tx, pill_mid, &fitted, small_face, ui::TEXT, false);
        }

        // 3. Recessed Search Capsule.
        let sy = layout.search_top();
        let sc_y0 = (sy + s(4, lp)) as f32;
        let sc_y1 = (sy + layout.search_h - s(4, lp)) as f32;
        let sc_mid = ((sc_y0 + sc_y1) * 0.5).round() as i32;
        let sc_r = ((sc_y1 - sc_y0) * 0.36).max(6.0);
        if self.searching {
            canvas.round_rect((inner_x0 as f32, sc_y0, inner_x1 as f32, sc_y1), sc_r, (16, 32, 52), (12, 24, 42), 0.92, None);
            canvas.round_rect((inner_x0 as f32, sc_y0, inner_x1 as f32, sc_y1), sc_r, ui::ACCENT, ui::AURORA_R, 0.72, Some(1.2));
        } else {
            canvas.round_rect((inner_x0 as f32, sc_y0, inner_x1 as f32, sc_y1), sc_r, ui::RECESSED, ui::RECESSED, 0.85, None);
            canvas.round_rect((inner_x0 as f32, sc_y0, inner_x1 as f32, sc_y1), sc_r, ui::DIVIDER, ui::DIVIDER, 0.24, Some(1.0));
        }

        let tag_txt = if self.searching { self.tr("输入", "TYPE") } else { self.tr("检索", "FIND") };
        let tag_w = canvas.text_width(tag_txt, small_bold) + s(12, lp) as i32;
        let tag_x0 = inner_x0 + s(6, lp) as i32;
        let tag_x1 = tag_x0 + tag_w;
        canvas.round_rect((tag_x0 as f32, sc_y0 + 3.0, tag_x1 as f32, sc_y1 - 3.0), 5.0, ui::SURFACE, ui::ROW_SEL_L, if self.searching { 0.9 } else { 0.65 }, None);
        canvas.text_mid(tag_x0 + s(6, lp) as i32, sc_mid, tag_txt, small_bold, if self.searching { ui::ACCENT } else { ui::TEXT_SUB }, false);

        let search_txt = if self.searching {
            format!("{}|", self.cur().search)
        } else if !self.cur().search.is_empty() {
            format!("{}   ({})", self.cur().search, self.tr("按 / 编辑 · Esc 清空", "/ edit · Esc clear"))
        } else {
            self.tr("按 / 或 Tab 搜索筛选，或输入模型名 / 0x哈希", "Press / or Tab to filter or type model / 0xHash").to_string()
        };
        let search_col = if self.searching { ui::TEXT_HI } else if !self.cur().search.is_empty() { ui::ACCENT } else { ui::TEXT_MUTED };
        let stx = tag_x1 + s(10, lp) as i32;
        let fitted_search = canvas.fitted(&search_txt, small_face, (inner_x1 - stx - s(8, lp) as i32).max(40)).to_string();
        canvas.text_mid(stx, sc_mid, &fitted_search, small_face, search_col, false);

        // 4. Visible Menu Rows + Right-Edge Scrollbar.
        let ry0 = layout.rows_top();
        let has_scroll = rows.len() > VISIBLE_ROWS;
        let row_rx0 = (cx0 + s(10, lp)) as f32;
        let row_rx1 = (cx1 - s(if has_scroll { 16 } else { 10 }, lp)) as f32;

        for vis in 0..VISIBLE_ROWS {
            let idx = scroll + vis;
            let y = ry0 + (vis as u32) * layout.row_h;
            let Some(item) = rows.get(idx) else { continue };
            let selected = idx == cursor;
            let hovered = !selected && self.hover_vis == Some(vis);

            let by0 = (y + 2) as f32;
            let by1 = (y + layout.row_h - 2) as f32;
            let mid_y = ((by0 + by1) * 0.5).round() as i32;

            if selected {
                canvas.round_rect((row_rx0, by0, row_rx1, by1), s(8, lp) as f32, ui::ROW_SEL_L, ui::ROW_SEL_R, 0.72, None);
                canvas.round_rect((row_rx0, by0, row_rx1, by1), s(8, lp) as f32, ui::ACCENT, ui::DIVIDER, 0.36, Some(1.0));
                // Glowing rounded left accent bar.
                let bar_h = (by1 - by0) * 0.54;
                let bar_y0 = (by0 + by1 - bar_h) * 0.5;
                canvas.round_rect((row_rx0 + 4.0, bar_y0, row_rx0 + 7.5, bar_y0 + bar_h), 2.0, ui::ACCENT, ui::AURORA_R, 0.96, None);
            } else if hovered {
                canvas.round_rect((row_rx0, by0, row_rx1, by1), s(8, lp) as f32, ui::ROW_HOV, ui::SURFACE, 0.55, None);
            }

            // Right-hand sleek pill badge.
            let right_edge = row_rx1 - s(8, lp) as f32;
            let pill_h = (by1 - by0 - 6.0).max(16.0);
            let py0 = (by0 + by1 - pill_h) * 0.5;
            let py1 = py0 + pill_h;
            let pr = pill_h * 0.5;
            let badge_w: i32 = match &item.kind {
                RowKind::Toggle(on) => {
                    let lbl = if *on { self.tr("开启", "ON") } else { self.tr("关闭", "OFF") };
                    let tw = canvas.text_width(lbl, small_bold);
                    let pw = tw + s(24, lp) as i32;
                    let px0 = right_edge - pw as f32;
                    if *on {
                        canvas.round_rect((px0, py0, right_edge, py1), pr, (18, 66, 56), (14, 48, 44), 0.78, None);
                        canvas.round_rect((px0, py0, right_edge, py1), pr, ui::MINT, ui::AURORA_R, 0.52, Some(1.0));
                        canvas.fill_circle(px0 + s(10, lp) as f32, (py0 + py1) * 0.5, s(3, lp).max(2) as f32, ui::MINT, 0.96);
                        canvas.text_mid(px0 as i32 + s(17, lp) as i32, mid_y, lbl, small_bold, ui::MINT, false);
                    } else {
                        canvas.round_rect((px0, py0, right_edge, py1), pr, ui::RECESSED, ui::SURFACE, 0.72, None);
                        canvas.round_rect((px0, py0, right_edge, py1), pr, ui::DIVIDER, ui::DIVIDER, 0.24, Some(1.0));
                        canvas.fill_circle(px0 + s(10, lp) as f32, (py0 + py1) * 0.5, s(3, lp).max(2) as f32, ui::TEXT_MUTED, 0.65);
                        canvas.text_mid(px0 as i32 + s(17, lp) as i32, mid_y, lbl, small_face, ui::TEXT_MUTED, false);
                    }
                    pw + s(10, lp) as i32
                }
                RowKind::Stepper(val) => {
                    let full = format!("‹  {val}  ›");
                    let tw = canvas.text_width(&full, small_bold);
                    let pw = tw + s(16, lp) as i32;
                    let px0 = right_edge - pw as f32;
                    canvas.round_rect((px0, py0, right_edge, py1), pr, (46, 38, 22), (30, 26, 18), 0.75, None);
                    canvas.round_rect((px0, py0, right_edge, py1), pr, ui::AMBER, ui::AMBER, 0.42, Some(1.0));
                    canvas.text_mid(px0 as i32 + s(8, lp) as i32, mid_y, &full, small_bold, ui::AMBER, false);
                    pw + s(10, lp) as i32
                }
                RowKind::Submenu => {
                    let pw = s(24, lp) as i32;
                    let px0 = right_edge - pw as f32;
                    if selected {
                        canvas.round_rect((px0, py0, right_edge, py1), pr, (22, 54, 78), (18, 42, 64), 0.85, None);
                        canvas.round_rect((px0, py0, right_edge, py1), pr, ui::ACCENT, ui::ACCENT, 0.48, Some(1.0));
                    }
                    let ch = "›";
                    let cw = canvas.text_width(ch, body_bold);
                    canvas.text_mid(((px0 + right_edge) as i32 - cw) / 2, mid_y - 1, ch, body_bold, if selected { ui::ACCENT } else { ui::TEXT_SUB }, false);
                    pw + s(10, lp) as i32
                }
                RowKind::Info(val) => {
                    let tw = canvas.text_width(val, mono_face);
                    let pw = (tw + s(14, lp) as i32).min(s(190, lp) as i32);
                    let px0 = right_edge - pw as f32;
                    canvas.round_rect((px0, py0, right_edge, py1), pr, ui::RECESSED, ui::SURFACE, 0.72, None);
                    canvas.round_rect((px0, py0, right_edge, py1), pr, ui::DIVIDER, ui::DIVIDER, 0.22, Some(1.0));
                    let fit_v = canvas.fitted(val, mono_face, pw - s(12, lp) as i32).to_string();
                    canvas.text_mid(px0 as i32 + s(7, lp) as i32, mid_y, &fit_v, mono_face, if selected { ui::TEXT_HI } else { ui::TEXT_SUB }, false);
                    pw + s(10, lp) as i32
                }
                RowKind::Action => {
                    if selected {
                        let lbl = self.tr("执行", "RUN");
                        let tw = canvas.text_width(lbl, small_bold);
                        let pw = tw + s(14, lp) as i32;
                        let px0 = right_edge - pw as f32;
                        canvas.round_rect((px0, py0, right_edge, py1), pr, (22, 52, 76), (18, 40, 62), 0.80, None);
                        canvas.round_rect((px0, py0, right_edge, py1), pr, ui::ACCENT, ui::AURORA_R, 0.42, Some(1.0));
                        canvas.text_mid(px0 as i32 + s(7, lp) as i32, mid_y, lbl, small_bold, ui::ACCENT, false);
                        pw + s(10, lp) as i32
                    } else {
                        0
                    }
                }
            };

            let lbl_x = (row_rx0 as i32) + s(14, lp) as i32;
            let max_lbl_w = (right_edge as i32 - lbl_x - badge_w).max(60);
            let face = if selected { body_bold } else { body_face };
            let lbl_col = if selected { ui::TEXT_HI } else if hovered { ui::TEXT_HI } else { ui::TEXT };
            let fitted_lbl = canvas.fitted(&item.label, face, max_lbl_w).to_string();
            canvas.text_mid(lbl_x, mid_y, &fitted_lbl, face, lbl_col, false);
        }

        // Minimalist vertical scrollbar rail + glowing thumb when list overflows.
        if has_scroll {
            let track_x0 = (cx1 - s(11, lp)) as f32;
            let track_x1 = track_x0 + s(4, lp).max(3) as f32;
            let track_y0 = (ry0 + 4) as f32;
            let track_y1 = (ry0 + layout.row_h * VISIBLE_ROWS as u32 - 4) as f32;
            let track_h = (track_y1 - track_y0).max(16.0);
            canvas.round_rect((track_x0, track_y0, track_x1, track_y1), 2.0, ui::RECESSED, ui::RECESSED, 0.75, None);

            let thumb_h = ((VISIBLE_ROWS as f32 / rows.len() as f32) * track_h).max(s(22, lp) as f32).min(track_h);
            let max_scroll = rows.len().saturating_sub(VISIBLE_ROWS).max(1) as f32;
            let frac = (scroll as f32 / max_scroll).clamp(0.0, 1.0);
            let thumb_y0 = track_y0 + (track_h - thumb_h) * frac;
            canvas.round_rect((track_x0, thumb_y0, track_x1, thumb_y0 + thumb_h), 2.0, ui::ACCENT, ui::AURORA_R, 0.72, None);
        }

        // 5. Contextual Description Bar for the currently highlighted row.
        let dy = layout.desc_top();
        canvas.shade((fx0 + layout.pad_x as f32, dy as f32, fx1 - layout.pad_x as f32, dy as f32 + 1.0), ui::DIVIDER, ui::DIVIDER, 0.16, 0.16);
        let desc_txt = rows
            .get(cursor)
            .map(|r| r.desc.as_str())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| self.tr("选择任意项目按回车执行，左右键调节参数", "Select an entry and press Enter; Left/Right to step"));
        let desc_mid = (dy + layout.desc_h / 2) as i32;
        let fitted_desc = canvas.fitted(desc_txt, small_face, inner_w).to_string();
        canvas.text_mid(inner_x0, desc_mid, &fitted_desc, small_face, ui::TEXT_SUB, false);

        // 6. Footer: Rounded Toast Dock (with severity LED) + minimalist key legend.
        let fy = layout.footer_top();
        let toast_y0 = (fy + s(2, lp)) as f32;
        let toast_y1 = (fy + s(26, lp)) as f32;
        let toast_mid = ((toast_y0 + toast_y1) * 0.5).round() as i32;
        let toast_r = ((toast_y1 - toast_y0) * 0.38).max(6.0);

        let raw_toast = if self.zh { &snap.toast_zh } else { &snap.toast_en };
        let (led_col, toast_text) = if !raw_toast.is_empty() {
            let col = match snap.toast_level {
                2 => ui::CORAL,
                1 => ui::AMBER,
                _ => ui::MINT,
            };
            (col, raw_toast.clone())
        } else {
            (
                ui::ACCENT,
                self.tr("系统就绪 · 回车确认执行 / 左右调参 / Esc 返回", "Ready · Enter Select / Left-Right Step / Esc Back").to_string(),
            )
        };
        canvas.round_rect((inner_x0 as f32, toast_y0, inner_x1 as f32, toast_y1), toast_r, ui::RECESSED, ui::SURFACE, 0.86, None);
        canvas.round_rect((inner_x0 as f32, toast_y0, inner_x1 as f32, toast_y1), toast_r, led_col, ui::DIVIDER, 0.34, Some(1.0));
        let led_x = inner_x0 as f32 + s(11, lp) as f32;
        canvas.fill_circle(led_x, (toast_y0 + toast_y1) * 0.5, s(3, lp).max(2) as f32, led_col, 0.96);
        let ttx = (led_x + s(9, lp) as f32).round() as i32;
        let fitted_toast = canvas.fitted(&toast_text, small_face, (inner_x1 - ttx - s(8, lp) as i32).max(40)).to_string();
        canvas.text_mid(ttx, toast_mid, &fitted_toast, small_face, ui::TEXT_HI, false);

        let hint = self.tr("↑↓ 选择  ·  ←→ 调参  ·  回车/A 确认  ·  Esc/B 返回  ·  / 搜索  ·  L 语言", "↑↓ Nav  ·  ←→ Step  ·  Enter/A OK  ·  Esc/B Back  ·  / Search  ·  L Lang");
        let fitted_hint = canvas.fitted(hint, small_face, inner_w).to_string();
        let hint_w = canvas.text_width(&fitted_hint, small_face);
        let hint_x = inner_x0 + ((inner_w - hint_w) / 2).max(0);
        canvas.text_mid(hint_x, (fy + s(40, lp)) as i32, &fitted_hint, small_face, ui::TEXT_MUTED, false);

        // 7. Crisp physical glass bevel rim over the outer rounded silhouette.
        canvas.round_rect((fx0, fy0, fx1, fy1), layout.radius, ui::RIM_GLOW, ui::DIVIDER, 0.34, Some(1.15));
        canvas.round_rect((fx0 + 1.0, fy0 + 1.0, fx1 - 1.0, fy1 - 1.0), (layout.radius - 1.0).max(0.0), ui::RIM_SPEC, ui::RIM_SPEC, 0.07, Some(1.0));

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
                buffers.write(&canvas, &layout);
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
            if !super::overlay::draw_alpha(host, list, back, format, (width, height), &buffers.card, buffers.pitch, at, (w, h), 1.0) {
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
// Generic category filters & bilingual display labels.
// ---------------------------------------------------------------------------

fn matches_mod_filter(name: &str, filter: usize) -> bool {
    if filter == 0 {
        return true;
    }
    let low = name.to_ascii_lowercase();
    let is_perf = low.contains("engine") || low.contains("turbo") || low.contains("brake") || low.contains("trans") || low.contains("susp") || low.contains("armor") || low.contains("armour");
    let is_body = low.contains("bumper") || low.contains("hood") || low.contains("bonnet") || low.contains("spoiler") || low.contains("wing") || low.contains("skirt") || low.contains("roof") || low.contains("grille") || low.contains("fender") || low.contains("exhaust");
    let is_wheel = low.contains("wheel") || low.contains("rim") || low.contains("tire") || low.contains("tyre");
    let is_paint = low.contains("livery") || low.contains("paint") || low.contains("color") || low.contains("colour") || low.contains("trim");
    let is_light = low.contains("tint") || low.contains("window") || low.contains("neon") || low.contains("light") || low.contains("headlight");
    match filter {
        1 => is_perf,
        2 => is_body,
        3 => is_wheel,
        4 => is_paint,
        5 => is_light,
        _ => !(is_perf || is_body || is_wheel || is_paint || is_light),
    }
}

fn matches_item_filter(name: &str, filter: usize) -> bool {
    if filter == 0 {
        return true;
    }
    let low = name.to_ascii_lowercase();
    match filter {
        1 => low.contains("pistol") || low.contains("revolver") || low.contains("handgun"),
        2 => low.contains("rifle") || low.contains("carbine") || low.contains("ak") || low.contains("ar_"),
        3 => low.contains("shotgun"),
        4 => low.contains("smg") || low.contains("mg") || low.contains("uzi"),
        5 => low.contains("sniper") || low.contains("marksman"),
        6 => low.contains("rpg") || low.contains("launcher") || low.contains("minigun") || low.contains("railgun"),
        7 => low.contains("grenade") || low.contains("molotov") || low.contains("c4") || low.contains("bomb") || low.contains("mine") || low.contains("flare"),
        8 => low.contains("knife") || low.contains("bat") || low.contains("melee") || low.contains("machete") || low.contains("crowbar") || low.contains("hammer"),
        9 => low.contains("ammo") || low.contains("clip") || low.contains("mag"),
        10 => low.contains("med") || low.contains("health") || low.contains("bandage") || low.contains("armor") || low.contains("vest"),
        11 => low.contains("key") || low.contains("card") || low.contains("phone") || low.contains("bag") || low.contains("tool") || low.contains("cash"),
        _ => true,
    }
}

fn matches_cloth_filter(name: &str, filter: usize) -> bool {
    if filter == 0 {
        return true;
    }
    let low = name.to_ascii_lowercase();
    match filter {
        1 => low.contains("上装") || low.contains("外套") || low.contains("夹克") || low.contains("衬衫") || low.contains("背心") || low.contains("top") || low.contains("shirt") || low.contains("jacket") || low.contains("coat") || low.contains("hoodie"),
        2 => low.contains("下装") || low.contains("裤") || low.contains("裙") || low.contains("pant") || low.contains("short") || low.contains("skirt") || low.contains("jean") || low.contains("lowr"),
        3 => low.contains("鞋") || low.contains("靴") || low.contains("袜") || low.contains("shoe") || low.contains("boot") || low.contains("feet") || low.contains("sock"),
        4 => low.contains("帽") || low.contains("头") || low.contains("hat") || low.contains("cap") || low.contains("helmet") || low.contains("head"),
        5 => low.contains("镜") || low.contains("面") || low.contains("glass") || low.contains("mask") || low.contains("visor"),
        6 => low.contains("配饰") || low.contains("饰") || low.contains("表") || low.contains("链") || low.contains("包") || low.contains("acc") || low.contains("watch") || low.contains("chain") || low.contains("bag"),
        _ => true,
    }
}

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

fn fmt_commas(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Offline visual preview generator (`DARNER_TRAINER_SHOT=<dir> cargo test -p darner-gpu -- --ignored trainer_preview`).
    /// Alpha-composites the exact `pack_glass_rgba` RGBA8 buffer over a twilight skyline backdrop
    /// into PPM files outside the repository so typography, pill spacing, and rounded-glass AA can
    /// be inspected pixel-by-pixel.
    #[test]
    #[ignore]
    fn trainer_preview() {
        let Ok(out_dir) = std::env::var("DARNER_TRAINER_SHOT") else { return };
        let dir = std::path::PathBuf::from(out_dir);
        std::fs::create_dir_all(&dir).expect("create preview dir");

        let mut tr = Trainer::new();
        tr.zh = true;
        let layout = Layout::new(117);
        let mut t = Toggles::default();
        t.god_mode = true;
        t.veh_god_mode = true;
        t.never_wanted = true;
        t.boost_speed = 95.0;

        let mut snap = Snapshot::default();
        snap.installed = true;
        snap.in_world = true;
        snap.native_count = 3412;
        snap.tick_count = 4820;
        snap.player_pos.x = 1842.0;
        snap.player_pos.y = -2315.0;
        snap.player_pos.z = 18.0;
        snap.wanted_level = 2;
        snap.cash_hand = 1_245_000;
        snap.cash_total = 1_245_000;
        snap.active_peds = 28;
        snap.active_vehs = 14;
        snap.toast_level = 0;
        snap.toast_zh = "已直写手头现金：+$1,000,000（当前 $1,245,000）".to_string();
        snap.toast_en = "Cash written: +$1,000,000 (now $1,245,000)".to_string();
        snap.mod_status_zh = "已加载当前座驾改装清单".to_string();
        snap.mod_status_en = "Loaded vehicle mod options".to_string();
        snap.mod_upgrade_progress = Some((4, 12));
        snap.mod_options = vec![
            darner_trainer::ModOption { hash: 0x1111_0001, name: "engine_tune_lvl4".into(), category_hash: 1, fitted: true },
            darner_trainer::ModOption { hash: 0x1111_0002, name: "turbo_stage2".into(), category_hash: 2, fitted: true },
            darner_trainer::ModOption { hash: 0x1111_0003, name: "spoiler_carbon_gt".into(), category_hash: 3, fitted: false },
            darner_trainer::ModOption { hash: 0x1111_0004, name: "wheel_sport_forged".into(), category_hash: 4, fitted: false },
        ];
        snap.saved_outfits = vec![darner_trainer::SavedOutfit {
            name_zh: "穿搭套装 #1".into(),
            name_en: "Saved Outfit #1".into(),
            piece_hashes: vec![0x1, 0x2, 0x3, 0x4, 0x5],
        }];

        let write_shot = |name: &str, tr: &Trainer, snap: &Snapshot| {
            let canvas = tr.render(&layout, &t, snap).expect("render canvas");
            let pitch = (layout.width * 4).next_multiple_of(256) as usize;
            let rgba = canvas
                .pack_glass_rgba(pitch, layout.inset as f32, layout.radius, GLASS_BG_ALPHA, layout.shadow_spread)
                .expect("pack glass");
            let (bw, bh) = (layout.width + 64, layout.height + 64);
            let mut rgb = Vec::with_capacity((bw * bh * 3) as usize);
            for y in 0..bh {
                let vy = y as f32 / bh as f32;
                for x in 0..bw {
                    let vx = x as f32 / bw as f32;
                    // Synthetic coastal twilight backdrop to verify glass translucency & rounded AA edges.
                    let mut br = (38.0 + 78.0 * (1.0 - vy) + 26.0 * vx).clamp(0.0, 255.0);
                    let mut bg = (56.0 + 62.0 * (1.0 - vy) + 18.0 * (1.0 - vx)).clamp(0.0, 255.0);
                    let mut bb = (92.0 + 68.0 * (1.0 - vy) + 34.0 * vx).clamp(0.0, 255.0);
                    // Subtle diagonal horizon light band to test frosted translucency contrast.
                    if ((y as i32 - (bh as i32 / 2)).abs() < 42) && ((x + y) % 16 < 8) {
                        br = (br + 24.0).min(255.0);
                        bg = (bg + 18.0).min(255.0);
                        bb = (bb + 12.0).min(255.0);
                    }
                    if x >= 32 && x < 32 + layout.width && y >= 32 && y < 32 + layout.height {
                        let ox = (x - 32) as usize;
                        let oy = (y - 32) as usize;
                        let p = &rgba[oy * pitch + ox * 4..oy * pitch + ox * 4 + 4];
                        let a = f32::from(p[3]) / 255.0;
                        br = f32::from(p[0]) * a + br * (1.0 - a);
                        bg = f32::from(p[1]) * a + bg * (1.0 - a);
                        bb = f32::from(p[2]) * a + bb * (1.0 - a);
                    }
                    rgb.push(br.round() as u8);
                    rgb.push(bg.round() as u8);
                    rgb.push(bb.round() as u8);
                }
            }
            let mut out = format!("P6\n{bw} {bh}\n255\n").into_bytes();
            out.extend_from_slice(&rgb);
            std::fs::write(dir.join(name), out).expect("write ppm");
        };

        // 1. Root page (Chinese) with hover on row 3.
        tr.hover_vis = Some(3);
        write_shot("01_root_zh.ppm", &tr, &snap);

        // 2. Player page (toggles + steppers + scrollbar).
        tr.push_page(Page::Player);
        tr.cur_mut().cursor = 4;
        tr.hover_vis = Some(1);
        write_shot("02_player_zh.ppm", &tr, &snap);

        // 3. Vehicle -> Doors & Parts breadcrumb page.
        tr.go_back();
        tr.push_page(Page::Vehicle);
        tr.push_page(Page::DoorsParts);
        tr.cur_mut().cursor = 0;
        write_shot("03_doors_zh.ppm", &tr, &snap);

        // 4. Mod Shop with active upgrade progress & category filter + warning toast.
        tr.go_back();
        tr.go_back();
        tr.push_page(Page::ModShop);
        tr.cur_mut().cursor = 6;
        snap.toast_level = 1;
        snap.toast_zh = "正在分帧安装性能拉满套件 (4/12)...".to_string();
        write_shot("04_modshop_zh.ppm", &tr, &snap);

        // 5. Wardrobe page (English mode check).
        tr.go_back();
        tr.zh = false;
        tr.push_page(Page::Wardrobe);
        tr.cur_mut().cursor = 1;
        snap.toast_level = 0;
        write_shot("05_wardrobe_en.ppm", &tr, &snap);
    }
}
