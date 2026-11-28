<h1 align="center">VIctory-RTX</h1>

<p align="center">
  High-clarity, performance-tuned <b>NVIDIA RTX</b> fork of <a href="https://github.com/Marvisak/VIctory">VIctory</a>.<br>
  Spotless per-pixel shadows · Clean indoor lighting &amp; reflections · Native DLSS 4 + Multi-Frame Generation (2x–6x) · True 1.0x real-time speed · Authentic PC KB+M controls
</p>

<p align="center">
  <a href="https://github.com/HUAXIANs/VIctory-RTX/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/HUAXIANs/VIctory-RTX?color=2ea44f&label=release"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078d4">
  <img alt="GPU" src="https://img.shields.io/badge/GPU-NVIDIA%20RTX%20(D3D12%20SM6.6)-76b900">
  <a href="LICENSE"><img alt="License GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a>
</p>

> **This repository and its releases contain NO game files, code, saves, or proprietary NVIDIA DLLs.**
> You must supply your own legally obtained Xbox Series dump (`game_scarlett_master.exe` + game data). NVIDIA Streamline / DLSS runtime binaries are downloaded directly from NVIDIA's official GitHub when you run `Get-NVIDIA-DLSS.cmd`. Licensed **GPL-3.0-or-later**. See [docs/asset-policy.md](docs/asset-policy.md).

---

## Quick Start (Prebuilt Release)

