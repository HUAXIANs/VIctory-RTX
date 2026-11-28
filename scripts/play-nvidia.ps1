# VIctory-RTX Portable Windows Launcher (NVIDIA RTX / DLSS 4 + Multi-Frame Gen + Spotless Rendering)
#
# Quick start:
#   .\scripts\play-nvidia.ps1 -Game 'D:\Games\MyDump'
#   (or drag your dump folder onto Play-NVIDIA.cmd; saved to game-folder.txt for future launches)
#
# Optional switches:
#   -Console    series-x (default) | series-s
#   -Res        1440 (default) | 1080to1440 | 4k
#   -Dlss       quality (default) | dlaa | balanced | performance | off
#   -DlssPreset k (default, DLSS 4 Transformer) | j | e | c | default
#   -FrameGen   0 (off) | 2 (default) | 3 | 4 | 5 | 6 (3x-6x requires RTX 50 Blackwell)
#   -MipDrop    0 (default, 12+ GB VRAM) | 1 (8 GB VRAM) | 2 | 3
#   -RayTracing Enable native BVH ray tracing (VICTORY_BVH_BUILDER=1; slower)
#   -Safe       Fallback compatibility profile (disables thin lists, async submit, DLSS/FG)
#   -Borderless Borderless fullscreen window
#   -Vsync      Enable VSync
#   -NoPrecompile / -OnlyPrecompile  Skip or only run ahead-of-time shader translation
#   -Cache / -Data / -StreamlineDir  Override default %LOCALAPPDATA%\victory-rtx paths
param(
    [string]$Game = "",
    [string]$Exe = "",
    [ValidateSet("series-x", "series-s")]
    [string]$Console = "series-x",
    [ValidateSet("1440", "1080to1440", "4k")]
    [string]$Res = "1440",
    [ValidateSet("quality", "dlaa", "balanced", "performance", "off")]
    [string]$Dlss = "quality",
    [ValidateSet("k", "j", "e", "c", "default")]
    [string]$DlssPreset = "k",
    [ValidateRange(0, 6)]
    [int]$FrameGen = 2,
    [ValidateRange(0, 3)]
    [int]$MipDrop = 0,
    [string]$FrameIntervalMs = "0",
    [string]$TitleFps = "59",
    [string]$MaxDtMs = "125",
    [ValidateSet("off", "intro", "all")]
    [string]$SkipBink = "off",
    [string]$MouseSens = "1.25",
    [string]$Cache = "",
    [string]$Data = "",
    [string]$StreamlineDir = "",
    [switch]$Diag,
    [switch]$LogInfo,
    [switch]$Safe,
    [switch]$RayTracing,
    [switch]$Borderless,
    [switch]$Vsync,
    [switch]$NoPrecompile,
    [switch]$OnlyPrecompile,
    [string]$CaptureDir = "",
    [string]$CaptureFrames = ""
)

$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$remembered = Join-Path $root "game-folder.txt"

# Locate victory.exe: works both in a portable Release ZIP and a cargo build tree
$profileDir = if ($Diag -or $CaptureDir) { "diag" } else { "release" }
$candidates = @(
    (Join-Path $root "target\$profileDir\victory.exe"),
    (Join-Path $root "victory.exe"),
    (Join-Path $root "target\release\victory.exe"),
    (Join-Path $root "target\diag\victory.exe")
)
$victoryExe = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $victoryExe) {
    throw "victory.exe not found next to Play-NVIDIA.cmd or under target\release\. Build with: cargo build --release -p victory"
}

