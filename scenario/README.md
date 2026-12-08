# 场景与算例 (Builtin Scenarios & Regression Corpus)

`scenario/` 目录集中展示基于 [`facts/builtin/`](../facts/README.md)（`generic-d`、`generic-iter`、`generic-st`）的典型场景 `input/` 与参考 `output/`，统一采用 `fyo`/`spo` 语义结构：

- **输入与清单**：每个场景目录包含 `scenario.jsonld`（`fyo:ScenarioSpecification`，声明装置、精确 `fy` 命令、输入输出清单与回归容差）及 `input/`（`spo:ComputationPlan` 或 `spo:Workflow`）。
- **输出与格式分层**：`output/` 保存由 `fy` 原生生成的参考产物（`spo:ComputationRecord` / `spo:InvocationRecord` + IMAS/FYO IDS）：
  - 小体积单点/反演/短脉冲产物使用 **JSON-LD**（`*.fyo.jsonld` / `record.jsonld` / `workflow_record.jsonld`）；
  - 多时刻 1.5D 完整演化产物使用紧凑 **HDF5**（`*.h5`），兼顾仓库体积并覆验证 `spdata` HDF5 读写链路。
- **一键复现与回归验证**：
  ```bash
  python3 tools/verify_scenarios.py --fy target/debug/fy
  ```

## 已登记典型场景

| 场景 ID | 装置 | 格式 | 入口命令摘要 | 清单 |
| :--- | :--- | :--- | :--- | :--- |
| `scenarios/design/generic-d-point` | `generic-d` | JSON-LD | `fy run ... --device generic-d --format jsonld` | [`design/generic-d-point/scenario.jsonld`](design/generic-d-point/scenario.jsonld) |
| `scenarios/eq/generic-d-solovev` | `generic-d` | JSON-LD | `fy run ...` | [`eq/generic-d-solovev/scenario.jsonld`](eq/generic-d-solovev/scenario.jsonld) |
| `scenarios/diag/generic-d-reconstruct` | `generic-d` | JSON-LD | `fy run ...` | [`diag/generic-d-reconstruct/scenario.jsonld`](diag/generic-d-reconstruct/scenario.jsonld) |
| `scenarios/pulse/generic-iter-evolve` | `generic-iter` | HDF5 | `fy run ... --device generic-iter --format hdf5` | [`pulse/generic-iter-evolve/scenario.jsonld`](pulse/generic-iter-evolve/scenario.jsonld) |
| `scenarios/pulse/generic-st-evolve` | `generic-st` | JSON-LD | `fy run ... --device generic-st --format jsonld` | [`pulse/generic-st-evolve/scenario.jsonld`](pulse/generic-st-evolve/scenario.jsonld) |

> **受限/真实装置算例边界**：`cfedr`、`iter`、`east`、`sparc`、`jt60sa`、`mast-u` 等具体装置及历史实验算例已迁入私有 `fyFACTS` 数据仓（`scenarios/`），不随本开源代码仓分发。

## Jupyter 交互示例

针对上述典型场景，`python/notebooks/` 提供了 4 个可直接运行的交互式 Notebook（见 [`python/notebooks/README.md`](../python/notebooks/README.md)）：

- [`python/notebooks/01_design_0d_generic_d.ipynb`](../python/notebooks/01_design_0d_generic_d.ipynb) — 0D 运行点脉冲设计与时序导出
- [`python/notebooks/02_equilibrium_2d_solovev.ipynb`](../python/notebooks/02_equilibrium_2d_solovev.ipynb) — Solov'ev 2D 固定边界平衡等值面与 `q` 剖面
- [`python/notebooks/03_evolve_15d_generic_st.ipynb`](../python/notebooks/03_evolve_15d_generic_st.ipynb) — `generic-st` 1.5D 输运演化全量 FYO IDS 导出与径向/线圈绘图
- [`python/notebooks/04_diag_reconstruct_uq.ipynb`](../python/notebooks/04_diag_reconstruct_uq.ipynb) — 诊断联合反演与 DIDA 后验不确定度带

## 索引与上下文

| 文件 | id | 说明 |
| :--- | :--- | :--- |
| [`catalogue.jsonld`](catalogue.jsonld) | `scenarios/catalogue` | `spo:InformationContentEntity` 典型场景总索引 |
| [`context.jsonld`](context.jsonld) | — | JSON-LD 词表上下文 |
