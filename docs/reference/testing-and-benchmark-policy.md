---
title: 三仓测试与 Benchmark 管理规范 (Testing & Benchmark Policy)
---

# 三仓测试与 Benchmark 管理规范

本规范是 `fylite_kernel`、`fyDIDA` 与 `fylite` 之间物理测试算例、Benchmark 数据集及 CI 门禁划分的**唯一事实源（Single Source of Truth）**，适用于全部核心计算内核、诊断同化算子、宿主工作流及科研交付验收。

---

## 1. 顶层架构与单向依赖原则

1. **依赖方向约束**：三仓与数据层严格保持单向依赖链路：
   `spdata` → `fylite_kernel` → `fyDIDA` → `fylite`
2. **禁止反向依赖**：上游仓库（`fylite_kernel`、`fyDIDA`）的常规 CI 与物理基准测试**禁止反向依赖**下游仓库（例如引用 `fylite/scenario/`、`fy` 二进制或本机临时 `output/` 绝对路径）。
3. **归属分工铁律**：**谁拥有控制方程/统计模型，谁拥有其解析、收敛阶与冻结基准门；谁拥有跨领域工作流与用户入口，谁拥有端到端场景与多装置专项回归。**
   - **A 类（冻结参考表跨代码回归 → 留在 `fyKernel` / `fyDIDA`）**：基于 L1 `< 100 KB` 冻结参考表（CSV/JSON/deck）与纯 Rust 断言的跨代码对拍（如 `fyKernel/tests/gacode_regression.rs`、`torax_qlknn_regression.rs`、`fuse_iter_time_regression.rs`），保障改写求解器时的秒级/分钟级反馈。
   - **B 类（活体外部代码对拍 & 多物理端到端 V&V → 收归 `fylite`）**：需要驱动活体外部 Python/Fortran 参考码（如 CHEASE/FreeGSNKE/KEFIT/FyTok/TORAY/GENRAY）、L2 场景包或 L3 实炮语料的对拍验证，经 `fy` CLI / `fy-py` 统一收归 `fylite`。
4. **诚实度量红线**：严禁以静默 `skip` 掩盖架构断链（如缺失动态 `.so` 导致跳过），严禁将 `unevaluated`、`BLOCKED` 或未实现条目折算进通过率。

---

## 2. 三仓物理测试与 Benchmark 划分边界

| 维度 | `fylite_kernel`（纯物理内核层） | `fyDIDA`（诊断同化与 UQ 层） | `fylite`（应用宿主与场景集成层） |
| :--- | :--- | :--- | :--- |
| **核心测试对象** | 控制方程离散、单物理算子、数值收敛阶、局部守恒律、内核多物理耦合步进器 | 诊断正演模型、解析 JVP/VJP 导数、MAP/MCMC/ADVI 推断、UQ 校准、4D-Var 因果与守恒契约 | `fy` CLI / PyO3 SDK、`WorkflowGraph` DAG、6-IDS 导出、快照断点续算、全脉冲与实炮场景交付 |
| **应当纳入的算例** | ① **V1 解析基准**（Solov'ev、Newcomb、Chance 1978 $\delta W$、DKE vs Sauter/Redl、解析线圈力）<br>② **V2 数值阶与离散守恒**（网格/时间/空间收敛阶、粒子/热量/Poynting 守恒）<br>③ **V3 纯 Rust 冻结跨代码对拍**（对比 CHEASE、GACODE TGLF/NEO、QLKNN、TORAX、ASTRA、TORAY、GENRAY 的冻结参考表）<br>④ 独立 feature 边界构建（如 `--no-default-features --features equilibrium`） | ① **诊断正演 + 伴随/切线对拍**（磁测/TS/POINT/ECE/CXRS/MSE/Bolometry/VB/抗磁导数差分核验、$C^1$ 动边界弦求积精度）<br>② **推断与 UQ 数学契约**（GN-LM/Laplace/NUTS $\hat{R}$ & ESS / STL-ADVI / Schur 防泄漏留出 MEM-008 / 4D-Var 严格因果守卫）<br>③ **带内核耦合的轻量 M/D/K 合成算例**（`--features fylite`，基于仓内微型脱敏 fixture） | ① **公开算子与内置工作流回归**（`validation/cases/{module,workflow}/`，覆盖全部公开 `code/*` 与 `builtin:*` 非平凡物理正例 + 拒收负例）<br>② **宿主端到端系统契约**（`fy/tests/*.rs`：L0/L1/L2 编译、6-IDS 导出、续算逐位一致、缓存失效、原生 Workbench）<br>③ **内置装置标准场景回归**（`scenario/`：基于 `facts/builtin/` 的 `fyo/spo` 输入输出回归集；真实装置全脉冲与实炮专项集维护于私有 `fyFACTS` 数据仓） |
| **主要实现载体** | 纯 Rust `--lib` 单测 + `tests/*.rs` 集成测试（如 `gacode_regression.rs`、`torax_qlknn_regression.rs`、`fuse_iter_time_regression.rs`） | 纯 Rust `--lib` + 全部 `tests/*.rs`（`tools/ci.sh` 须全量运行，不得仅跑 `--lib`） | `tools/validate_physics.py` 声明式 JSON 算例 + `fy/tests/*.rs` + `tests/test_*.py`（SDK / PyO3 / Workbench） |
| **严禁放错的内容** | ❌ 依赖 `fy` CLI、`fylite/scenario/` 的完整脉冲剧本<br>❌ 依赖已退役 `libfylite_kernel.so` C-ABI 的 Python 回归<br>❌ 贝叶斯采样/诊断同化统计测试 | ❌ 无诊断观测的纯前向平衡或全脉冲演化算例<br>❌ 硬编码开发者本机绝对路径（如 `/path/to/workspace/.../output/`） | ❌ 重复验证 `fylite_kernel` 内部微算子收敛阶或 `fyDIDA` 采样器数学细节<br>❌ 仅查版本号（`physics: false`）或零源常数解占位 |