# Resolve game dump folder (saved outside git in game-folder.txt)
if (-not $Game -and $env:VICTORY_GAME_DIR) { $Game = $env:VICTORY_GAME_DIR }
if (-not $Game -and (Test-Path -LiteralPath $remembered)) {
    $Game = (Get-Content -LiteralPath $remembered -TotalCount 1)
}
if (-not $Game -and -not $Exe) {
    $Game = Read-Host "Enter path to your game dump folder (containing game_scarlett_master.exe)"
}
if ($Game) {
    $Game = $Game.Trim().Trim('"')
    if ((Test-Path -LiteralPath $Game -PathType Leaf) -and $Game.EndsWith(".exe")) {
        $Exe = $Game
        $Game = Split-Path -Parent $Game
    }
    if (-not $Exe) { $Exe = Join-Path $Game "game_scarlett_master.exe" }
    Set-Content -LiteralPath $remembered -Value $Game -Encoding utf8
} else {
    $Exe = $Exe.Trim().Trim('"')
    $Game = Split-Path -Parent $Exe
}
if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
    throw "Game executable not found at: $Exe"
}

# Resolve external cache/data/Streamline directories (never inside the repo)
$cacheDir = if ($Cache) { $Cache } elseif ($env:VICTORY_CACHE_DIR) { $env:VICTORY_CACHE_DIR } else { Join-Path $env:LOCALAPPDATA "victory-rtx\cache" }
$dataDir = if ($Data) { $Data } elseif ($env:VICTORY_DATA_DIR) { $env:VICTORY_DATA_DIR } else { Join-Path $env:LOCALAPPDATA "victory-rtx\data" }
$slDir = if ($StreamlineDir) {
    $StreamlineDir
} elseif ($env:VICTORY_STREAMLINE_DIR) {
    $env:VICTORY_STREAMLINE_DIR
} else {
    Join-Path $root "nvidia-sdk\Streamline\bin\x64"
}

$autoInput = $env:VICTORY_AUTO_INPUT
$captureWorld = $env:VICTORY_CAPTURE_WORLD
$captureWorldAlso = $env:VICTORY_CAPTURE_WORLD_ALSO
$passTimes = $env:VICTORY_PASS_TIMES
New-Item -ItemType Directory -Force $cacheDir, $dataDir | Out-Null

# Clear stray VICTORY_* env vars before applying the verified RTX profile
Get-ChildItem Env:VICTORY_* -ErrorAction SilentlyContinue | Remove-Item -ErrorAction SilentlyContinue
if ($autoInput) { $env:VICTORY_AUTO_INPUT = $autoInput }
if ($captureWorld) { $env:VICTORY_CAPTURE_WORLD = $captureWorld }
if ($captureWorldAlso) { $env:VICTORY_CAPTURE_WORLD_ALSO = $captureWorldAlso }
if ($passTimes) { $env:VICTORY_PASS_TIMES = $passTimes }

$configPath = Join-Path $root "victory.toml"
if (Test-Path -LiteralPath $configPath -PathType Leaf) { $env:VICTORY_CONFIG = $configPath }
$env:VICTORY_GAME_DIR = $Game
$env:VICTORY_CACHE_DIR = $cacheDir
$env:VICTORY_DATA_DIR = $dataDir
$env:VICTORY_LOG = if ($Diag -or $LogInfo) { "info" } else { "warn" }
$env:VICTORY_D3D12_DRED = if ($Diag) { "light" } else { "off" }

# True 1.0x real-time simulation speed (8 FPS to 59 FPS)
$env:VICTORY_FRAME_INTERVAL_MS = $FrameIntervalMs
$env:VICTORY_TITLE_FPS = $TitleFps
if ($MaxDtMs -and $MaxDtMs -ne "0" -and $MaxDtMs -ne "off") {
    $env:VICTORY_MAX_DT_MS = $MaxDtMs
}
$env:VICTORY_VSYNC = if ($Vsync) { "1" } else { "0" }
if ($SkipBink -ne "off") { $env:VICTORY_SKIP_BINK = $SkipBink }
$env:VICTORY_MOUSE_LOOK = "1"
$env:VICTORY_MOUSE_SENS = $MouseSens
$env:VICTORY_IME_ENGLISH = "1"
if ($Borderless) { $env:VICTORY_BORDERLESS = "1" }

