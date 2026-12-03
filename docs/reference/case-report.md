---
title: 算例报告参考 (Case Report Reference)
---

# 算例报告参考

本页说明如何把 FyLite 的计算计划（`plan.jsonld`）、运行记录（`record.jsonld`）及算例语料输出投影为结构化工程报告与离线可审查视图。

## 1. 算例语料与记录组织

仓库 [`scenario/`](../../scenario/README.md) 目录按场景提供命名预设（含公开预设与 2 份基础模板），每次执行 `fy run ... -o <dir>` 均生成完整的自包含目录：

| 工件 | 角色与规范内容 |
| :--- | :--- |
| `plan.jsonld` | 计算请求的规范 `spo:ComputationPlan` JSON-LD 文档 |
| `record.jsonld` | 执行溯源记录 `spo:ComputationRecord`（含输入快照指针、阶段状态、`fylite:trust_badge`、回执与内核版本） |
| `<ids>.fyo.jsonld`（或 `.h5` / `.nc` / `imas/`） | 随 `--format` 落盘的各个 IMAS DD 4.1.1 IDS 输出数据集 |
| `scan.jsonld` | 若使用 `--grid` 二维参数扫描，记录各栅格 `cell-r<i>-c<j>` 的状态（`succeeded` / `rejected` / `failed` / `unknown`）及标量表 |

:::{important}
运行记录目录是唯一权威的数据正本；任何生成的 Markdown 报告、SVG 图形或交互网页视图均为记录的只读投影，不得反向篡改或重写计算结果。
:::

## 2. 报告投影规则

1. **绑定路径而非抄写长数组**：报告视图按 `<ids>#<path>` 或 `fy data dump` 抽取路径绑定关键标量与剖面摘要，不在 Markdown 正文内内联完整数值数组。
2. **坐标轴按量自身网格解析**：
   - 时间序列默认配对同源 `time` 数组；
   - 一维径向剖面按顺序匹配容器内的 `grid/rho_tor_norm`、`grid/rho_tor`、`grid/psi` 或 `profiles_1d/rho_tor`；
   - 未绑定已知横轴的向量只入摘要表、不作猜测绘图。
3. **极向二维截面**：当 `equilibrium` 输出包含 `time_slice/0/boundary/outline/r|z` 时绘制闭合磁面与极向截面（磁轴、限制器及 2D `psi` 等值面随数据存在与否按需叠加）；缺失必要二维字段时明确标注省略原因。
4. **状态与验收直引**：`fylite:trust_badge` 的 `status`、`conservation`、`domain` 与 `benchmark` 字段及 `sol_receipt` / `quench_receipt` 均原样呈现在验收节（体例结构见[运行报告体例](report-template.md)）。

## 3. 命令行检查与工作台交互视图

- **命令行直接投影检查**：
  ```bash
  fy --nobanner data info runs/my-case/summary.fyo.jsonld --json
  fy --nobanner data dump runs/my-case/equilibrium.fyo.jsonld --path equilibrium/time_slice/0/global_quantities
  ```
- **工作台交互对比与报告视图**：
  通过统一工作台 [`delivery/`](../../delivery/)（见[离线统一工作台](../guide/browser.md)）加载运行记录与算例结果：
  - `/fylite/pulse/`：0D/1.5D 脉冲标量曲线与可信度徽章查看；
  - `/fylite/eq/` 与 `/fylite/eq/workflow.html`：磁平衡工作流（`EQ-B0-SOLOVEV`）各步骤视图及检查报告；
  - `/fylite/dida/`：综合诊断同化 `fydida.door_record/1` 的二维重构等值面、逐道残差与 UQ 置信区间可视化。
