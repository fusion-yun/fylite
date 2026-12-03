---
title: 计算内核与代码目录参考 (Kernels Catalog)
---

# 计算内核与代码目录参考

FyLite 的计算入口分为两部分：**内置原生执行路径**（随 `fy` 单一可执行文件开箱运行）与 **可扩展内核代码目录**（由 `fy list kernel --json` 报告全部 70 项 `code/*` 条目，按需经 `--kernel` / `$FYLITE_KERNEL_LIB` 加载外部 `libfylite_kernel.so`）。

## 1. 内置开箱即用入口

以下核心工作流已直接编入 `fy` 主程序，无需外挂 `.so` 即可运行（`fy doctor --json` 会同时报告内置能力就绪情况）：

- **`code/universal_pulse`**：支撑 `fy run 0d-design`、`fy run 1.5d-evolve` 以及 L1 TOML/YAML 配置与 Python `design_0d` / `evolve_15d` / `run_config`；
- **`code/device_check`**：支撑 `fy validate --device` 对 COCOS 17、真空场 `T.m` 单位、探针命名与极向弧度角预检；
- **`fy diag` 内建同化与 UQ 门**（默认 `diag` 特性启用时内置）：提供 12 项重构、拟合、摄入、同化与 UQ 子命令。

## 2. 内核代码完整目录（`fy list kernel --json`，共 70 项）

可通过 `fy --nobanner list kernel --json` 实时查询当前构建认识的完整 `codes` 数组（包含 `kind`、`entry`、`parameters` 与说明）。按物理与工程领域归类如下：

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

### 2.6 反演、诊断投影与数据标定（Reconstruction & Diagnostics）

| 代码 IRI | 类型 | 核心职能 |
| :--- | :--- | :--- |
| `code/reconstruction` | assembled | 基于装置磁通环/探针/线圈与可选压强约束的磁平衡反演 |
| `code/kinetic` | assembled | 动理学平衡反演（支持张力样条原生高精度路径） |
| `code/reconstruction_compare` | assembled | 两次已记录反演结果之间的确定性标量/剖面对拍比较 |
| `code/current_observer` | assembled | 卡尔曼电流密度/极向磁通观测器单步预报与更新 |
| `code/tomography` | assembled | 基于 Fourier-Bessel 基函数与平衡映射弦线的二维层析反演 |
| `code/chords` | assembled | 给定 $\psi$ 图上的干涉仪/偏振仪等弦线诊断正演采样 |
| `code/profile_fit` | assembled | 正交多项式阶数 GCV 优选与一维诊断剖面拟合 |
| `code/coilshare` | assembled | 由线圈总安匝直接计算磁通环上的真空场贡献份额 |
| `code/vessel` | assembled | 真空室分段涡流未知量反演与分群等环电压模型 |
| `code/selfcal` | assembled | 多通道诊断自标定系数估测与统计离散检验 |
| `code/separatrix_align` | assembled | 分离面电子温度对准（沿 $\psi_N$ 平移动理学剖面） |
| `code/psi_points` | assembled | 将实验诊断采样点 $(R,Z)$ 映射到平衡 $\psi_N$ 坐标 |
