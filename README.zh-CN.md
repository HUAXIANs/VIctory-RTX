<h1 align="center">VIctory-RTX</h1>

<p align="center">
  面向 <b>NVIDIA RTX</b> 显卡深度调优的 <a href="https://github.com/Marvisak/VIctory">VIctory</a> 开源增强分支。<br>
  零方块逐像素阴影 · 干净室内光照与反射 · 原生 DLSS 4 + 多帧生成（2x–6x）· 真 1.0x 实时速度 · 纯正 PC 键鼠操控
</p>

<p align="center">
  <a href="https://github.com/HUAXIANs/VIctory-RTX/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/HUAXIANs/VIctory-RTX?color=2ea44f&label=release"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078d4">
  <img alt="GPU" src="https://img.shields.io/badge/GPU-NVIDIA%20RTX%20(D3D12%20SM6.6)-76b900">
  <a href="LICENSE"><img alt="License GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <b>简体中文</b>
</p>

> **本仓库及 Release 发布包不包含任何游戏本体文件、代码、存档或 NVIDIA 专有 DLL。**
> 你需要自行提供合法获取的 Xbox Series 游戏文件目录（包含 `game_scarlett_master.exe`）。运行 `Get-NVIDIA-DLSS.cmd` 时，脚本会直接从 NVIDIA 官方 GitHub 下载 Streamline / DLSS 运行时组件。本项目遵循 **GPL-3.0-or-later** 开源协议，资产红线见 [docs/asset-policy.md](docs/asset-policy.md)。

---

## 快速上手（预编译便携版）

