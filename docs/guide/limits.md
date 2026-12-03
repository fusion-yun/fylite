---
title: 能力与边界 (Capabilities & Limits)
---

# 能力与边界

本页明确说明当前版本的 FyLite **能算什么、什么需要外部工件或实验数据、以及物理与数值模型在何处显式止步**，避免把测试占位或不可运行分支误当作现成能力。

## 1. 开箱即用 vs. 需要外部工件

| 能力域 | 仅凭标准 `fy` 可执行文件（`cli,static`） | 依赖外部工件说明 |
| :--- | :--- | :--- |
| **0D 脉冲设计 & 1.5D 脉冲演化**（`0d-design`, `1.5d-evolve`, `L1 TOML/YAML`） | **内置支持**（通过 `code/universal_pulse`） | 默认带 `generic-d`、`generic-st`、`generic-iter` 三台合成装置；实际装置需 `--facts <dir>` |
| **装置就绪度与观察量预检**（`fy validate` / `code/device_check`） | **内置支持** | 校验 COCOS 17、单位 `T.m`、探针唯一性与弧度角域 |
| **诊断数据同化与 UQ**（`fy diag ...` / `assimilate` / `uq`） | **内置支持**（需含默认 `diag` 特性；`cli_static` 不含） | 实验拟合需用户提供符合格式的观测与误差/标定文档 |
| **IMAS DD 4.1.1 数据层**（`fy data ...`） | **内置支持**（`cli,static` 含 HDF5/netCDF/Zarr/HTTP/MDSplus） | `cli_static` 仅保留 JSON/YAML/g-file/a-file/MDSplus |
| **完整内核代码目录**（70 项代码门） | Release 单文件版已静态内置（`kernel_library: PASS`） | 如使用外部无核构建则需通过 `--kernel` / `$FYLITE_KERNEL_LIB` 挂载 |
| **离线统一 HTTP 工作台**（`delivery/`） | 随打包产物与 `tools/eq_delivery.py` 提供 | 需本地 Unix 单用户与 SSH 端口转发（[离线统一工作台](browser.md)） |

:::{note}
本分发不含第三方受限专有二进制库（如外部闭源 Fortran 平衡库及专有 Green 表）；对明确不具备运行条件的外部工作流入口，系统坚持**显式报错拒绝或标记 `unevaluated`**，而不伪造数值结果。
:::

## 2. 物理与数学适用边界

1. **几何与坐标假设**：
   - `code/universal_pulse` 与各 1.5D 输运模块面向**轴对称托卡马克与球形环位形**，输入与导出坐标严格假定 **COCOS 17**。
   - 若外部文件使用其他 COCOS 约定（如 COCOS 11 或 2/3/5），须先行完成坐标转换后再进入反演与平衡检验，否则 Grad–Shafranov 源项符号支将不匹配。
2. **准静态与时间尺度边界**：
   - 逐步自由边界平衡演化与垂直位移 $n=0$ 线性稳定性分析均基于无惯性（或弱惯性修正）力平衡近似，适用于毫秒至秒级脉冲尺度；当增长率跃迁至微秒级快破裂区域时，须切换或交接至破裂/猝灭处理路径（参见[稳定性与控制](stability-and-control.md)）。
3. **封闭开关与台基外推边界**：
   - 耦合 SOL/偏滤器与 EPED 台基代理均具明确物理参数区间；若关闭 `allow_pedestal_fallback` 且运行点越出标定包络，求解器将按名拒绝而非静默外推；开启回退时，`fylite:trust_badge` 将如实下调状态为 `caution` 或 `degraded`。
4. **实验装置外推禁止**：
   - FyLite 内置的 `generic-d`、`generic-st`、`generic-iter` 仅为语法验证、回归测试与教学设计的合成装置模型，**不得替代任何真实装置的工程安全或工程磁体校核**。

## 3. 基准覆盖的诚实度量

`fy/meta/benchmark/revalidation.json` 记录最近一次对内核与代表性算例的静态与运行复核快照（更多说明见[基准测试与校准参考](../reference/benchmark.md)）：
- 当前快照统计为 `pass: 22`、`unevaluated: 44`。
- 任何因缺参考数据、缺外部装置语料或缺动态 `.so` 而未测的条目均计为 `unevaluated` 并单列统计，绝不混入通过率或通过数。
