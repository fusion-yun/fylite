---
title: 场景与接口契约参考 (Scenario & Interface Contract)
---

# 场景与接口契约参考

本页规定 FyLite 中配置、计算计划、运行记录与内置多组分扩展槽位的数据接口契约，以确保不同入口（CLI、Python SDK、无头节点库回环 API）与物理求解器间版本严格对齐。

## 1. 接口版本与槽位兼容映射

- **当前接口修订号**：`INTERFACE_REVISION = 30`
- **接口摘要校验和**：`INTERFACE_DIGEST = "eb2b969ddb34ddb7"`
- **机器可读契约**：[`scenario.fyo.jsonld`](scenario.fyo.jsonld)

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
   强制校验的顶层与分区键表（[`fy/src/l1_config.rs`](../../fy/src/l1_config.rs)）：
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

## 4. `scenario/` 典型场景与回归语料构成

仓库根目录下的 [`scenario/`](../../scenario/README.md) 基于 [`facts/builtin/`](../../facts/README.md) 的内置合成装置（`generic-d`、`generic-iter`、`generic-st`）提供典型 `fyo`/`spo` 场景与可复现参考结果：

- **5 组典型场景（均含 `scenario.jsonld`、`input/`、`output/`）**：
  - `design/generic-d-point`（`code/universal_pulse` Fast 0D 运行点设计，JSON-LD）；
  - `eq/generic-d-solovev`（`code/fixed_boundary -> code/equilibrium_analyze`，JSON-LD）；
  - `diag/generic-d-reconstruct`（`code/dida_reconstruct` 合成磁诊断反演，JSON-LD）；
  - `pulse/generic-iter-evolve`（`code/universal_pulse` Normal 级多时刻 1.5D 演化，**HDF5 `.h5`** 参考产物）；
  - `pulse/generic-st-evolve`（`code/universal_pulse` Fast 级球形环演化，JSON-LD）。
- **真实装置算例**：`cfedr`、`iter-15ma`、`east`、`sparc`、`jt60sa`、`mast-u` 等真实/商业装置算例统一迁入私有 `fyFACTS` 仓管理，不随开源代码仓直接分发。
