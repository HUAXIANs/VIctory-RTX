# VIctory-RTX v2.0.0（中文说明）

> **[English README](README.md)** · 本仓库**不包含任何游戏文件、密钥或 NVIDIA/AMD 专有 DLL**，所有代码遵循 GPL-3.0-or-later 开源协议，完整保留上游提交历史与作者署名。

**VIctory-RTX v2.0.0** 基于全网生态主线 **[trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)**（`5fabb46e`，累计合入 801 个社区 PR）重构升级，并在其之上整合了 4 项截至 2026-12-02 的跨仓库实测突破，针对 NVIDIA RTX（实测 RTX 5070 Ti）室内画质稳定性与重光照性能做深度打磨：

## v2.0.0 核心升级

1. **彻底根治室内蓝雾频闪、人物发虚与眼睛冒蓝光（实机验证 0 闪烁）**
   - **`VICTORY_AMBIENT_AIR_PROBES=4`**（移植自 [ZigZagBoi1/ScarlettPort](https://github.com/ZigZagBoi1/ScarlettPort) `#843`，作者 `letstalkaboutdune`）：在 `CS_ShadeAlpha` 源头对 3D 空气探针体积按室内均值封顶，根治无光追时空气采样天空导致的室内蓝/橙白纱与频闪。
   - **镜面与天空按游戏逻辑帧同步**（移植自 `ScarlettPort` `#839`）：在 `VICTORY_THIN=1` 多线程录制下按游戏自身帧号绑定镜面遮罩与天空，消除错帧闪光。
   - **`VICTORY_AMBIENT_CLEAN=1`**（移植自 [DoubleGhosty/cool_fox](https://github.com/DoubleGhosty/cool_fox) `#151`，作者 `NoLogicAlan`）：近表面（`< 100 m`）直接采用平滑估算光照，根治 `CS_ScreenProbes_TemporalResolve` 残留 16×16 探针块导致的人物面部、眼睛与发丝异常发光/马赛克；同时默认配合单次反弹（`VICTORY_AMBIENT_ONCE=1`）与色度脏点清理（`VICTORY_AMBIENT_CHROMA_SCRUB=1`）。
   - 以上开关均已集成到游戏内 **F1** 抗锯齿设置菜单（`AIR PROBE VEIL CAP`、`CLEAN INDOOR PROBES`）及单文件 `victory.exe` 默认配置。
2. **NVIDIA 重光照着色器提速（`VICTORY_HOST_FLOAT`）**
   - 移植自 [readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound)（`9b11fac5`）：将主机 `v_max`/`v_min`/`v_med3`/`v_mul_legacy` 在 NVIDIA 显卡上直接降级为精确的宿主原生浮点指令（`FMax`/`FMin` 等），显著降低重光照计算着色器耗时。
3. **完整继承 `VIctory-NVIDIA` 旗舰能力**
   - **DXR 1.1 硬件光追**（F1 菜单 `HARDWARE RAY TRACING` / `VICTORY_HW_RT=1`）与提速版软件光追。
   - **DLSS 超分 + DLSS 帧生成（RTX 40 最高 2x，RTX 50 最高 6x）+ AMD FSR 3 补帧（RTX 20/30 可用）**。
   - **Segoe UI / Consolas 抗锯齿 F1 菜单 + 精简 F3 监控面板 + F2 瓶颈顾问**。
   - **393,216 动态描述符槽位**、纹理槽位释放竞态修复（#3750）、阴影射线白点网格修复（#3874）、Windows 10 Agility SDK 自动拉取、`mods/` DLL 加载器与存档导入/导出。

## 快速上手

### 方式一：单文件 `victory.exe`（最简单）
1. 从本仓库 [Releases](https://github.com/HUAXIANs/VIctory-RTX/releases/latest) 下载 `VIctory-RTX-v2.0.0-win64.zip` 并解压。
2. 将 `victory.exe` 放到你自己合法拥有的 Xbox Series `1.0.2.1` 游戏目录（与 `game_scarlett_master.exe` 同级）。
3. 双击 `victory.exe` 启动（首次运行会询问是否从 NVIDIA 官方 GitHub 下载约 70 MB 的 Streamline DLSS 文件）。
4. 进游戏后按 **F1** 打开设置菜单，**F3** 开关性能监控面板，**F2** 开关瓶颈提示。

### 方式二：脚本启动器
```powershell
.\Get-NVIDIA-DLSS.cmd
.\scripts\play-nvidia.ps1 -Exe "E:\path\to\game_scarlett_master.exe" -Dlss quality -FrameGen -FrameGenX 2
```

## 源码编译
需要 Rust（仓库 `rust-toolchain.toml` 自动锁定 `1.98.1`）与 Visual Studio 2022 C++ 生成工具：
```powershell
cargo build --release -p victory
cargo run --release -p xtask -- policy
```

## 开源致谢（GPL-3.0-or-later）
- [Marvisak/VIctory](https://github.com/Marvisak/VIctory) — 原始 Xbox Series 兼容层与着色器重编译器
- [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA) — NVIDIA 主线基底（801 个社区 PR、DXR 1.1、抗锯齿 F1/F3 界面、DLSS/FSR 补帧）
- [readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound) — NVIDIA 原生浮点降级 `VICTORY_HOST_FLOAT`
- [ZigZagBoi1/ScarlettPort](https://github.com/ZigZagBoi1/ScarlettPort)（`letstalkaboutdune`）— `#843` 空气探针封顶与 `#839` 镜面帧同步
- [DoubleGhosty/cool_fox](https://github.com/DoubleGhosty/cool_fox)（`NoLogicAlan`）— `#151` 近表面干净探针与限幅