> **遗留迁移规则**：`fylite_kernel` 历史上依赖 `libfylite_kernel.so` 的 Python 对拍测试应逐步下沉为纯 Rust `tests/*.rs`（复用冻结参考表）或上移至 `fylite` 经 `fy` / `fy-py` 驱动，不得长期在内核仓保留大量 `pytest.skip`。

---

## 3. 测试数据三级管理规范（L1 / L2 / L3）

| 数据层级 | 体量与存放位置 | 校验与绑定机制 | 缺失/变更处理要求 |
| :--- | :--- | :--- | :--- |
| **L1：微型冻结 Fixture** | `< 100 KB`，随各仓库源码直接提交（如 `fylite_kernel/tests/data/reference/`、`fyDIDA/tests/fixtures/`、`fylite/validation/fixtures/`） | 直接纳入 Git 版本控制，核心关键切片登记 SHA-256 | Tier 1/2 CI 强制离线可用，零外部环境依赖 |
| **L2：场景级离线包** | `100 KB ~ 2 MB`，**仅存放于 `fylite`**（如 `fylite/scenario/` 下的内置装置标准输入与参考输出包；受限真实装置专项包归私有 `fyFACTS` 仓） | 在 `validation/cases/` JSON 的 `inputs` 字段强制登记 64 位小写 SHA-256，运行前逐字节校验 | 摘要不匹配直接标记 `BLOCKED`，拒绝继续执行 |
| **L3：外部实验炮号与大语料** | `> 2 MB` 或受装置数据许可限制（EAST / MAST-U / DIII-D / JET 原始切片、CGYRO 档案等），**严禁直接入 Git 仓** | 通过环境变量 `$FYLITE_CORPUS_ROOT`（或专用只读挂载目录）+ SHA-256 manifest 清单绑定，同时附带标准化标定证书（`fy validate --cert`） | 环境缺失外部语料时必须显式输出 `BLOCKED` 与缺失文件名清单；**严禁 `panic`，严禁静默跳过并伪装成 `PASS`** |

---

## 4. 单源基准账本、统一回执 Schema 与状态机规范

为消除 `fylite_kernel` 与 `fylite` 之间的“双账本”撕裂（上游已测但下游显示 `unevaluated` 或基准指纹停滞），三仓所有 CI / Benchmark / V&V 执行器统一输出符合 [`vv-receipt-schema.json`](vv-receipt-schema.json) 的 **`fy.vv-receipt/1`** 信封：