if ($Console -eq "series-x") {
    if ($Res -eq "1440") { $env:VICTORY_NATIVE_1440P = "1" }
    elseif ($Res -eq "1080to1440") { $env:VICTORY_RENDER_1080P = "1" }
}

# NVIDIA Streamline DLSS 4 Super Resolution + Multi-Frame Generation + Reflex
$slAvailable = Test-Path -LiteralPath (Join-Path $slDir "sl.interposer.dll")
$dlssOn = ($Dlss -ne "off") -and $slAvailable
$fgOn = ($FrameGen -ge 2) -and $slAvailable
if ($dlssOn -or $fgOn) {
    $env:VICTORY_STREAMLINE_DIR = $slDir
}
if ($dlssOn) {
    $env:VICTORY_DLSS = "1"
    $env:VICTORY_DLSS_MODE = $Dlss
    if ($DlssPreset -ne "default") { $env:VICTORY_DLSS_PRESET = $DlssPreset }
}
if ($fgOn) {
    $env:VICTORY_FRAMEGEN = "1"
    $env:VICTORY_FRAMEGEN_X = "$FrameGen"
}

# Lossless VRAM & pipeline completeness profile
$env:VICTORY_PIPELINE_BOOK = "1"
$env:VICTORY_PIPELINE_WAIT_MS = "4000"
$env:VICTORY_SCREEN_WAIT_MS = "3000"
$env:VICTORY_LIBRARY_SAVE_S = "10"
$env:VICTORY_EARLY_TEXTURES_MS = "80"
$env:VICTORY_BAKE_TEXTURES_MS = "10000"
$env:VICTORY_BAKE_DELTA = "1"
$env:VICTORY_PARTIAL_DELTA = "1"
$env:VICTORY_TEXTURE_LOOK_MS = "350"
$env:VICTORY_TEXTURE_RAM_CAPS = "0"
$env:VICTORY_MEMORY_MAP = "0"
$env:VICTORY_POOL_DISCARD = "1"
$env:VICTORY_POOL_DRAIN = "1"
$env:VICTORY_POOL_DRAIN_PCT = "88"
$env:VICTORY_NO_WATCHDOG = "1"
$env:VICTORY_CARD_BUFFERS_MIN_KB = "64"
$env:VICTORY_CARD_PROMOTE_PERCENT = "80"
$env:VICTORY_TEXTURE_MIP_DROP = "$MipDrop"
$env:VICTORY_PAGE_POOL = "0"
$env:VICTORY_HEAP_PACK = "1"
$env:VICTORY_STAGING_PACK = "1"
$env:VICTORY_LEVELS_ON_DEMAND = "0"
$env:VICTORY_REFRESH_ONCE = "1"
$env:VICTORY_REFRESH_PAGES = "1"
$env:VICTORY_CLEAN_STAMP = "1"
$env:VICTORY_WC_NO_BACK = "0"

if ($fgOn) {
    $env:VICTORY_CARD_ROOM_FOR_TARGETS_MB = "1024"
    $env:VICTORY_CARD_BUFFERS_MB = "1792"
    $env:VICTORY_CARD_WINDOWS_MB = "0"
    $env:VICTORY_WINDOWS_BAR_MB = "1536"
    $env:VICTORY_TEXTURE_ROOM_PERCENT = "80"
    $env:VICTORY_VRAM_RAW_PCT = "82"
    $env:VICTORY_POOL_RAW_PCT = "82"
} else {
    $env:VICTORY_CARD_ROOM_FOR_TARGETS_MB = "1024"
    $env:VICTORY_CARD_BUFFERS_MB = "2048"
    $env:VICTORY_CARD_WINDOWS_MB = "0"
    $env:VICTORY_WINDOWS_BAR_MB = "2048"
    $env:VICTORY_TEXTURE_ROOM_PERCENT = "86"
    $env:VICTORY_VRAM_RAW_PCT = "87"
    $env:VICTORY_POOL_RAW_PCT = "87"
}

