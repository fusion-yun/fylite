---
title: 能力与边界 (Capabilities & Limits)
---

# 能力与边界

本页明确说明当前版本的 FyLite **能算什么、什么需要外部工件或实验数据、以及物理与数值模型在何处显式止步**，避免把测试占位或不可运行分支误当作现成能力。

## 1. 开箱即用 vs. 需要外部工件

| 能力域 | 默认全功能构建（`cli,static`） | 纯引擎与外部依赖说明 |
| :--- | :--- | :--- |
| **通用工作流 DAG、`spdata_*`、`--plugin` 与 `tight_coupling`** | **全构建内置支持** | 纯引擎 `cli_core` / `cli_static` 下无需 `fy-kernel` / `fy-dida` 即可运行 |
| **0D 脉冲设计 & 1.5D 脉冲演化**（`0d-design`, `1.5d-evolve`, `L1 TOML/YAML`） | **内置支持**（需启用可选特性 `builtin-kernel`） | 默认带 `generic-d`、`generic-st`、`generic-iter` 三台合成装置；实际装置需 `--facts <dir>` |
| **装置就绪度与观察量预检**（`fy validate` / `code/device_check`） | **内置支持**（完整门控需 `builtin-kernel`） | 校验 COCOS 17、单位 `T.m`、探针唯一性与弧度角域；无 `builtin-kernel` 时保留格式与基础结构校验 |
| **诊断数据同化与 UQ**（`fy run diag ...` / `assimilate` / `uq`） | **内置支持**（需含默认 `diag` 特性） | `cli_static` / `cli_core` / 仅 `builtin-dida` 不含；实验拟合需提供观测与误差/标定文档 |
| **IMAS DD 4.1.1 数据层**（`fy data ...`） | **内置支持**（`cli,static` / `cli_core,static` 含 HDF5/netCDF/Zarr/HTTP/MDSplus） | `cli_static` 仅保留 JSON/YAML/g-file/a-file/MDSplus |
| **完整内核代码目录**（62 项 `code/*` 算子 + `fy run diag` 同化门） | **可选内置**（`builtin-kernel` / `diag` 特性静态编入） | 无需外挂动态库；未启用 `builtin-kernel` 时 `list kernel` 返回空列表，可用 `--plugin` 挂载外部模块 |
| **SpWorkbench 节点库回环接口**（`fy serve`） | 需启用 `serve` 特性编译（`--features serve`）；默认 `cli,static` 不含 | 原生 Rust 无头回环 API 宿主（`127.0.0.1`），Fail-closed 禁止 `ext/*`，不包含独立浏览器前端（[SpWorkbench 节点库集成](browser.md)） |

:::{note}
本分发不含第三方受限专有二进制库（如外部闭源 Fortran 平衡库及专有 Green 表）；对明确不具备运行条件的外部工作流入口，系统坚持**显式报错拒绝或标记 `unevaluated`**，而不伪造数值结果。
:::

## 2. 物理与数学适用边界

1. **几何与坐标假设**：
   - `code/universal_pulse` 与各 1.5D 输运模块面向**轴对称托卡马克与球形环位形**，输入与导出坐标严格假定 **COCOS 17**。
   - 若外部文件使用其他 COCOS 约定（如 COCOS 1/2/3/5/11），可通过 `fy data <input> --from-cocos <S> --to-cocos 17 [-o <out>]` 显式完成可审计的坐标转换后再进入反演与平衡检验（需显式声明源 COCOS，系统从不隐式猜测并会校验 $\sigma_{Bp}$ 符号一致性）；否则 Grad–Shafranov 源项符号支将不匹配。
2. **准静态与时间尺度边界**：
   - 逐步自由边界平衡演化与垂直位移 $n=0$ 线性稳定性分析均基于无惯性（或弱惯性修正）力平衡近似，适用于毫秒至秒级脉冲尺度；当增长率跃迁至微秒级快破裂区域时，须切换或交接至破裂/猝灭处理路径（参见[稳定性与控制](stability-and-control.md)）。
3. **封闭开关与台基外推边界**：
   - 耦合 SOL/偏滤器与 EPED 台基代理均具明确物理参数区间；若关闭 `allow_pedestal_fallback` 且运行点越出标定包络，求解器将按名拒绝而非静默外推；开启回退时，`fylite:trust_badge` 将如实下调状态为 `caution` 或 `degraded`。
4. **实验装置外推禁止**：
   - FyLite 内置的 `generic-d`、`generic-st`、`generic-iter` 仅为语法验证、回归测试与教学设计的合成装置模型，**不得替代任何真实装置的工程安全或工程磁体校核**。

## 3. 基准覆盖的诚实度量

[`fy/meta/benchmark/kernel-vv-receipt.json`](../../fy/meta/benchmark/kernel-vv-receipt.json) 与统一回执聚合器 [`tools/aggregate_vv_receipts.py`](../../tools/aggregate_vv_receipts.py) 采用 `fy.vv-receipt/1` 五态模型（`PASS` / `FAIL` / `OPEN_DEFECT` / `BLOCKED` / `STALE`）记录最新单源复验结果（更多说明见[基准测试与校准参考](../reference/benchmark.md)）：
- 当前上游 `fyKernel` 回执统计为 `PASS: 60`、`FAIL: 0`、`OPEN_DEFECT: 0`、`BLOCKED: 14`、`STALE: 0`（已替代历史 `revalidation.json` 静态快照）；其中宿主跨代码对拍与受限 L3 语料项交由 `fylite` 与 `fyDIDA` 回执单独跟踪。
- 任何因缺参考数据、缺外部装置语料或本地构建未覆盖而未测的条目均严格计为 `BLOCKED`（或由宿主消费端按规范标注未评估），绝不混入通过率或通过数。
