---
title: 计算内核与代码目录参考 (Kernels Catalog)
---

# 计算内核与可选内置算子目录 (Kernels Catalog)

在解耦架构下，`fyKernel`（特性 `builtin-kernel` / 别名 `kernel`）与 `fyDIDA`（纯 IO 特性 `builtin-dida`，以及完整物理诊断特性 `diag`）均作为 **`fylite` 的可选 built-in 算子** 按 Cargo 特性编入 `fy` 与 `fy-py`（默认 `cli` 特性全部启用）：

- **启用 `builtin-kernel` / `diag` 时**：下文全部 62 项 `fyKernel` `code/*`（见 `fy list kernel --json`）与 `fy run diag` / `fyDIDA` 内建同化门随主程序静态编入；历史外挂 `libfylite_kernel.so` 加载方式已退役。
- **职责边界（`fyDIDA` vs `fyKernel`）**：所有诊断同化、M/D/K 阶梯门控与检查（`inspect`）、确定性反演比对（`compare`）、诊断/剖面/观察者模块（`tomography`、`chords`、`selfcal`、`profile_fit`、`separatrix_align`、`current_observer`）及 `code/dida_{assimilate,reconstruct,uq}` 均归属 `fyDIDA`；`fyKernel` 保留全部自由边界/固定边界 Grad–Shafranov 平衡求解核心（`DeltaStarSolver`、`BorderGreen`、`inverse::*`、`electromagnetics::*`、`surfaces::*`、`code/forward`、`code/fixed_boundary`、`code/evolve_free_boundary`、`code/fge_*`、`evolve_current_observer`）与输运/加热/稳定性物理算子。
- **纯通用工作流构建（`--no-default-features --features cli_core` 或 `cli_static`）**：完全不链接 `fy-kernel` 与 `fy-dida`。此时 `fy list ops` 默认列出 4 项内置 **`sp-data` 数据算子**（`spdata_read`、`spdata_convert`、`spdata_merge`、`spdata_write`）以及通过 `--plugin` 挂载的外部物理算子（`ext/*`）；仅 `builtin-kernel` / `diag` 专属命令会以 `ERR_SCOPE` 明确拒绝（`fy list kernel` 报告 `loaded=false, builtin=false`）。

## 1. 可选内置核心与默认内置数据算子

- **全构建默认内置数据算子（零物理核依赖）**：`code/spdata_read`、`code/spdata_convert`、`code/spdata_merge`、`code/spdata_write`，由 `SpDataExecutor` 无条件提供；
- **启用 `builtin-kernel` 时内置**：`code/universal_pulse`（`fy run 0d-design` / `1.5d-evolve` 与 L1 TOML/YAML）、`code/device_check`（`fy validate --device` 完整门控）与下文全部 `fyKernel` 物理/反演模块；
- **启用 `builtin-dida` 时内置**：轻量 `fy-dida/io` 工作流/FYO 载体（不引入 `fy-kernel`）；
- **启用 `diag` 时内置**：完整 `fy run diag`（`fy-dida/fylite` + `builtin-kernel`）14 项核心子命令（含 `reconstruct`、`inspect`、`compare`、拟合、摄入、同化与 UQ）以及 `code/dida_{assimilate,reconstruct,uq}`。

## 2. 内核代码完整目录（`builtin-kernel` 下 `fy list kernel --json`，共 62 项）

可通过 `fy --nobanner list kernel --json` 实时查询当前构建认识的完整 `codes` 数组（包含 `kind`、`entry`、`parameters` 与说明；未启用 `builtin-kernel` 时返回空数组与禁用说明）。按物理与工程领域归类如下：

### 2.1 多物理场输运与通用脉冲组装（Assembled Pulse & Transport）

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/graph_transport` | assembled | 图耦合多通道 JFNK 输运求解器（含守恒投影、自适应步长与事件定位） |
| `code/scenario_design` | assembled | 场景设计、二维运行空间扫描与不可变修正回退校验 |
| `code/core_edge` | assembled | 芯部-边界分层平衡-输运耦合（L/H 台基障壁预设与契约核查） |
| `code/evolve` | assembled | 含时一维热输运与几何度量演化 |
| `code/zerod` | assembled | 零维多阶段运行点设计与执行器功率核算 |
| `code/transport` | operator | 基于 Miller 通量度量的稳态输运算子求解 |
| `code/interpretive` | assembled | 基于度量与实验剖面的解释性分析通道 |
| `code/coupled` | assembled | 外环自由边界与输运交替耦合迭代步 |
| `code/refit` | assembled | 推进步间的压强形貌与平衡重拟合交替块 |
| `code/turbulence` | extension | 通量面湍流热/粒子扩散率封闭模块 |
| `code/steady_current` | assembled | 稳态电流扩散求解半步 |
| `code/steady_equilibrium` | assembled | 固定盒内稳态平衡重求解半步 |
| `code/material_block` | assembled | 共享时间步上的粒子与热力学密度算子分裂模块 |

### 2.2 粒子守恒、重划分与聚变产物核区间（Conservative Grid & Nuclear）

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/core_initialize` | assembled | 由 0D 广延参考曲线向显式 1D 体积控制单元守恒初始化 |
| `code/core_rezone` | assembled | P0 控制单元颗粒与热量在新旧体积阶梯之间的精确守恒重分 |
| `code/core_material_motion` | assembled | 闭合物质标记重网格化与向后欧拉压强做功事件步 |
| `code/fast_nuclear_interval` | assembled | DT/DD 聚变区间演化与四类带电产物能量-粒子储存槽 |
| `code/fast_nuclear_observe` | assembled | 固定同位素与温度剖面上的瞬时 DT/DD 矢量反应率观测 |
| `code/fast_nuclear_residual` | assembled | 有限时间区间 DT/DD 与双温热量残差核算 |
| `code/pressure` | assembled | 均匀 $\psi_N$ 网格上由电子与多种离子成分计算总压强 |
| `code/adas_species` | assembled | 内置 ADAS 辐射冷却表覆盖的杂质核素清单 |