1. 前往 [Releases 页面](https://github.com/HUAXIANs/VIctory-RTX/releases/latest) 下载 **`VIctory-RTX-v1.0.0-win64.zip`** 并解压到游戏目录**之外**的任意位置。
2. *（推荐，RTX 显卡开启 DLSS 4 与帧生成）* 双击运行一次 **`Get-NVIDIA-DLSS.cmd`**，自动从 NVIDIA 官方 GitHub（`github.com/NVIDIA-RTX/Streamline`）下载 Streamline `v2.14.16`（约 70 MB）到 `nvidia-sdk\Streamline\bin\x64`。
3. 将你的游戏目录（包含 `game_scarlett_master.exe` 的文件夹）直接拖拽到 **`Play-NVIDIA.cmd`** 上，或双击 `Play-NVIDIA.cmd` 后粘贴游戏目录路径。
   - 目录路径会自动记录到本地 `game-folder.txt`（已 git-ignore），以后直接双击即可启动。
   - 首次启动会自动预热约 25,689 个着色器（12 核约 80 秒）到 `%LOCALAPPDATA%\victory-rtx\cache`，彻底消除开局卡顿和缺模型。
   - 存档独立保存在 `%LOCALAPPDATA%\victory-rtx\data`，与游戏目录和源码目录完全隔离。

### 常用启动参数

```powershell
# 默认配置：Series X、2560x1440、DLSS 4 Quality（Preset K）、帧生成 2x
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -Game "D:\Games\MyDump"

# RTX 50 系列开启 4x 多帧生成
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -FrameGen 4

# 8 GB 显存 RTX 显卡（降 1 级顶层贴图 Mip 防爆显存）
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -Console series-s -MipDrop 1

# 关闭帧生成（纯原生渲染）
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -FrameGen 0

# 开启原生 BVH 光线追踪（实验性，CPU/GPU 开销更高）
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -RayTracing

# 安全兼容模式回退
powershell -ExecutionPolicy Bypass -File .\scripts\play-nvidia.ps1 -Safe
```

---

## 核心画质与性能修复

本项目整合了 `Marvisak/VIctory`、`trustno1-coder/VIctory-NVIDIA`、`fxceless/victory-fork`、`Yaekai/victory-scarlett-3070`、`Op-lite/victory-scarlett`、`codec-d/cool_fox`、`crossducking/RAZDA4A-XEN` 的核心成果，并针对 NVIDIA RTX 实机开放世界场景完成了以下关键修复：

### 画质缺陷根治
- **彻底根除 16×16 俄罗斯方块阴影（`pipeline/library.rs`、`compose.rs`）**：
  - 将 `VICTORY_SAMPLERS_MADE=1` 设为默认策略，禁止从 `host-pipelines.bin` 复用可能错位的静态采样器管线（此前静态采样器表索引错位会导致 `CS_ShadowRenderTiledCascades*` 的阴影比较采样器被当成普通采样器采样，在人物背部、栏杆与甲板上产生整块 16×16 黑白锯齿方块）。
  - 将确定性静态采样器预注册（`static-samplers.bin` v2）升级为完整 13 字描述符（含 `ShaderRegister` / `RegisterSpace` / `ShaderVisibility`），并在 `compose.rs` 创建根签名前同步注册其静态采样器（合入 `fxceless 9e90746`），确保第二次启动起直接命中 NVIDIA 驱动磁盘缓存且阴影零错乱。
- **Wave32 / Wave64 精确着色器翻译（`victory-shader/src/emit/lower.rs`、`shader_cache.rs`）**：
  - 默认启用 `VICTORY_WAVE_PAIRS_FIRST=1`，将 36 个 Wave64 计算着色器（含阴影掩码、时域解析、辐照度缓存、光源聚类与散射聚集）从近似半波模式切回精确配对 Wave64 模式。
  - 合入 `halves` 模式主机/主机台泳道位修复（`c1d8179`）与 RDNA2 `ds_bpermute_b32` 32 泳道半波回绕 + `waveActiveBallot` 活跃源泳道保护（PR `#1019` / `fxceless b1d777a`）。
  - 将 `VICTORY_WAVE_PAIRS_FIRST` / `VICTORY_WAVE_PAIRS` 纳入着色器缓存键，并清除了缓存键字面 NUL 字节。
- **室内蓝雾、发光双眼与闪烁防护（`ambient.rs`）**：
  - 在 `raise`、`clear_air` 以及不透明（`MISS_OPAQUE`）与透明（`MISS_ALPHA`）反射层全面引入 4×4 深度格几何室内判定（`geom_indoor`）。
  - 阻断无 BVH 状态下室外蓝天盒光线渗入密闭室内房间（浴室/衣柜/室内场景），压制室内多帧蓝光反馈循环，并将室内眼球/镜面反射亮度约束在自然 HDR 室内区间，同时保持室外背阴墙面自然通透的漫反射亮度。
  - 无 BVH 时排除未遮挡室内局部雾混叠着色器（`CS_FogVolumeMixer`，`9381f54ec01b7adb`）与 Wave32 水面黑块着色器（`5dc3b25986622949,6f225b641c5b0708`）。
- **NVIDIA 宽间接调度支持（`indirect.rs`）**：
  - 对 NVIDIA 显卡（`0x10DE`）放开超过 65,535 组的间接计算调度限制，防止 1440p/4K 画面底部瓦片截断。

### 性能与手感优化
- **真 1.0x 实时仿真速度（8–59 FPS）**：解锁游戏内部帧率至 59 Hz（避开 60+ Hz 触发 0.5x 半速慢动作的机制），并将 66.67 ms（15 FPS）步长截断抬高至 125 ms（8 FPS 下限）。
- **12 GB 显存零损预算与并行薄命令表管线**：保留 174 MB 常量/蒙皮堆在 GDDR7 显存中（`CARD_BUFFERS_MB` + ReBAR `WINDOWS_BAR_MB`），配合 `VICTORY_THIN=1` 多线程录表与 `VICTORY_SOFT_VIEWS=copies`，实机管线编译 0 失败、0 挂起。
- **纯正 PC GTA 键鼠操控**：原生鼠标视角（`F4` / 右 Alt 解锁鼠标）、启动自动切换英文输入法、单位圆 WASD 移动及独立 `F2` 驾驶模式。

---

## 实机测试数据

测试环境：**Windows 11 x64 · 32 GB 内存 · NVIDIA GeForce RTX 5070 Ti Laptop GPU 12 GB (GDDR7)**，**Xbox Series X 配置**，**2560×1440 SDR**，**DLSS 4 Quality（Preset K）**，**Keys 安全屋开放世界场景（约 6,500 draws/帧）**：

| 指标 | 实测结果 |
|---|---|
| 全量着色器预热（`shaders.rpf`，12 线程） | **25,689 个已缓存**，耗时 **79 秒**（0 个 Wave64 翻译失败） |
| 开放世界管线失败 / 挂起数 | **0 失败**，**0 挂起**（1,931 个静态采样器管线全部就绪） |
| 原生基础帧率（diag 诊断版，6,546 draws） | **14.4–15.9 FPS**（约 63–70 ms/帧） |
| 开启 DLSS 4 FG 2x 输出帧率 | **约 30–32 FPS**（`status 0x0`，Reflex 生效） |
| 开启 DLSS 4 MFG 4x 输出帧率（RTX 50） | **约 55–64 FPS**（`status 0x0`，Reflex 生效） |
| 16×16 俄罗斯方块阴影异常 | **0 处**（人物、栏杆、甲板、玻璃门逐像素平滑阴影） |

---

## PC 键鼠操作一览

| 按键 | 功能 |
|---|---|
| **鼠标移动** | 转动视角（`F4` 或 `右 Alt` 解锁光标，点击窗口重新锁定） |
| **W / A / S / D** | 移动（`CapsLock` 切换步行/跑步） |
| **左 Shift / Enter** | 冲刺 / 确认（`A`） |
| **Space** | 跳跃 / 攀爬（`X`） |
| **E** | 交互（十字键右） |
| **F** | 上车 / 下车（`Y`） |
| **R / Backspace** | 换弹 / 返回（`B`） |
| **Q / 鼠标侧键 5** | 掩体（`RB`） |
| **Tab / 鼠标侧键 4** | 武器轮盘（`LB`） |
| **左 Ctrl** | 下蹲 / 潜行（`L3`） |
| **左键 / 右键** | 开火（`RT`）/ 瞄准（`LT`） |
| **C / 鼠标中键** | 向后看（`R3`） |
| **V** | 切换视角（`View`） |
| **左 Alt / Z** | 角色轮盘 / 放大地图（十字键下） |
| **T / G / H / B** | 手机 / 投掷 / 车灯 / 特殊能力 |
| **F2** | 切换驾驶模式（`W` 油门、`S` 刹车、`Space` 手刹、`E` 鸣笛、`X` 车内低头、`Q` 电台） |
| **Esc / M / P** | 暂停菜单（`Start`） |

---

## 从源码编译

需要安装 [Rust](https://rustup.rs)（`1.88+`）与 Visual Studio C++ 生成工具（含 Windows SDK）：

```powershell
git clone https://github.com/HUAXIANs/VIctory-RTX.git
cd VIctory-RTX

# 编译发布版
cargo build --release -p victory

# （可选）编译诊断版（支持截图抓取与 Pass 耗时分析）
cargo build --profile diag --features diagnostics -p victory

# 校验资产安全策略与核心单元测试
cargo run --release -p xtask -- policy
cargo test --release -p victory-shader --lib
cargo test --release -p victory-gpu --lib ambient::tests
cargo test --release -p victory-gpu --lib pipeline::library::tests
```

---

## 致谢与开源协议

本项目遵循 **GNU General Public License v3.0 or later（[LICENSE](LICENSE)）** 开源。

衷心致谢所有上游社区贡献者：
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory)
- [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)
- [fxceless/victory-fork](https://github.com/fxceless/victory-fork)
- [Yaekai/victory-scarlett-3070](https://github.com/Yaekai/victory-scarlett-3070)、[Op-lite/victory-scarlett](https://github.com/Op-lite/victory-scarlett)、[codec-d/cool_fox](https://github.com/codec-d/cool_fox)、[crossducking/RAZDA4A-XEN](https://github.com/crossducking/RAZDA4A-XEN)
