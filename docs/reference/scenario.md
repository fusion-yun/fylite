---
title: 场景与接口契约参考 (Scenario & Interface Contract)
---

# 场景与接口契约参考

本页规定 FyLite 中配置、计算计划、运行记录与内置多组分扩展槽位的数据接口契约，以确保不同前端（CLI、Python SDK、离线工作台）与物理求解器间版本严格对齐。

## 1. 接口版本与槽位兼容映射

- **当前接口修订号**：`INTERFACE_REVISION = 30`
- **接口摘要校验和**：`INTERFACE_DIGEST = "eb2b969ddb34ddb7"`

自 IMAS DD 4 兼容对齐以来，旧式内部缩写槽位统一映射至下列标准 DD 路径（单位随行标出）：

| 旧习惯称谓 | 规范 IMAS DD 4 路径 | 单位 |
| :--- | :--- | :--- |
| `species/n_D`, `n_T`, `n_He`, `n_Ar` | `core_profiles/profiles_1d/ion[label=*]/density_thermal` | `m^-3` |
| `species/n_He_fast` | `core_profiles/profiles_1d/ion[label=He]/density_fast` | `m^-3` |
| `species/z_Ar` | `core_profiles/profiles_1d/ion[label=Ar]/z_ion_1d` | `1` |
| `species/w_fast_alpha` | `core_profiles/profiles_1d/ion[label=He]/fylite:w_fast` | `J.m^-3` |
| `pedestal` | `summary/local/pedestal/fylite:pedestal` | `1` |

## 2. 四级计划与配置模型（L0 / L1 / L2 / 模板）

1. **L0 快捷模式**：`0d-design`、`1.5d-evolve` 均编译并路由至 `code/universal_pulse`；`reconstruct` 编译并路由至 `code/reconstruction`。
2. **L1 声明式配置（TOML / YAML）**：
   强制校验的顶层与分区键表：
   - 顶层：`mode`、`device`
   - `[plasma]`：`ip_a`、`b0_t`、`te0_ev`、`ti0_ev`、`ne0_m3`、`r0_m`、`a_m`、`elongation`、`delta_upper`、`delta_lower`、`n_cells`
   - `[heating]`：`p_ec_w`、`p_nbi_w`、`p_icrh_w`、`p_lh_w`
   - `[time]`：`t_start_s`、`t_end_s`、`dt_s`、`maximum_steps`
   - `[fidelity]`：`equilibrium`、`current`、`transport`、`fast_ions`、`pedestal_boundary`、`mhd`、`circuit`、`fuelling_radiation`
   - `[physics_closure]`：`predictive_particle_transport`、`multispecies_impurity_transport`、`coupled_sol_divertor`、`eped_pedestal_coupling`、`allow_pedestal_fallback`、`disruption_quench_handoff`
   - `[startup]`：`burnthrough`、`v_loop_v`、`prefill_pa`
   - `[reconstruct]`：`observations`、`probes`、`curvature_prior`、`shot`、`time_s`
3. **L2 `spo:ComputationPlan` & `spo:ComputationRecord`**：
   - 运行目录写入精确请求的 `plan.jsonld` 与溯源记录 `record.jsonld`。
   - 针对通用脉冲管线，记录内附加 `fylite:trust_badge`（schema 固定为 `"fylite.trust-badge/1"`），结构包含：`schema`、`tier`、`status`（`verified` | `caution` | `degraded`）、`conservation`、`domain`、`solver`、`benchmark`。

## 3. 二维参数扫描语义（`--grid`）

使用 `fy run ... --grid AX1=v1,v2 --grid AX2=w1,w2` 执行确定性二维网格扫描：
- 必须精确提供两根显式参数轴（与命令行单独设置的同名参数或分步模式互斥，且不兼容 `--json`）；
- 每个栅格单元独立运行并写入 `<record>/cell-r<i>-c<j>/`；
- 根目录写出 `scan.jsonld`，记录每个单元的状态：
  - `succeeded`：求解完成并给出标量输出；
  - `rejected`：组合后门控按名拒绝（附带拒绝 `stage` 与消息；**视为可行域边界内容而非扫描崩溃**）；
  - `failed` / `unknown`：运行失败或组合阶段即遭拒绝（无记录目录）。

## 4. `scenario/` 场景语料构成

仓库根目录下的 [`scenario/`](../../scenario/README.md) 提供基础场景模板与公开预设算例：
- **2 份基础模板**：`evolve`（所属线 `model`，代码 `code/evolve`，127 项参数）与 `reconstruction`（所属线 `analysis`，代码 `code/reconstruction`，46 项参数）。
- **公开命名预设**：覆盖 `code/universal_pulse`（如 `iter-15ma-univ`、`jt60sa-5p5ma-univ`、`mast-u-st-univ`、`sparc-12t-univ`）、`code/evolve`、`code/reconstruction`、`code/series`、`code/tomography` 及工作流定义 `urn:fylite:workflow:discharge-reference` 等。
