---
title: 平衡反演与诊断同化 (Equilibrium Reconstruction & DIDA)
---

# 平衡反演与诊断同化

FyLite 将磁平衡反演与多诊断综合数据同化（DIDA）收敛在同一条装置契约与结果模型之上，分别覆盖 **场景/L1 反演主入口（`reconstruct`）** 与 **多诊断同化及不确定度量化管线（`fy run diag`）**。

## 1. 平衡反演主入口（`reconstruct`）

可通过 L0 模式、L1 配置、传统场景线或 Python SDK 驱动磁平衡反演：

```bash
# L0 模式反演（内置或外部装置 + 观测文档）
fy --nobanner run reconstruct --device generic-d --input obs.json -o runs/rec-01

# 传统分析场景线（需配置动态内核时按场景模板解析全部参数与端口）
fy --nobanner run analysis reconstruction --device generic-d --input obs.json -o runs/rec-02
```

在 L1 TOML/YAML 中，可显式声明 `[reconstruct]` 段控制输入与先验：
- `observations`：观测输入文档路径；
- `probes`：布尔开关，是否启用磁探针约束；
- `curvature_prior`：源函数光滑曲率正则权重；
- `shot`、`time_s`：目标炮号与时刻 `[s]`。

Python SDK 对应接口为 `fylite.run("reconstruct", ...)` 与 `FyClient.run("reconstruct", ...)`（见[Python 用法](python.md)）。

### 线圈份额与 COCOS 17 自洽

磁通环读数中包含主动 PF 线圈的真空磁通贡献。FyLite 的 `code/reconstruction` / `code/coilshare` 与前端预检遵循统一准则：线圈、限制器、磁通环与极向磁探针的几何和单位全部来自同一个已验证装置文档（满足 `cocos == 17`、`tf/b_field_phi_vacuum_r/unit == "T.m"`、探针极向角以弧度计）。

### 动理学约束原则

当磁测量外叠压动理学约束时，须严格遵守[约束与权重](constraints.md)中的两项规则：
1. **实测误差传播**：保持逐通道有限正标准差 $\sigma$，不用平摊百分比替代实测不确定度；
2. **禁止自洽循环喂数**：不将同次反演自身导出的压强作为独立约束回喂。

## 2. 综合诊断同化与 UQ（`fy run diag` / `assimilate` / `uq`）

默认构建（包含 `diag` 特性）将完整的诊断同化管线编入单一 `fy` 可执行文件。常用能力涵盖：
- **基础与时序重构**：`fy run diag reconstruct`、`fy run diag reconstruct-temporal`、`fy run diag validate`、`fy run diag plan`、`fy run diag replay-plan`；
- **多诊断摄入与单点拟合**：`fy run diag ingest-diagnostic`、`fy run diag inspect-thomson`、`fy run diag fit-point`、`fy run diag fit-thomson`、`fy run diag fit-magnetic`；
- **贝叶斯同化与不确定度量化**：`fy run diag assimilate` 与 `fy run diag uq`，在 Python SDK 中对应 `fy.run("diag/assimilate", ...)` 与 `fy.run("diag/uq", ...)`。

通过同化与 UQ 流水线可以获得：
- 全局标量（如 $q_0$、$q_{95}$、$I_p$、$l_i$、$\beta_p$、$W_{\mathrm{mhd}}$、$\chi^2$）的后验估计与不确定度分布；
- 剖面后验误差带与前向观测合成值对比；
- 符合 `fydida.door_record/1` 结构的自包含结果记录，可通过 CLI / Python SDK 检查或经可选回环 API 送入外部 `SpWorkbench` 审查二维平衡与后验曲线（见[SpWorkbench 节点库集成](browser.md)）。