1. Download **`VIctory-RTX-v1.0.0-win64.zip`** from the [latest release](https://github.com/HUAXIANs/VIctory-RTX/releases/latest) and extract it anywhere **outside** your game dump folder.
2. *(Optional, recommended for RTX cards)* Double-click **`Get-NVIDIA-DLSS.cmd`** once to fetch official NVIDIA Streamline `v2.14.16` (DLSS 4 Super Resolution, Multi-Frame Generation, and Reflex; ~70 MB directly from `github.com/NVIDIA-RTX/Streamline`).
3. Drag your game dump folder (the one containing `game_scarlett_master.exe`) onto **`Play-NVIDIA.cmd`** — or double-click `Play-NVIDIA.cmd` and paste the folder path.
   - Your folder path is saved locally to `game-folder.txt` (git-ignored) so future launches only need a double-click.
   - The first launch automatically pre-warms all ~25,689 shaders (~80 s on a 12-core CPU) into `%LOCALAPPDATA%\victory-rtx\cache`, so in-game shader stutter and missing geometry are eliminated from frame one.
   - Persistent saves live safely outside the game and repo folders under `%LOCALAPPDATA%\victory-rtx\data`.

### Common Launcher Options

```powershell
# Default: Series X, 2560x1440, DLSS 4 Quality (Preset K), Frame Gen 2x
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -Game "D:\Games\MyDump"

# RTX 50 series 3x / 4x Multi-Frame Generation
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -FrameGen 4

# 8 GB RTX cards (drop top texture mip to fit comfortably in 8 GB VRAM)
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -Console series-s -MipDrop 1

# Pure native without Frame Generation
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -FrameGen 0

# Native BVH Ray Tracing (experimental, heavier CPU/GPU cost)
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -RayTracing

# Safe compatibility fallback
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -Safe
```

---

## Key Visual & Performance Engineering

Built by synthesizing the strongest rendering, shader-translation, and D3D12 submission fixes from `Marvisak/VIctory`, `trustno1-coder/VIctory-NVIDIA`, `fxceless/victory-fork`, `Yaekai/victory-scarlett-3070`, `Op-lite/victory-scarlett`, `codec-d/cool_fox`, and `crossducking/RAZDA4A-XEN`, plus targeted RTX 50-series fixes verified directly in live open-world gameplay:

### Visual Fidelity Fixes
- **Eliminated 16×16 blocky ("Tetris") sun shadows (`pipeline/library.rs`, `compose.rs`)**:
  - Defaulted `VICTORY_SAMPLERS_MADE=1` so pipelines with static samplers never load stale NVIDIA driver sampler-table indices from `host-pipelines.bin` (which shifted the shadow-comparison sampler onto a non-comparison slot in `CS_ShadowRenderTiledCascades*`).
  - Upgraded deterministic static-sampler pre-registration (`static-samplers.bin` v2) to full 13-word descriptors (`register`, `space`, `visibility`) and registered `Composer`'s static sampler before root-signature creation (`fxceless 9e90746`), keeping NVIDIA's driver disk cache warm across launches with zero shadow corruption.
- **Wave32 / Wave64 exact shader lowering (`victory-shader/src/emit/lower.rs`, `shader_cache.rs`)**:
  - Enabled `VICTORY_WAVE_PAIRS_FIRST=1` (moving 36 Wave64 shadow-mask, temporal-resolve, irradiance-cache, light-clustering, and scattering shaders out of broken `APPROXIMATE` half-wave mode into exact paired Wave64).
  - Ported `halves`-mode console-lane mask bit selection (`trustno1-coder/VIctory-NVIDIA c1d8179`) and RDNA2 half-wrapped `ds_bpermute_b32` with active-lane `waveActiveBallot` guarding (`PR #1019` / `fxceless b1d777a`).
  - Keyed shader cache cleanly on `VICTORY_WAVE_PAIRS_FIRST` / `VICTORY_WAVE_PAIRS` with zero binary NUL bytes.
- **Clean indoor volumetric fog, reflections, and eye catchlights (`ambient.rs`)**:
  - Added 4×4 depth-cell geometric indoor detection (`geom_indoor`) across `raise`, `clear_air`, and both opaque (`MISS_OPAQUE`) and transparent (`MISS_ALPHA`) `reflect_light` layers.
  - Suppresses unoccluded BVH-off outdoor blue skybox leakage inside closed rooms, prevents runaway indoor blue feedback loops, and bounds indoor cornea/mirror specular luminance to natural HDR room range while preserving rich natural bounce in shaded outdoor areas.
  - Excludes BVH-off unoccluded `CS_FogVolumeMixer` (`9381f54ec01b7adb`) and Wave32 dark-block water passes (`5dc3b25986622949,6f225b641c5b0708`) for crisp water and clear interiors.
- **Fixed DLSS 4 depth planes & full-width NVIDIA indirect dispatches (`indirect.rs`, `streamline`)**:
  - Enabled `>65,535`-group indirect compute dispatches on NVIDIA hardware (`0x10DE`), preventing truncated tile lists at 1440p/4K.

### Performance & Feel
- **True 1.0x real-time simulation speed (8–59 FPS)**: unlocks title limiter to 59 Hz (avoiding the 60+ Hz 0.5x half-speed bug) and raises the 66.67 ms (15 FPS) `dt` clamp to 125 ms (8 FPS floor).
- **Lossless 12 GB GDDR7 VRAM & thin-list submission profile**: keeps the 174 MB constants+skinning heap in GDDR7 via `CARD_BUFFERS_MB` + ReBAR `WINDOWS_BAR_MB`, with parallel thin-list recording (`VICTORY_THIN=1`), `VICTORY_SOFT_VIEWS=copies`, and zero pipeline compilation failures (`failed: 0`, `pipelines pending: 0`).
- **Authentic PC GTA Keyboard & Mouse Controls**: native mouse-look (`F4` / Right Alt to unlock cursor), automatic English IME switching, unit-circle WASD movement, and dedicated `F2` driving mode.

---

## Verified Benchmarks

Measured on **Windows 11 x64 · Intel Core Ultra / 14th-Gen Laptop CPU · 32 GB RAM · NVIDIA GeForce RTX 5070 Ti Laptop GPU 12 GB (GDDR7)**, **Series X profile**, **2560×1440 SDR**, **DLSS 4 Quality (Preset K)**, **Keys Safehouse open-world (~6,500 draws/frame)**:

| Metric | Result |
|---|---|
| Shader Cache Pre-Warm (`shaders.rpf`, 12 jobs) | **25,689 shaders cached** in **79 s** (0 Wave64 failures; only 195 empty + 5 non-compute containers skipped) |
| Failed / Pending Pipelines in Open World | **0 failed**, **0 pending** (`1,931` static-sampler pipelines built cleanly) |
| Native Base Frame Rate (diag build, 6,546 draws) | **14.4–15.9 FPS** (~63–70 ms/frame) |
| Presented Frame Rate with DLSS 4 FG 2x | **~30–32 FPS** (`status 0x0`, Reflex active) |
| Presented Frame Rate with DLSS 4 MFG 4x (RTX 50) | **~55–64 FPS** (`status 0x0`, Reflex active) |
| 16×16 Blocky Shadow Artifacts | **0** (smooth per-pixel shadows verified on character, railing, deck, and glass) |

---

## Authentic PC GTA Controls

| Input | Action |
|---|---|
| **Mouse** | Camera look (`F4` or `Right Alt` unlocks cursor; click window to re-lock) |
| **W / A / S / D** | Move (`CapsLock` toggles Walk) |
| **Left Shift / Enter** | Sprint / Confirm (`A`) |
| **Space** | Jump / Climb (`X`) |
| **E** | Interact / Context (`D-Pad Right`) |
| **F** | Enter / Exit Vehicle (`Y`) |
| **R / Backspace** | Reload / Back (`B`) |
| **Q / Mouse5** | Cover (`RB`) |
| **Tab / Mouse4** | Weapon Wheel (`LB`) |
| **Left Ctrl** | Crouch / Stealth (`L3`) |
| **LMB / RMB** | Fire (`RT`) / Aim (`LT`) |
| **C / MMB** | Look Behind (`R3`) |
| **V** | Change Camera (`View`) |
| **Left Alt / Z** | Character Wheel / Expand Minimap (`D-Pad Down`) |
| **T / G / H / B** | Phone (`D-Up`) / Throw (`D-Left`) / Headlights (`D-Right`) / Special (`L3+R3`) |
| **F2** | Toggle Drive Mode (`W`=Gas, `S`=Brake, `Space`=Handbrake, `E`=Horn, `X`=Duck, `Q`=Radio) |
| **Esc / M / P** | Pause Menu (`Start`) |

---

## Build From Source

Requires [Rust](https://rustup.rs) (`1.88+`) and Visual Studio C++ Build Tools (with Windows SDK):

```powershell
git clone https://github.com/HUAXIANs/VIctory-RTX.git
cd VIctory-RTX

# Build release runtime
cargo build --release -p victory

# (Optional) Build diagnostics runtime (for capture & pass-time profiling)
cargo build --profile diag --features diagnostics -p victory

# Verify asset policy and core unit tests
cargo run --release -p xtask -- policy
cargo test --release -p victory-shader --lib
cargo test --release -p victory-gpu --lib ambient::tests
cargo test --release -p victory-gpu --lib pipeline::library::tests
```

---

## Hardware Requirements

- **OS:** Windows 10 (22H2+) or Windows 11 x64
- **CPU:** 8+ core x86-64 CPU with AVX2 (12+ cores recommended)
- **RAM:** 32 GB minimum (NVMe SSD strongly recommended)
- **GPU:** NVIDIA GeForce RTX 20 / 30 / 40 / 50 series (Direct3D 12, Shader Model 6.6, Mesh Shaders)
  - 12+ GB VRAM: Series X `1440p` with `-MipDrop 0`
  - 8 GB VRAM: Series S with `-MipDrop 1`
  - Multi-Frame Generation `3x–6x`: NVIDIA GeForce RTX 50 series (Blackwell)

---

## Credits & License

Licensed under **GNU General Public License v3.0 or later ([LICENSE](LICENSE))**.

Standing on the shoulders of the entire open-source VIctory community:
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory) — original compatibility layer and shader translator
- [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA) — NVIDIA Streamline DLSS/FG integration, `ambient.rs` lighting & specular stand-ins, `c1d8179` halves fix, PR `#1019` `ds_bpermute_b32`, wide indirect dispatches
- [fxceless/victory-fork](https://github.com/fxceless/victory-fork) — `9e90746` deterministic static-sampler ordering, `b1d777a` shader/wave64 fixes, descriptor & shadow-buffer optimizations
- [Yaekai/victory-scarlett-3070](https://github.com/Yaekai/victory-scarlett-3070), [Op-lite/victory-scarlett](https://github.com/Op-lite/victory-scarlett), [codec-d/cool_fox](https://github.com/codec-d/cool_fox), [crossducking/RAZDA4A-XEN](https://github.com/crossducking/RAZDA4A-XEN) — VRAM residency, soft views, thin-list pipeline, and community rendering fixes
