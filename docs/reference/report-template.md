---
title: 运行报告体例与溯源规范 (Report Format & Provenance)
---

# 运行报告体例与溯源规范

本页规范从 FyLite 运行记录生成可读工程报告（MyST Markdown 与科研图表）的统一章节顺序、数值精度原则与“诚实省略”规则。

## 1. 标准五节体例（固定次序）

从任意 `record.jsonld` 目录生成报告时，主体固定按以下五个章节组织：

1. **摘要（Summary）**：入口模式/场景线、目标装置、关键参数数量、执行状态与 `fylite:trust_badge` 总评、软件/内核标识摘要。
2. **方法（Methods）**：精确 `plan.jsonld` 规划内容、`[fidelity]` 与 `[physics_closure]` 开关状态、输入文件或语料绑定引用（仅引用摘要/句柄，不复制大型数组原文）。
3. **结果（Results）**：IDS 输出量统计摘要（形状、维度、最小/最大/均值与内容摘要）、标量对照表、关键物理时程图与极向截面图。**正本永远保存在运行目录的数据文件（`.fyo.jsonld` / `.h5` / `.nc`）中**，报告正文只做投影而不内联庞大原始数组。
4. **验收（Acceptance / Receipts）**：直接逐字引用记录中生成的 `fylite:trust_badge`、`conservation` / `domain` / `solver` 检查项以及 `sol_receipt` / `quench_receipt`；任何未评估项保持原样输出，不补算、不美化。
5. **复现性（Reproducibility）**：`fy --version` 完整构建标识（含 Git commit、特性列表、`sp-data` 与内核版本）、基准锚点回执（[`kernel.json`](../../fy/meta/benchmark/kernel.json) / [`kernel-vv-receipt.json`](../../fy/meta/benchmark/kernel-vv-receipt.json)）、原始运行命令行/L1 配置文件与检查点状态。

## 2. 图表与数值排版约定

- **表格**：使用 MyST `:::{table}` 容器，题注放在表格**上方**；
- **图形**：使用 MyST `:::{figure}` 容器，题注放在图形**下方**，建议导出矢量图形（SVG）；
- **坐标对齐**：时间演化轨迹固定以 `time [s]` 为横轴，一维剖面固定以 `rho_tor_norm` / `psi_norm` 为横轴；缺少公认坐标轴的一维数组仅列入摘要表而不猜测作图；
- **数值显示**：一般保留不超过 6 位有效数字（`%.6g`）；含 `NaN` 或缺失量渲染为 `—`。

## 3. 诚实降级与按名拒绝原则

- 当记录本身因前置校验或内核门控在某阶段（`compose` / `device` / `measurements` / `kernel`）失败而停止时，报告生成必须如实标注拒绝阶段与错误消息，不得输出伪造成功的空表。
- 当环境中缺少可选绘图依赖或记录未含 2D 平衡等值线字段时，省略对应图形并在正文显式声明省略原因，其余摘要与验收结论照常输出。
- 面向算例的进一步投影检查可通过 `fy data` 命令行读取或通过无头 `fy serve` 回环 API 提供给外部 `SpWorkbench` 消费（见[SpWorkbench 节点库集成](../guide/browser.md)）。
