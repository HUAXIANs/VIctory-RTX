# VIctory-RTX v3.0.0（中文说明）

> **[English README](README.md)** · **[最新 Release 下载](https://github.com/HUAXIANs/VIctory-RTX/releases/latest)** · 本仓库**不包含任何游戏文件、密钥或 NVIDIA/AMD 专有 DLL**，所有代码遵循 GPL-3.0-or-later 开源协议，完整保留上游提交与作者署名。

**VIctory-RTX v3.0.0** 全面换底至截至 **2026-12-03** 的 Windows NVIDIA 生态旗舰续作 **`Darner`**（`9ad92827`，`VIctory-NVIDIA` 官方续作 `v2026.12.02.02` + 后续 ~45 个 PR 至 CodeFloe `#380`，较 v2.0.0 前进 **385 个提交**），并在其上融合了 **6 项 `Darner` 尚未包含的社区实测突破**（来自 `ScarlettPort`、`cool_fox`、`Androtim/MiniVI`）：

## v3.0.0 核心升级

### 1. 完整吸收 `Darner`（`v2026.12.02.02+`）核心性能与光追飞跃
- **原生渲染提速 +15–18%**：默认启用 GPU-twin 图形堆（`DARNER_HEAP_TWIN=1`）、256 字节常量对齐（`DARNER_CBV_ALIGN=1`）、热点写监视（`DARNER_WRITE_SITES=auto`）、索引化缓冲查找（`DARNER_FIND_INDEX=1`）、关闭高开销采样原子标记（`DARNER_SAMPLED_MARKS=0`）、全套原生浮点降级（`DARNER_RDNA_FLOAT=15`）及跳过 GPU 只读区每帧回拷（`DARNER_GPU_RO_SKIP=1`）。
- **直省 ~2.8 GB 虚拟提交内存 & ~2 GB 共享显存**：默认启用 `DARNER_PAGE_BUFFERS=3` + `DARNER_SHARED_PRESSURE=1`，显著缓解 16–32 GB 宿主机页面文件吃紧与 OOM 闪退。
- **DXR 1.1 硬件光追提速 2.3 倍 + 画面修复**：默认关闭常驻 DRED 崩溃追踪（RTX 2080 Ti 光追实测 `7.7 → 18.2 fps`）；修复延迟 BLAS 构建读到复用内存导致的「凭空巨型黑墙/阴影闪烁」，默认启用 `DARNER_WC_NO_BACK_RT=1` 修复动画角色服装与皮肤拉丝爆炸；提供 `DARNER_HW_RT_TLAS_FRESH=1` 每帧独立 TLAS 缓冲测试开关。
- **启动稳定性与反射画质修复**：默认启用 `DARNER_DLSS_WINDOW_HOLD=1`（阻止 DLSS/CUDA 启动时在游戏地址窗口内抢占 56 GB 虚拟地址导致堆分配失败）；精确翻译两套 wide-wave 时间解析着色器修复镀铬/湿地反射拖影且避免手机与玻璃发白；内置完整存档防坏档保护（CodeFloe `#341`）与独立着色器预编译窗口。
- **100% 兼容旧版配置**：`darner.exe` 启动时自动识别所有旧 `VICTORY_*` 环境变量与 `victory-settings.txt`。

### 2. 完整保留并升级「零室内频闪」照明栈（默认开启）
- **`DARNER_AMBIENT_AIR_PROBES=4`**（移植自 `ZigZagBoi1/ScarlettPort #843`，作者 `letstalkaboutdune`）：在 `CS_ShadeAlpha` 源头对 3D 空气探针体积按室内均值封顶，并协同 `Darner` PR `#139` 的未就绪保护，彻底杜绝无光追时的室内蓝/橙雾屏闪。
- **`DARNER_AMBIENT_CLEAN=1`**（移植自 `DoubleGhosty/cool_fox #151`，作者 `NoLogicAlan`）：近表面（`< 100 m`）直接采用平滑估算光照并限幅，根治人物面部发虚与眼睛冒蓝光；默认同步开启 `DARNER_AMBIENT_ONCE=1` 与 `DARNER_AMBIENT_CHROMA_SCRUB=1`。
- **镜面与天空按游戏逻辑帧同步**（移植自 `ScarlettPort #839`）：在 `DARNER_THIN=1` 多线程录制下按游戏自身帧号绑定镜面遮罩与天空，消除错帧闪光。
- 以上开关均集成在游戏内 **F1** 抗锯齿菜单（`LIGHTING` 页：`AIR PROBE VEIL CAP`、`CLEAN INDOOR PROBES`）。

### 3. 吸收 2026-12-03 社区最新稳健性与着色器优化（`Androtim/MiniVI`）
- **光追 BLAS Refit 已提交校验（`MiniVI #382`）**：限制动态 BLAS Refit 只能以已提交至 GPU 的 `self.shown` 加速结构为源（严格遵守 `as_map -> shown` 锁序），防止多线程并发录制时引用未构建 BLAS 触发显卡掉驱动。
- **描述符堆销毁清理（`MiniVI #376`）**：为 `HostHeap` 增加 `Drop` 清理 `PENDING_LIST_FLIPS` / `FLIPS` / `NEW_PENDING`，防止长时游戏释放堆后残留引用或地址复写错位。
- **DXIL Bitcode `f32` PHI 提升（`MiniVI #311`）**：在着色器 IR 优化循环中新增最大不动点 `promote_float_phis` 通道，消除循环内冗余的 `f32 ↔ i32` 位转换 PHI 网。

## 快速上手

### 方式一：单文件 `darner.exe`（推荐）
1. 从本仓库 [Releases](https://github.com/HUAXIANs/VIctory-RTX/releases/latest) 下载 `VIctory-RTX-v3.0.0-win64.zip` 并解压。
2. 将 `darner.exe` 放到你自己合法拥有的 Xbox Series `1.0.2.1` 游戏目录（与 `game_scarlett_master.exe` 同级）。
3. 双击 `darner.exe` 启动（首次运行可按提示自动从 NVIDIA 官方 GitHub 下载约 70 MB 的 Streamline DLSS / MFG 组件；原有 `VICTORY_*` 配置和存档自动继承）。
4. 进游戏后按 **F1** 打开设置菜单，**F3** 开关精简性能面板，**F2** 开关瓶颈提示。

### 方式二：脚本启动器
```powershell
.\Get-NVIDIA-DLSS.cmd
.\scripts\play-nvidia.ps1 -Exe "E:\path\to\game_scarlett_master.exe" -Dlss quality -FrameGen -FrameGenX 2
```

## 源码编译
需要 Rust（仓库 `rust-toolchain.toml` 自动锁定 `1.98.1`）与 Visual Studio 2022 C++ 生成工具：
```powershell
cargo build --release -p darner
cargo run --release --manifest-path xtask/Cargo.toml -- policy
```

## 开源致谢（GPL-3.0-or-later）
- **Marvisak / VIctory** — 原始 Xbox Series 兼容层与着色器重编译器
- **TrustNo1-Coder / Darner (原 VIctory-NVIDIA)** — Windows NVIDIA 主线基底（`v2026.12.02.02+`、GPU-twin 堆、Page Buffers Mode 3、DXR 1.1 去 DRED 提速、DLSS 地址窗口保护、抗锯齿 F1/F3 界面）
- **[Androtim/MiniVI](https://github.com/Androtim/MiniVI)** — `#382` 光追 BLAS Refit 防崩、`#376` `HostHeap::drop` 队列清理、`#311` DXIL Bitcode `f32` PHI 提升
- **ZigZagBoi1 / ScarlettPort (`letstalkaboutdune`)** — `#843` 空气探针封顶与 `#839` 镜面逻辑帧同步
- **[DoubleGhosty/cool_fox](https://github.com/DoubleGhosty/cool_fox) (`NoLogicAlan`)** — `#151` 近表面洁净探针与限幅
- **[readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound)** — GPU 只读跳回拷与原生浮点降级思路