# Spotless NVIDIA rendering invariants (zero 16x16 blocky shadows, paired Wave64,
# Wave32 ds_bpermute fix, deterministic static samplers, indoor fog & eye fixes)
$env:VICTORY_SAMPLERS_MADE = "1"
$env:VICTORY_WAVE_PAIRS_FIRST = "1"
$env:VICTORY_PLANE_NOW = "1"
$env:VICTORY_LIST_ALIAS_EXACT = "1"
$env:VICTORY_SOFT_VIEWS = "copies"
$env:VICTORY_EARLY_DEPTH = "1"
$env:VICTORY_TABLE_NAMED_ONLY = "1"
$env:VICTORY_QUEUE_MARKS = "1"
$env:VICTORY_PORT_CONSTANTS = "0"
$env:VICTORY_COPY_BESIDE = "1"
$env:VICTORY_STORE_BESIDE = "1"
$env:VICTORY_GPU_BACK_MAX_KB = "1024"
$env:VICTORY_TEXBACK_ASYNC = "1"
$env:VICTORY_FRESH_OPEN = "1"

if ($RayTracing) {
    $env:VICTORY_BVH_BUILDER = "1"
    $env:VICTORY_LEAVE_OUT = "02384a60fda6f2d0,5dc3b25986622949,6f225b641c5b0708,731a39171b568298"
} else {
    $env:VICTORY_AMBIENT = "0.85"
    $env:VICTORY_AMBIENT_ONCE = "0"
    $env:VICTORY_AMBIENT_FLOOR = "0.075"
    $env:VICTORY_AMBIENT_AIR = "0.65"
    $env:VICTORY_AMBIENT_SHADE = "0.45,0.35"
    $env:VICTORY_AMBIENT_SPECULAR = "1"
    $env:VICTORY_LEAVE_OUT = "02384a60fda6f2d0,5dc3b25986622949,6f225b641c5b0708,731a39171b568298,9381f54ec01b7adb"
}