1. **`fyKernel` 拥有内核基准唯一事实源**：内核每次更新物理实现或基准测试，须随内核提交更新其纯 Rust 基准回执（`kernel-vv-receipt.json`，记录内核 `commit` SHA、逐项指标误差及五态判定结论）。
2. **`fyDIDA` 拥有诊断同化与资格回执**：通过纯 Rust `tests/vv_ledger.rs` 输出 `dida-vv-receipt.json`，将 `ShotQualificationLedger` 与实测资格门统一映射入五态账本。
3. **`fylite` 只消费、不重写内核基准**：当 `fylite` 对齐 `fy/Cargo.toml` 中的 `fy-kernel` 锁定修订时，应同步导入对应内核版本的基准回执至 `fy/meta/benchmark/kernel-vv-receipt.json`（由 `fylite:trust_badge` 内嵌消费），并在其上叠加宿主自身的 `module`/`workflow`/`special` 校验报告；多仓联调时由 `tools/ci-all.sh` 调用 `tools/aggregate_vv_receipts.py` 汇总为 `vv-summary.{json,md}`。
4. **统一五态判定语义**：
   - **`PASS`**：全部物理判据、守恒残差与跨步断言通过；
   - **`FAIL`**：执行异常、超差或拒收原因不符（CI 立即阻断合入）；
   - **`OPEN_DEFECT`**：经负责人评审确认、有明确边界与归因记录（`provenance` + 责任人 + 日期 + 复现指标）且暂许保留的已知缺陷，须与新回归失败严格区分；
   - **`BLOCKED`**：缺少 L3 外部语料、标定证书未签收、未迁移活体外部码对拍或硬件/异构条件不满足，**不计入通过数**；
   - **`STALE`**：对比基线或上游锁定 commit 已落后于当前被测代码修订号，须重跑后方可刷新为 `PASS` 或 `OPEN_DEFECT`。
5. **统一退出码与三仓 CLI 契约**：
   - **退出码**：`0` 全部选中项 `PASS`；`1` 存在任意 `FAIL`；`2` CLI 参数或清单格式错误；`3` 无 `FAIL` 但存在经登记的 `OPEN_DEFECT`；`4` 在 `--strict-release` 发版门禁下存在 `BLOCKED` 或 `STALE`。
   - **CLI 参数**：`fyKernel/tools/ci.sh`、`fyDIDA/tools/ci.sh`、`fylite/tools/ci.sh` 及总控 `fylite/tools/ci-all.sh` 统一支持 `--tier pr|merge|release`（兼容 `--quick`）、`--online`、`--receipt-dir <dir>` 与 `--no-local-patch`。

---

## 5. 三层 CI 触发矩阵与耗时预算

| 门禁层级 | 触发时机 | `fylite_kernel` | `fyDIDA` | `fylite` | 目标耗时 |
| :--- | :--- | :--- | :--- | :--- | :---: |
| **Tier 1：PR Quick** | 每次提交 / PR | `cargo check`（含独立 `equilibrium` feature）+ 解析/守恒单测 + `map_ownership` | `cargo test --lib` + 轻量 `tests/*.rs`（正演 JVP/VJP、因果守卫、schema） | `check_three_repo_locks.mjs` + `check_frontend.mjs` + Python SDK 单测 + `validate_physics.py` 快速子集 | **< 3 min** |
| **Tier 2：Merge Full** | 合入 `develop` / 主干 | 全量 Rust `tests/*.rs`（含 TGLF/NEO/CHEASE/TORAX/ASTRA 冻结跨代码门） | `--no-default-features`、`io`、`fylite` 全特征下 `--lib` + **全部 `tests/*.rs`**（含 NUTS/ADVI/4D-Var） | `cargo test --release`（`cli_core` + `cli`）+ `validate_physics.py --all`（100% 公开算子与预设覆盖） | **10–15 min** |
| **Tier 3：Nightly / Release Special** | 每日夜间 / 发版前 | 长耗时重基准（外循环耦合基准、高网格收敛阶扫描、`#[ignore]` 清单核查） | 外部 L3 语料实炮 M/D/K 资格门（EAST / MAST-U / DIII-D）+ `fyHPC` 异构等价对拍 | `validate_physics.py --suite special`（ITER/MAST-U/CFEDR/SPARC 全脉冲 + 实炮专项）+ 无 `.cargo/config.toml` 本地覆盖的干净发布构建 | **30–60 min** |

---

## 6. 新物理算例准入清单（Definition of Done）

向任意仓库新增物理测试或 Benchmark 算例前，必须满足以下全部条件：

1. **物理依据可追溯**：必须在测试文档或 `reference` 字段明确标明依据来源（解析解公式、已发表跨代码基准、独立守恒恒等式或带编号的实验炮号/标定证书）。
2. **拒绝“空壳占位”**：`fylite` 中标有 `"physics": true` 的算例**禁止**仅检查退出码、仅断言 `fyo_interface_revision`、或只使用零源平坦常数解替代非平凡偏微分方程测试。
3. **正例与拒收例成对完备**：公开算子必须至少配备 1 条非平凡物理正例（含守恒或精度上下界断言）和 1 条结构化参数/物理域拒收负例（断言错误类别或拒绝原因）。
4. **可复现与输入锁定**：所有输入文件必须满足第 3 节 L1/L2/L3 规范并附带 SHA-256 校验；运行目录隔离，不污染仓库源码树。
5. **文档与目录同步**：在 `fylite` 新增 `validation/cases/` 算例时须确认 `validate_physics.py --coverage-only` 覆盖通过，并在对应模块文档或本规范索引保持记录一致。
