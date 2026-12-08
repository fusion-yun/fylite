---
title: 保真度层级与闭合开关参考 (Fidelity & Physics Closures)
---

# 保真度层级与闭合开关参考

FyLite 在配置层（`[fidelity]` / `[physics_closure]` / `[startup]`）与结果溯源层（`fylite:trust_badge`）之间建立严格对应，确保**简化模型、闭合假设与降级回退全部显式受控并留痕**。

## 1. L1 模块保真度层级（`[fidelity]`）

在 L1 TOML/YAML 配置中，`[fidelity]` 按物理领域分别设置计算层级（[校验规则 `fy/src/l1_config.rs`](../../fy/src/l1_config.rs) 严格接受 `"fast"` 或 `"normal"`，拒绝未定义层级名称）：

| 配置键 | 对应物理子系统 | 可选取值 |
| :--- | :--- | :--- |
| `equilibrium` | 二维平衡几何与自由边界演化近似 | `fast` \| `normal` |
| `current` | 欧姆/自举/辅助电流扩散与极向磁通演化 | `fast` \| `normal` |
| `transport` | 径向热能与粒子输运模型 | `fast` \| `normal` |
| `fast_ions` | 快粒子及聚变 $\alpha$ 慢化与压强贡献 | `fast` \| `normal` |
| `pedestal_boundary` | H 模台基与边界梯度约束 | `fast` \| `normal` |
| `mhd` | MHD 极限核查与锯齿/撕裂扰动指示 | `fast` \| `normal` |
| `circuit` | PF 主动线圈与被动导电壁电路耦合 | `fast` \| `normal` |
| `fuelling_radiation` | 加料源项、多组分杂质与线辐射冷却 | `fast` \| `normal` |

## 2. 物理闭合与边界交接开关（`[physics_closure]` 与 `[startup]`）

`[physics_closure]` 接收 6 项显式布尔开关，在 `code/universal_pulse` 编译阶段直接写入 `universal_launch` 端口契约：

| 开关 | 默认语义与影响 |
| :--- | :--- |
| `predictive_particle_transport` | 启用预测性径向粒子输运方程演化电子密度剖面 |
| `multispecies_impurity_transport` | 启用多组分杂质电荷态分布与辐射损耗耦合计算 |
| `coupled_sol_divertor` | 启用耦合刮削层（SOL）与偏滤器靶板边界约束，产出 `sol_receipt` |
| `eped_pedestal_coupling` | 启用 EPED 台基标定边界耦合 |
| `allow_pedestal_fallback` | 是否允许台基模型越出有效包络时回退至安全下界；触发时会在 `fylite:trust_badge` 下调状态 |
| `disruption_quench_handoff` | 启用运行极限触发后的破裂猝灭状态交接，产出 `quench_receipt` |

此外，`[startup]` 控制击穿初始阶段：
- `burnthrough`（bool）：**仅允许**在 `mode = "1.5d-evolve"` 且 `time.t_start_s = 0.0` 时启用，违反者将在编译计划阶段被立即拒绝；
- `v_loop_v`（`[V]`，默认 `12.0`）：初始环电压；
- `prefill_pa`（`[Pa]`，默认 `1.2e-3`）：初始预充气压。

## 3. 运行时可信度徽章（`fylite.trust-badge/1`）

通用脉冲运行写入 `record.jsonld` 中的 `fylite:trust_badge`（由 [`fy/src/pulse_snapshot.rs`](../../fy/src/pulse_snapshot.rs) 构造）包含以下核心成员：

- **`status`**：`verified`（全部守恒残差与有效性检查通过）| `caution`（存在回退、步长/边界告警或近似降阶）| `degraded`（出现明显物理域越界或未达收敛容差）；
- **`tier`**：实际执行的档位标识；
- **`conservation`**：热能、粒子数与磁通等宏观守恒量残差；
- **`domain`**：有效物理参数区间核对状态；
- **`solver`**：数值求解器步进、残差与截断指标；
- **`benchmark`**：绑定的 [`fy/meta/benchmark/kernel.json`](../../fy/meta/benchmark/kernel.json) 与 [`fy/meta/benchmark/kernel-vv-receipt.json`](../../fy/meta/benchmark/kernel-vv-receipt.json) 单源基准校验回执快照。

## 4. 构建配置与运行能力矩阵

| 构建方式 / Cargo 特性 | `spo:Workflow` & `spdata_*` | `fy validate`（JSON/YAML/装置语法 vs. 物理门） | `fy run diag` | HDF5 / netCDF / Zarr | 内置 `fyKernel` 目录（`builtin-kernel`） |
| :--- | :---: | :---: | :---: | :---: | :---: |
| 默认全静态构建（`cli,static`） | 内置 | 完整（含 `code/device_check`） | 内置 | 内置（静态链接） | 内置（`builtin-kernel` 静态编入） |
| 纯工作流全数据构建（`--no-default-features --features cli_core,static`） | 内置 | 格式/图/COCOS 17/探针基础校验 | 关闭 | 内置（静态链接） | 关闭（零 `fy-kernel`；改用 `--plugin`） |
| 极简纯引擎构建（`--no-default-features --features cli_static`） | 内置 | 格式/图/COCOS 17/探针基础校验 | 关闭 | 关闭（纯 JSON/YAML/g-file/`mdsip`） | 关闭（零 `fy-kernel`） |
| 无 DIDA 全物理构建（`--no-default-features --features cli_core,builtin-kernel,static`） | 内置 | 完整（含 `code/device_check`） | 关闭 | 内置（静态链接） | 内置（`builtin-kernel` 静态编入） |