# Verified fast-path CPU/GPU submission & thin-list pipeline
$env:VICTORY_WAIT_RESIDENT = "0"
$env:VICTORY_JOIN_COPIES = "1"
$env:VICTORY_COPY_PLAIN = "1"
$env:VICTORY_FILL_TITLE = "1"
$env:VICTORY_WIDE_TEXTURES = "1"
$env:VICTORY_TEXTURE_NO_WAIT = "1"
$env:VICTORY_GPU_ONLY = "0"
$env:VICTORY_KNOWN_WRITES = "0"
$env:VICTORY_MAP_THREADS = "auto"
$env:VICTORY_CARD_AWAKE = "1"
$env:VICTORY_CARD_REHASH_RUNS = "1"
$env:VICTORY_BACK_OWN_VIEW = "1"
$env:VICTORY_WIDE_MERGE = "1"
$env:VICTORY_MIRROR_FAST = "1"
$env:VICTORY_ASYNC_SUBMIT = "1"
$env:VICTORY_QUEUE2 = "1"
$env:VICTORY_INDIRECT_WINDOW = "1"
$env:VICTORY_INDIRECT_GATHER = "1"
$env:VICTORY_INDIRECT_BATCH = "2"
$env:VICTORY_LATE_WAIT_LISTS = "1024"
$env:VICTORY_CARD_FILLS_BATCH = "0"
$env:VICTORY_GATHER_DISPATCH = "0"
$env:VICTORY_RELAY = "2"
$env:VICTORY_WIDE_BACK = "1"
$env:VICTORY_RELAY_COPY = "1"
$env:VICTORY_CARD_STEPS = "2"
$env:VICTORY_SHOW_AFTER = "1"
$env:VICTORY_JOIN_PARTS = "8"
$env:VICTORY_UPLOAD_AHEAD = "1"
$env:VICTORY_MAP_LOCK_FINE = "1"
$env:VICTORY_POOL_CAP = "1"
$env:VICTORY_TABLE_MEMO = "1"
$env:VICTORY_TABLE_MEMO_SLOTS = "1"
$env:VICTORY_LIST_HOLD = "1"
$env:VICTORY_HEAP_PARTS = "64"
$env:VICTORY_HEAP_PASS_MAX = "2048"
$env:VICTORY_HEAP_CHANGED_MAX = "2048"
$env:VICTORY_SYNC_IN_PLACE = "1"
$env:VICTORY_SPANS_QUICK = "1"
$env:VICTORY_SYNC_FINE = "1"
$env:VICTORY_HEAP_SYNC_FIRST = "1"
$env:VICTORY_HEAP_SYNC_AT_SUBMIT = "1"
$env:VICTORY_METER_THREAD = "1"
$env:VICTORY_THIN = "1"
$env:VICTORY_THIN_THREADS = "12"
$env:VICTORY_UNDER_THREADS = "6"
$env:VICTORY_LAND_THREADS = "12"
$env:VICTORY_WIDE_THREADS = "10"
$env:VICTORY_PIPELINE_WORKERS = "20"
$env:VICTORY_PIPELINE_LOWEST = "0"
$env:VICTORY_COMPUTE_WAIT_MS = "5000"
$env:VICTORY_COMPUTE_LATE_WAIT_MS = "400"
$env:VICTORY_HELPER_PRIORITY = "1"
$env:VICTORY_WIDE_SPIN = "150"
$env:VICTORY_ASK_ONCE_GUARDS = "1"
$env:VICTORY_REFRESH_STALE = "1"
$env:VICTORY_NARROW_WRITES = "1"
$env:VICTORY_ASK_KEPT_EARLY = "1"
$env:VICTORY_PREPARE_WIDE = "1"
$env:VICTORY_PLACED_ORDER = "1"
$env:VICTORY_AHEAD_SEARCH = "1"
$env:VICTORY_UNDER_FUSED = "1"
$env:VICTORY_WINDOW_COVERED = "1"
$env:VICTORY_BIND_FILTER = "1"
$env:VICTORY_SIGNATURE_LOCAL = "1"
$env:VICTORY_SUBMIT_FRAMES = "2"
$env:VICTORY_CHUNK_FINAL = "0"
$env:VICTORY_GUARD_REST = "8000"
$env:VICTORY_ARM_SPAN = "16"
$env:VICTORY_VIEW_KNOWN = "1"
$env:VICTORY_ASK_QUIET = "0"
$env:VICTORY_UNDER_WRITES_RUNS = "16384"
$env:VICTORY_GUARDS_SPIN = "50"
$env:VICTORY_TITLE_PRIORITIES = "0"

if ($Safe) {
    $env:VICTORY_THIN = "0"
    $env:VICTORY_ASYNC_SUBMIT = "0"
    $env:VICTORY_SOFT_VIEWS = "off"
    Remove-Item Env:VICTORY_DLSS, Env:VICTORY_DLSS_PRESET, Env:VICTORY_FRAMEGEN, Env:VICTORY_FRAMEGEN_X -ErrorAction SilentlyContinue
    $dlssOn = $false
    $fgOn = $false
}

if ($CaptureDir) {
    New-Item -ItemType Directory -Force $CaptureDir | Out-Null
    $env:VICTORY_CAPTURE = $CaptureDir
    if ($CaptureFrames) { $env:VICTORY_CAPTURE_FRAMES = $CaptureFrames }
}

