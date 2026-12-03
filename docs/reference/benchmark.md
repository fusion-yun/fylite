---
title: 基准测试与校验参考 (Benchmark & Validation Reference)
---

# 基准测试与校验参考

FyLite 把基准溯源与物理校验分为清晰的三层：**基准元信息快照**（跟随原生构建进入可信度徽章）、**前端/物理/契约自动化门禁**，以及 **运行时 Fail-Closed 物理回执**。

## 1. 内置基准元信息快照（`fy/meta/benchmark/`）

每次通用脉冲执行生成的 `fylite:trust_badge`在编译期嵌入两份受版本控制的基准锚点文件：

| 文件 | 记录内容（当前检出快照） | 用途 |
| :--- | :--- | :--- |
| `kernel.json`（基准锚点元数据） | 内核基准锚点提交（`9ddcfc0bb...`，日期 `2026-11-02`） | 锁定标定对照所对应的物理核修订版本 |
| `revalidation.json`（复核统计快照） | 复核提交 `278466ae...`（日期 `2026-12-02`），统计摘要 `{"pass": 22, "unevaluated": 44}` | 记录代表性验证项的实测通过数与未评估数 |

:::{important}
**“未评估”不折算为“通过”**：任何因缺乏外部装置语料、第三方闭源参考库或对应实测数据而未执行的对照项，统一记为 `unevaluated` 并单列统计，绝不伪装成已通过。
:::

## 2. 仓库自动化验收门禁

提交前与本地 CI 统一由本地校验工具链 统筹调度以下三类静态与回归校验：

1. **三仓锁定与文档单一事实源**：
   - 验证 `Cargo.lock` 中 `sp-data`、`fylite_kernel` 与 `fy-dida`（至多一条）单实例约束及跨仓 Git 修订号一致性；
   - 验证交付锁定清单结构与 `sha256`；
   - 验证退役扁平文档不复存在，且顶层 `README.md`、`CHANGELOG.md`、`scenario/README.md`、`docs/INDEX.md` 及 `docs/guide/*.md` 内所有相对链接有效。
2. **离线工作台与前端资源校验**（`tools/check_frontend.py`）：
   - 核查 [`delivery/`](../../delivery/) 下门户、工作流与 DIDA 页面的静态资产与离线脚本完整性。
3. **Python 与 Rust 双特性矩阵单元测试**：
   - Python 3.14 标准库测试套件（`python3.14 -m unittest discover -s tests -p "test_*.py"`）；
   - Rust 特征组合检查：极简无 C 依赖构建 `cli_static`、无 DIDA 全数据层构建 `cli_core`（含 `static`）以及完整默认构建 `cli,static`（含 `diag_cli` 集成测试）。

## 3. 核心物理守恒与一致性质检原则

物理产出除了“程序不崩溃、迭代收敛”外，还受三类判据约束：
- **守恒定律**：计算域内有限数值性（无 `NaN`/`Inf`）、绝对温度与密度正定、二维 Grad–Shafranov 方程残差检验、热能平衡一致性与 $n=0$ 色散特征关系检验；
- **内部定义自洽**：网格坐标严格单调、一维 $\psi_N$ 端点精确对齐轴与边界值、体积与安全因子剖面约定自洽、COCOS 17 符号与角度（弧度制 `[-2π, 2π]`）匹配；
- **标定证书安全**：通过 [`tools/validate_calibration_cert.py`](../../tools/validate_calibration_cert.py) 强制要求 `shot > 0`、整数 `time_ns`、唯一正定 `sigma > 0`（及可选 SPD 协方差矩阵）与 `sha256` 署名摘要，不满足即拒绝进入同化流程。
