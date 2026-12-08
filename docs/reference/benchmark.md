---
title: 基准测试与校验参考 (Benchmark & Validation Reference)
---

# 基准测试与校验参考

FyLite 把基准溯源与物理校验分为清晰的三层：**基准元信息快照**（跟随原生构建进入可信度徽章）、**前端/物理/契约自动化门禁**，以及 **运行时 Fail-Closed 物理回执**。关于 `fylite_kernel`、`fyDIDA` 与 `fylite` 三仓之间的算例归属边界、L1/L2/L3 测试数据分级、单源基准账本及三层 CI 门禁规范，统一以 [三仓测试与 Benchmark 管理规范](testing-and-benchmark-policy.md) 为唯一事实源。

## 1. 内置基准元信息快照（`fy/meta/benchmark/`）

每次通用脉冲执行生成的 `fylite:trust_badge`（见 [`fy/src/pulse_snapshot.rs`](../../fy/src/pulse_snapshot.rs)）在编译期嵌入受版本控制的基准锚点与内核 V&V 回执文件：

| 文件 | 记录内容（当前检出快照） | 用途 |
| :--- | :--- | :--- |
| [`fy/meta/benchmark/kernel.json`](../../fy/meta/benchmark/kernel.json) | 内核基准锚点提交（`f138931cf...`，日期 `2026-12-08`） | 锁定标定对照所对应的物理核修订版本 |
| [`fy/meta/benchmark/kernel-vv-receipt.json`](../../fy/meta/benchmark/kernel-vv-receipt.json) | 上游 `fyKernel` `vv_ledger` 回执（`f138931cf...`，`PASS: 57, FAIL: 0, OPEN_DEFECT: 3, BLOCKED: 13`） | 编译期嵌入上游 `fyKernel` 各项集成与基准门状态 |
| [`fy/meta/benchmark/revalidation.json`](../../fy/meta/benchmark/revalidation.json) | 复核快照同步至 `f138931cf...`（日期 `2026-12-08`），历史统计摘要 `{"pass": 22, "unevaluated": 44}` | 记录代表性验证项的实测通过数与未评估数 |

:::{important}
**“未评估”不折算为“通过”**：任何因缺乏外部装置语料、第三方闭源参考库或对应实测数据而未执行的对照项，统一记为 `unevaluated` 并单列统计，绝不伪装成已通过。
:::

## 2. 仓库自动化验收门禁

提交前与本地 CI 统一由 [`tools/ci.sh`](../../tools/ci.sh) 统筹调度以下三类静态与回归校验：

1. **三仓锁定与文档单一事实源**（[`tools/check_three_repo_locks.mjs`](../../tools/check_three_repo_locks.mjs)）：
   - 验证 `Cargo.lock` 中 `sp-data`、`fylite_kernel` 与 `fy-dida`（至多一条）单实例约束及跨仓 Git 修订号一致性；
   - 验证交付锁定清单结构与 `sha256`；
   - 验证退役扁平文档不复存在，且顶层 `README.md`、`CHANGELOG.md`、`scenario/README.md`、`docs/INDEX.md` 及 `docs/guide/*.md` 内所有相对链接有效。
2. **节点库插件与旧前端清理校验**（[`tools/check_frontend.mjs`](../../tools/check_frontend.mjs)）：
   - 核查收敛至 [`fy/src/cli/workflow/mod.rs`](../../fy/src/cli/workflow/mod.rs) 的 `BUILTIN_VIEWS`、原生 `fy/src/serve/` 无头回环 API 模块与 `docs/assets/brand/` 权威品牌静态资产完整性，并确认已退役的 `delivery/` 目录、旧浏览器前端与独立 Node 服务端已清除。
3. **Python 与 Rust 双特性矩阵单元测试**：
   - Python 3.14 标准库测试套件（`python3.14 -m unittest discover -s tests -p "test_*.py"`）；
   - Rust 特征组合检查：极简无核纯引擎构建 `cli_static`、无核全数据纯引擎构建 `cli_core`（含 `builtin-dida`、`serve`）、无 DIDA 全物理构建 `cli_core,builtin-kernel` 以及完整默认构建 `cli,static`（含 `diag_cli` 集成测试）。

## 3. 核心物理守恒与一致性质检原则

物理产出除了“程序不崩溃、迭代收敛”外，还受三类判据约束：
- **守恒定律**：计算域内有限数值性（无 `NaN`/`Inf`）、绝对温度与密度正定、二维 Grad–Shafranov 方程残差检验、热能平衡一致性与 $n=0$ 色散特征关系检验；
- **内部定义自洽**：网格坐标严格单调、一维 $\psi_N$ 端点精确对齐轴与边界值、体积与安全因子剖面约定自洽、COCOS 17 符号与角度（弧度制 `[-2π, 2π]`）匹配；
- **标定证书安全**：通过 `fy validate --cert <CERT>` 强制要求 `shot > 0`、整数 `time_ns`、唯一正定 `sigma > 0`（及可选 SPD 协方差矩阵）与 `sha256` 署名摘要，不满足即拒绝进入同化流程。
