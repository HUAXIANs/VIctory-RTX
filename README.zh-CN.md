# VIctory-RTX v4.2.1（中文说明）

> **[English README](README.md)** · **[最新 Release 下载](https://github.com/HUAXIANs/VIctory-RTX/releases/latest)** · 本仓库**不包含任何游戏文件、密钥、提取名称表或 NVIDIA/AMD 专有 DLL**，所有代码遵循 GPL-3.0-or-later 开源协议，完整保留上游提交与作者署名。

**VIctory-RTX v4.2.1** 在 `v4.1.4` 零闪退/低显存/无瑕画质基线上，**原生内置 100% 全汉化、全功能可执行的 PC 端「GTA VI 全功能修改器（Americas Menu）」**（完整移植自 PS5 `Americas Menu v0.1.100`，原生集成进 `darner.exe`，无需任何第三方注入器或主机加载器）：

## v4.2.1 完整修复与全面汉化：原生 PC 端 GTA VI 全功能修改器（`F4` / `R3 + 方向键右`）

- **100% 全面汉化（中英一键热切换 `L`）**：
  - 全部 11 大功能分类、子菜单、开关、步进器、底部状态提示（50+ 条双语 Toast）、顶栏遥测（`坐标` / `通缉` / `现金` / `行人` / `载具`）、26 个地标分类、35 种天气名称、改装件与武器/物品分类标签、衣柜 `[身体]`/`[按回车脱除]` 标识均完成全中文汉化。
  - 键盘按 **`F4`**、手柄按 **`R3 + 方向键右`** 随时呼出/收起半透明 D3D12 原生叠加面板（SDR 与 HDR PQ 均清晰可读）；支持方向键 / 手柄十字键 / 鼠标点击，按 **`/`** 或 **`Tab`** 搜索过滤或输入名称/哈希，按 **`L`** 切换简体中文 / English，设置 `DARNER_TRAINER=0` 可彻底关闭。
- **全功能逐项底层实证修复（Xbox Series `v1.0.2.1` 反汇编精确校准，零失效项）**：
  1. **金钱管理（彻底修复写入失效）**：直接遍历角色 `CInventory` SwissTable 背包定位现金条目并直写 `[item + 0x18]` 余额（支持无现金栈时自动经交易门创建），同时提供「装满钱包（`$20,000`）」、「`+$1,000` / `+$5,000` / `+$10,000` / `+$100,000` / `+$1,000,000`（直写突破上限）」与「清空现金（`$0`）」，写入后实时回读校验。
  2. **武器与物品（彻底修复离线无法发放）**：在调用 `give_item_core (+0x4dd290)` 期间临时解锁并无条件还原 Xbox 4 槽位交易门（`+0xabb6920`，步长 `0xc58`），并配备 `0xc0000001` 主人 ID 回调回退（`buf1[+0x50/+0x58/+0x60]`），全物品列表支持分类标签与 `1x/5x/10x` 批量发放。
  3. **衣柜与脱衣（完整移植 PS5 Naked / 单件脱除）**：修正 `get_ped_comp7 (+0x50a16e0)` 与内联分块数组布局（`+0x168`），完整接入 Xbox 异步外观构建管线（`+0x1ad8d40` → `+0x1ad8e10` → `+0x1ad8ab0` → `+0x27993d0` → `+0x27782f0` → `+0x27724c0`），支持 **一键脱光自己**、**一键脱光最近行人（50 米内）**、以及读取穿戴列表后 **按回车单件脱除**。
  4. **载具改装店（完整接入实车 LookSet 展开）**：通过 `get_veh_look_comp (+0x4e68150)` 读取当前载具 `LookSet` 哈希，查询 `g_VehLookSetDB (+0xa922f20)` 并调用引擎 `ExpandLookSet (+0x32ec820)` / `rage_free (+0x4d9c130)` + `g_VehRecipeDB (+0xab83eb8)` 实时枚举兼容改装件，支持单项开关与一键性能/全套拉满。
  5. **角色模型替换（支持全 3,727 模型 + NPC 刷出 + 分身）**：新增 **露西亚 / 杰森 / 曼迪** 一键切换、**克隆自己（分身 NPC）** 与 **「作为 NPC 刷出」** 开关，底层接入异步 `REQUEST_MODEL` + `CREATE_PED (0xb6c9bc961ebc05dd)`，无需附近已有对应行人即可任意变身或刷出 NPC。
  6. **趣味娱乐（真实爆炸 + 真实击倒/删除）**：接入 `ADD_OWNED_EXPLOSION (0x9b2b2fe927b56e85)`（支持 `0–70` 号爆炸类型步进）实现前方真实爆炸、全载具引爆与流星火雨；接入 `get_ped_health_comp (+0x50dbe50)` + `set_ped_health (+0x1971180)` 真实击倒周围行人；接入 `delete_entity (+0x9ea7e0)` 精准删除附近载具与行人。
  7. **玩家 / 载具 / 传送 / 世界全项完善**：补齐无敌/载具无敌/密度倍率关闭时的干净还原，新增一键回满体力，26 类地标与 35 种天气全中文映射，自定义坐标持久化至 `%LOCALAPPDATA%\darner\locations.txt`。
- **合规与外部预设**：仓库内**零游戏名称表**，全部引擎原生函数与天气/改装数据库均在运行时动态解析；用户可在仓库外 `%LOCALAPPDATA%\darner\americas_presets.json` 放置自备预设清单（自动加载）。

---

## v4.1.4 核心突破（含 v4.1.1–v4.1.3 累计改进，全部保留）

### 1. 彻底解决开放世界开车闪退
- **批次剔除着色器硬件下界保护（`DARNER_CULL_FLOOR_MB=16`，移植自 SandBar `09909814` / ReVIctory `c8e29fa7`）**：在 4 个开放世界剔除计算着色器（`CS_Prop_BatchCull`、`CS_Prop_BatchNoCull`、`CS_Tree_BatchCull`、`CS_Tree_BatchCull_ImposterOnly`）的 1,546 处堆写/原子操作注入硬件级 lane guard（`byte >= 16 MiB`），彻底拦截开车高速流式加载时原子越界破坏 174 MB 堆头引发的静默闪退。
- **空 BLAS 堆后台异步释放（`hwrt.rs`）与上游稳定性回溯**：移植 Darner PR #318（16/32 MiB 尺寸分级 BLAS 堆 + 空堆回收并通过 `release_aside` 异步释放）、PR #52、PR #341、PR #334、PR #274、PR #225 及 SandBar 后台释放/退避补丁。

### 2. 零渲染瑕疵（纯原生 HWRT + 锐利树叶边缘 + 零夜空黑洞）
- **夜空/高光 NaN 黑洞清零（`v4.1.1`，`DARNER_NAN_SCRUB=1`）**：完善 `scrub_nan_value`/`scrub_nan_stored`/`scrub_nan_bits`，移植 `DARNER_QUAD_HELPERS`（PR #466）、PR #347 体积 `image_store` 掩码、`same_as_done` 导出、HWRT 并发 TLAS 竞态修复（PR #279）、`DARNER_HW_RT_REFIT=0` 默认值与 `NIS_Scaler` 负值钳制。
- **树叶/花草边缘虚化与闪烁根治（`v4.1.2`–`v4.1.4`）**：默认启用 `DARNER_DLSS_PLANES_ORDER`（正确传递 `near=0.05, far=10000` 深度平面），并移除误触发 DLSS 历史重置的帧间隔启发式；HWRT 模式下保持 100% 纯原生光追与原生全分辨率（`Full`）纹理，不降画质。

### 3. 完整 `10.91 GB` 显存容量 + 不降画质下显存占用直降 `3.47 GB`（`100% → 68.2%`）
- **零人为预算锁**：不设 `DARNER_VRAM_BUDGET_MB`，完整释放 Windows DXGI 本地显存预算 **`10.91 GB`（11,176 MiB）**。
- **不降画质立体压显存**：采用稳态 `DARNER_TEX_PARK=1`（溢出纹理整张原分辨率停放在 64 GB 系统内存，零降 Mip、零撕裂）+ `DARNER_SPARE_BLOCKS=2` + `DARNER_POOL_TRIM=1` + PR #318 分级 BLAS 堆 + 可调 `DARNER_HW_RT_LEASE_SPARE_MB=64`（闲置光追租借池 `222 MB → 52 MB`，纹理块浪费 `362–813 MB → 1 MB`）。
- **RTX 5070 Ti 12 GB 开放世界实测（1440p HDR + 纯原生 HWRT + DLSS 平衡 + 4x 帧生成 + 原生满纹理）**：DXGI 显存占用 **均值 `7.15 GB` / 峰值 `7.44 GB` / 总容量 `10.91 GB`（`68.2%`，余量 `3.47 GB`）**，`0` 纹理驱逐、`0` 上传拒绝、`0` BLAS 驱逐、`0` 崩溃。

---

## v4.1.0 核心基线（全部保留）

### 1. 完整恢复 `v3.1.0` 无瑕画质（零黑方块、零天空接缝、满级清晰贴图、零闪烁）
- **恢复 32-lane NVIDIA 分块阴影与毛发阴影折叠（`crates/darner-shader/src/emit/mod.rs`）**：将 `UNFOLDED_BY_DEFAULT` 还原为 `&["lightAtlas"]`，解决上游 PR #76 展开 `CS_ShadowRenderTiled*` 与 `CS_GenerateShadowMasks_HairOnly` 在无硬件光追的 NVIDIA 显卡上导致的地面 16×16 黑色阴影方块、天空斜线断层与毛发阴影异常。
- **Windows 稀疏临时文件承载物理页 + 满血 6,236 MiB 流式纹理堆（`crates/darner-hle/src/modules/xmem.rs`，`DARNER_XMEM_PAGE_FILES=1`）**：物理页不再占用 Windows 分页提交，彻底告别 `0x8007000E` OOM 的同时，无需再把 Series X 流式纹理堆压缩到 `2048 MiB`，全面恢复衣服、木纹、墙漆、植被的满级 Mip-0 锐利细节。
- **恢复安全默认项（`ambient.rs`、`descriptor/host.rs`、`host/rec.rs`、`play.rs`）**：`DARNER_AMBIENT_CELL_FOLLOW=1.0`（消除转镜头时 64×36 屏幕空间 GI 拖影）、`DARNER_AMBIENT_ALPHA=0`、默认不透明 `0x80` 占位纹理（防止透明/镂空贴图流式加载瞬间穿洞）、`DARNER_JOIN_BARRIERS` 改为显式开启（默认关闭，防止隐式丢弃 RT/深度屏障）。

### 2. 全面保留高帧率与零着色器编译卡顿引擎
- **NVIDIA 原生浮点降级（`DARNER_HOST_FLOAT=1`）**：经 2,925 组用例位级精确验证，加速光照与分块着色器。
- **12 GB GDDR7 显存缓冲解锁（`DARNER_CARD_BUFFERS_MB=2600–3200` + `DARNER_CARD_ALL=1`）**：突破默认 512 MiB 上限，把热点顶点/蒙皮/常量缓冲留在 GDDR7（实测原生帧率 **+27%**）。
- **异步音频线程卸载（`DARNER_APU_ASYNC=1` 4 线程 Opus + `DARNER_DSP_ASYNC=1` 2 线程卷积）**、**`NameGate` 精确管线库锁**、**跳过无等待合并切分（`queue/behind.rs`）**、**WC 元数据影子缓冲 + View Heap 禁止创建 Sampler 防护**、**冗余 `Batch::refreshes` 跳过**。
- **分级防卡管线与无限 `DXCache` 配合**：屏幕/GI/计算/角色管线全额等待不丢画，已预热世界管线在 40 ms 窗口内首帧直出，配合 NVIDIA 控制面板全局着色器缓存设为「无限制」，全程移动零编译卡顿。

### 3. RTX 5070 Ti Laptop（12 GB）实机验证数据（Series X 1440p DLSS Balanced + Blackwell MFG 3x）
| 实测指标（重负载 10,000+ draws 户外阳台/码头） | `v4.0.1`（画质异常版） | **`VIctory-RTX v4.1.0`（完整画质版）** | 结论 |
| --- | :---: | :---: | :--- |
| 原生稳态基帧 | `12.99 fps` | **`15.99–17.0 fps`** | **反超 +23%**（MFG 3x 实显 **50–51 fps**，室内/街道 **60+ fps**） |
| 稳态帧时 p50 / p95 / p99 | `71.5 ms` / — | **`58.7–60.9` / `61.8–62.6` / `66.9–70.1 ms`** | 帧时高度平滑 |
| `>100 ms` 尖刺 / 管线等待（`pipe_wait_ms`） | 偶发 / `16.9 ms` | **`0` 次 / `0.00 ms`** | 零编译卡顿 |
| 闪烁与丢帧检测（`DARNER_FLICKER_DETECT=1`） | 黑块 + 糊贴图 | **`flicker=0` / `black=0` / `frozen=0` / `dropped=0`** | 完整恢复 `v3.1.0` 画质 |

---

## v3.1.0 核心改进（全部保留）

### 1. 彻底压制室内镜面与高光刺眼反光（几乎零 GPU 开销，零绿/紫车副作用）
- **高光反射探针清洗 + 限幅（`crates/darner-gpu/src/ambient.rs`）**：在 `reflect_light` 与 `bound_light` 中补齐与漫反射一致的洋红/电蓝/高饱和异常色探针清洗与 `#ifdef CLEAN` 亮度上限（`min(found, 1.5)`），并修复 `without_depth` 仅传 12 个根常量导致 `chroma_scrub` 未送达 `bound_light` 的上游缺陷，彻底根治过去开启 `DARNER_AMBIENT_SPECULAR` 时整车变绿/变紫的问题。
- **消除 `Role::Miss` 每帧 3,318 万次冗余 GPU 循环**：当 `DARNER_AMBIENT` 启用时，反射通道直接复用 `Role::Resolve` 每帧已生成的室内探针 `points`（仍使用当帧精确深度计算法线与反射方向），将 `DARNER_AMBIENT_SPECULAR` 的 GPU 开销从 **`~5.5 ms` 降至 `~0.35 ms`**。
- **开箱默认均衡反光 + F1 实时可调**：默认开启 `DARNER_AMBIENT_SPECULAR=0.55,0.08`、`DARNER_AMBIENT_SPECULAR_BOUND=1` 与 `DARNER_MIRROR_AMBIENT=0.6`，并在 **F1 → LIGHTING** 菜单新增 **`MIRROR BRIGHTNESS`** 与更新后的 **`REFLECTION ESTIMATE`** 选项。

### 2. 全面打通 CPU 瓶颈与稳帧（实机热缓存 A/B 实测）
- **录制线程全链路去全局锁（`Androtim/MiniVI #331` + `DARNER_SHAPE_CACHE=1`）**：引入 128 字节对齐 16 分片可重入 `ReadMostly<T>` 替换 `VIEWS`/`BUFFERS`/`LOOSE` 全局锁、线程本地 `PLACED_SEEN` 缓存（绑定 `HOST_WRITTEN_GEN` 代号，确保角色妆容/胡须烘焙零脏读），并默认开启 `DARNER_SHAPE_CACHE=1`。
- **无光追时跳过全部无效 BVH CPU 构建（`readmet3xt-lab/foxhound #418`，`DARNER_BVH_STUB=1`）**：保留 `PrebuildInfo` 与构造/析构，跳过无用的构建/拷贝/复原/校验调用，每帧直接消掉约 **2,600 次无效绘制/派发与 15,500 次录制调用**；开启硬件/软件光追时自动让位。
- **原生 AVX2/FMA/BMI2 指令集编译（`-C target-cpu=x86-64-v3`）** 与 **CUDA 启动前预热（`VIctory-SandBar 0fd6d571`，`DARNER_CUDA_PRELOAD=1`）**：Streamline 阶段 16 ms 完成 `cuInit(0)`，`slSetD3DDevice` 期间占用游戏地址窗口 **`0 MB`**。
- **12 GB 显卡帧生成显存防爆优化**：配合 `DARNER_TITLE_PRIORITY_MAX=0` 与帧生成时的 `DARNER_TEXTURE_ROOM_PERCENT=80` + `DARNER_FRAMEGEN_ROOM_RESERVE=1`，避免纹理挤占 DLSS FG 显存触发共享内存抖动。

### 3. RTX 5070 Ti Laptop（12 GB）热缓存实机 A/B 实测数据（Series X 1440p DLSS Quality，关闭帧生成测真实原生帧）
| 实测指标（重场景 5,000+ draws 室内 25 秒稳态） | 对照组（v3.0 开关） | **VIctory-RTX v3.1.0** | 变化 |
| --- | ---: | ---: | ---: |
| 录制线程每帧调用 / 累计 CPU（`DARNER_THIN`） | `55,975` 次 / `312.7 ms` | **`39,692` 次 / `216.2 ms`** | **−29% 调用 / −31% CPU** |
| 提交线程 `preparing` 耗时 | `42.9–47.2 ms` | **`34.0–38.3 ms`** | **−8.9 ms/帧** |
| 提交锁等待（`waiting for submission lock`） | `7.8–8.2 ms` | **`3.4–3.6 ms`** | **−58%** |
| 原生平均帧率 / 峰值（重室内 5k draws） | `19.24 fps` / `19.2` | **`20.44 fps` / `22.1`**（普通室内 `25.1 fps`） | **+6.2% 均值 / +15% 峰值**（FG 2x 约 41–50 fps） |
| 25 秒内 `>50 ms` 卡顿帧数 | `353` 帧 | **`215` 帧**（关反射 `161` 帧） | **−39%（最高 −54%）** |
| 虚拟提交内存 / 共享 GPU 内存 / 独立显存 | `26.07 GB` / `4.68 GB` / `9.87 GB` | **`24.37 GB` / `3.60 GB` / `9.33 GB`** | **−1.70 GB 提交 / −1.08 GB 共享** |

---

## v3.0.0 底层基线（全部保留）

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
1. 从本仓库 [Releases](https://github.com/HUAXIANs/VIctory-RTX/releases/latest) 下载 `VIctory-RTX-v4.2.1-win64.zip` 并解压。
2. 将 `darner.exe` 放到你自己合法拥有的 Xbox Series `1.0.2.1` 游戏目录（与 `game_scarlett_master.exe` 同级）。
3. 双击 `darner.exe` 启动（首次运行可按提示自动从 NVIDIA 官方 GitHub 下载约 70 MB 的 Streamline DLSS / MFG 组件；原有 `VICTORY_*` 配置和存档自动继承）。
4. 进游戏后按 **F1** 打开设置菜单，**F2** 开关瓶颈提示，**F3** 开关精简性能面板，**F4**（或手柄 **R3 + 方向键右**）呼出 **Americas PC 修改器**。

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
- **[Androtim/MiniVI](https://github.com/Androtim/MiniVI)** — `#331` 无锁分片表与线程本地贴图缓存、`#382` 光追 BLAS Refit 防崩、`#376` `HostHeap::drop` 队列清理、`#311` DXIL Bitcode `f32` PHI 提升
- **ZigZagBoi1 / ScarlettPort (`letstalkaboutdune`)** — `#843` 空气探针封顶与 `#839` 镜面逻辑帧同步
- **[DoubleGhosty/cool_fox](https://github.com/DoubleGhosty/cool_fox) (`NoLogicAlan`)** — `#151` 近表面洁净探针与限幅
- **[readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound)** — `#418` 无光追 BVH 构建跳过（`DARNER_BVH_STUB`）、GPU 只读跳回拷与原生浮点降级思路
- **[SandBar-developer/VIctory-SandBar](https://github.com/SandBar-developer/VIctory-SandBar)** — CUDA 启动前预热（`DARNER_CUDA_PRELOAD`）、`DARNER_CULL_FLOOR_MB` 剔除下界防护与后台异步释放
- **XeMo (`youtube.com/@XeMoOnly`) & James Reborn (`youtube.com/@jamesreborn_official`)** — 原始 Americas PS5 Menu v0.1.100 创意与测试参考
- **[KyleS98/VIctory-Neo](https://github.com/KyleS98/VIctory-Neo)** — `x86-64-v3` 原生向量化编译与室内反射分析