# Ahead-of-time shader cache pre-warm (runs once per build / translation setting)
$rpf = Join-Path $Game "shaders.rpf"
$mark = Join-Path $cacheDir "victory-rtx-shaders-ahead.txt"
$built = Get-Item -LiteralPath $victoryExe
$stamp = "{0}|{1}|pairs={2}|rt={3}" -f $built.Length, $built.LastWriteTimeUtc.Ticks, $env:VICTORY_WAVE_PAIRS_FIRST, $(if ($RayTracing) { "1" } else { "0" })
$have = if (Test-Path -LiteralPath $mark) { Get-Content -LiteralPath $mark -TotalCount 1 } else { "" }
if (-not $NoPrecompile -and $have -ne $stamp) {
    if (Test-Path -LiteralPath $rpf -PathType Leaf) {
        Write-Host "Pre-warming shader cache (~80 s, once per build)..." -ForegroundColor Cyan
        & $victoryExe shaders --jobs 12 $rpf
        if ($LASTEXITCODE -eq 0) {
            Set-Content -LiteralPath $mark -Value $stamp -Encoding utf8
        } else {
            Write-Warning "Shader pre-warm exited with $LASTEXITCODE; shaders will compile on demand."
        }
    }
}
if ($OnlyPrecompile) { exit 0 }

$upscaleDesc = if ($dlssOn) { "DLSS 4 $Dlss (Preset $($DlssPreset.ToUpper()))" } else { "Native (run Get-NVIDIA-DLSS.cmd to enable DLSS 4)" }
$fgDesc = if ($fgOn) { "DLSS 4 FrameGen ${FrameGen}x + Reflex" } else { "Off" }
$lightDesc = if ($RayTracing) { "Native BVH Ray Tracing" } else { "Spotless GI (Ambient 0.85 + Indoor Fog/Eye Guard + Clean Shadows)" }

Write-Host "========================================================================" -ForegroundColor Cyan
Write-Host "  VIctory-RTX - NVIDIA RTX Edition (Clean Shadows + DLSS 4 + PC Controls)" -ForegroundColor Cyan
Write-Host "========================================================================" -ForegroundColor Cyan
Write-Host "  Runtime  : $victoryExe"
Write-Host "  Profile  : $Console ($Res) | MipDrop: $MipDrop | TitleFPS: $TitleFps | MaxDt: ${MaxDtMs}ms"
Write-Host "  Upscale  : $upscaleDesc | FrameGen: $fgDesc"
Write-Host "  Lighting : $lightDesc"
Write-Host "  Cache    : $cacheDir"
Write-Host "  Saves    : $dataDir"
Write-Host "------------------------------------------------------------------------" -ForegroundColor DarkGray
Write-Host "  PC Keyboard & Mouse Controls (Auto English IME):" -ForegroundColor Yellow
Write-Host "    Mouse        = Camera (F4 / Right Alt = unlock cursor; click to lock)"
Write-Host "    W A S D      = Move (CapsLock = toggle Walk)"
Write-Host "    LShift/Enter = Sprint / Confirm (A)   |  Space      = Jump / Climb (X)"
Write-Host "    E            = Interact (D-Right)     |  F          = Enter/Exit Vehicle (Y)"
Write-Host "    R / Bksp     = Reload / Back (B)      |  Q / MB5    = Cover (RB)"
Write-Host "    Tab / MB4    = Weapon Wheel (LB)      |  LCtrl      = Crouch / Stealth (L3)"
Write-Host "    LMB / RMB    = Fire (RT) / Aim (LT)   |  C / MMB    = Look Behind (R3)"
Write-Host "    V            = Camera (View)          |  LAlt / Z   = Char Wheel / Minimap"
Write-Host "    F2           = Toggle Drive Mode      |  Esc / M / P= Pause Menu (Start)"
Write-Host "========================================================================" -ForegroundColor Cyan

$argsList = @("run", $Exe, "--execute", "--console", $Console)
Push-Location $root
try {
    $ErrorActionPreference = "Continue"
    $proc = Start-Process -FilePath $victoryExe -ArgumentList $argsList -WorkingDirectory $root -NoNewWindow -PassThru
    Start-Sleep -Seconds 2
    try { $proc.PriorityClass = "High" } catch {}
    $proc.WaitForExit()
    $rc = $proc.ExitCode
} finally {
    Pop-Location
}
Write-Host "`n=== VIctory-RTX exited with code $rc ===" -ForegroundColor Yellow
exit $rc