### 2.3 平衡求解、位形分析与边界/壁几何（Equilibrium & Wall Geometry）

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/forward` | assembled | 给定线圈电流与解析源函数的自由边界前向平衡 |
| `code/fixed_boundary` | assembled | 给定边界轮廓的固定边界 Grad–Shafranov 求解 |
| `code/evolve_free_boundary` | assembled | 线圈通道与被动导体回路驱动的含时自由边界演化 |
| `code/terminal_absorption` | assembled | 理想固定边界条件与输运守恒终态吸收检验 |
| `code/fge_interval` | assembled | 自由边界磁演化（FGE）单步区间推进 |
| `code/fge_magnetic_interval` | assembled | 电流空间平衡与弱电流扩散联合磁演化试验区间 |
| `code/electrical_annulus` | assembled | 边界驱动电历史闭合环（维持内芯截面不变） |
| `code/reference_vacuum` | assembled | 理想参考边界磁通供给对应的零电流真空场 |
| `code/reference_geometry` | assembled | 由参考磁模板导出的显式规定边界几何与拓扑观测 |
| `code/contour_tree` | assembled | COCOS 17 全匝磁通图的临界点/鞍点等值面拓扑图 |
| `code/wall_analysis` | assembled | 线段级第一壁间隙与接触判断（含磁面与壁求交） |
| `code/sol` | assembled | 扩展 Lengyel 两区前向固定点刮削层模型 |
| `code/outlines` | assembled | 固定 $\psi_N$ 等值面轮廓与闭合边界追踪 |
| `code/summary` | assembled | 求解平衡场的边界、X 点与截面汇总指标 |
| `code/shape` | assembled | 闭合 $(R,Z)$ 边界形状参数与包围体积积分 |
| `code/waveform` | assembled | 基于多阶段节点的时间整形波形生成 |
| `code/li3` | assembled | 二维磁通图归一化内电感 $l_i(3)$ 核算 |
| `code/metric` | assembled | Miller / MXH 磁面通量度量系数计算 |
| `code/ladder` | assembled | 等 $\psi_N$ 磁面阶梯追踪与通量面参数输出 |
| `code/xpoints` | assembled | 二维 $\psi$ 场极值与鞍点（X 点）定位 |
| `code/cocos` | assembled | 验证给定二维磁通场数字特征与 COCOS 约定一致性 |

### 2.4 电磁电路、稳定性与脉冲设计（Circuits, Stability & Control）

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/device_check` | assembled | canonical `fyo` / IMAS DD 4 装置硬件就绪门槛校验 |
| `code/channels` | assembled | PF 线圈 BRSP 通道映射与互感展开 |
| `code/wall` | assembled | 真空室单元与被动稳定板组合回路模型 |
| `code/forces` | assembled | 极向场导体间洛伦兹电磁力与峰值场计算 |
| `code/vstab` | assembled | 基于装置导体与平衡丝状电流的 $n=0$ 垂直稳定性分析 |
| `code/stability` | assembled | MHD 线性与非线性稳定性门（kink、ballooning、rwm、sawtooth、ntm） |
| `code/vertical` | assembled | 垂直位移反馈控制状态空间闭环模型 |
| `code/breakdown` | assembled | 击穿零场判别圆域及直流供给约束核算 |
| `code/discharge` | assembled | 基于退火求解的起弧电流与位形寻优设计 |
| `code/pulse` | assembled | 线性等通量起始与导体回路耦合的前馈脉冲轨迹 |

### 2.5 辅助加热、电流驱动与射线追踪（Heating & Current Drive）

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/beam` | assembled | 中性束注入（NBI）功率沉积与电流驱动计算 |
| `code/wave` | assembled | 低混杂波（LH）沉积与驱动电流计算 |
| `code/rf_ray` | assembled | 冷等离子体近似射频波射线追踪核心 |
| `code/icrh` | assembled | 离子回旋少数离子（ICRH）共振层加热与沉积分布 |
| `code/current_source` | assembled | 将 NBI 与 ECCD 环形电流源按守恒方式叠加到自举电流剖面 |
| `code/pedestal` | assembled | 基于全局归一化比压等参数驱动的 EPED1-NN 台基代理模型 |
| `code/bootstrap` | assembled | 精细磁面追踪下的动理学自举电流闭合计算 |

### 2.6 装置磁贡献、涡流与磁面映射（Device Coupling & Flux Mapping）

> [!NOTE]
> 原 `fyKernel` 内的 9 项诊断反演与标定入口（`code/kinetic`、`code/reconstruction_compare`、`code/reconstruction`、`code/current_observer`、`code/tomography`、`code/chords`、`code/profile_fit`、`code/selfcal`、`code/separatrix_align`）已从 `fyKernel` 退役（接口修订 rev 31），统一迁移至 `fyDIDA` / `code/dida_reconstruct` / `fy run diag` 承载；自由边界与固定边界 GS 平衡求解核心保留在 `fyKernel`（见 2.3 节）。

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/coilshare` | assembled | 由线圈总安匝直接计算磁通环上的真空场贡献份额 |
| `code/vessel` | assembled | 真空室分段涡流未知量反演与分群等环电压模型 |
| `code/psi_points` | assembled | 将实验诊断采样点 $(R,Z)$ 映射到平衡 $\psi_N$ 坐标 |
