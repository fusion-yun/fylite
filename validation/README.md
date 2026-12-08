# 物理校验

使用选定的原生 `fy` 运行仓内声明的算例。完整门禁先执行单模块算例，再执行官方预设。它从该二进制读取实际目录，核对算例覆盖。三仓物理算例边界、L1/L2/L3 数据分级与准入标准以 [`docs/reference/testing-and-benchmark-policy.md`](../docs/reference/testing-and-benchmark-policy.md) 为准。

```bash
python3.14 tools/validate_physics.py list
python3.14 tools/validate_physics.py run --fy target/debug/fy --case eq.solovev.q0
python3.14 tools/validate_physics.py run --fy target/release/fy --suite workflow
python3.14 tools/validate_physics.py run --fy target/release/fy --coverage-only
python3.14 tools/validate_physics.py run --fy target/release/fy --all
```

每次运行写入新的 `target/validation/run-*/`。其中 `summary.json` 保存二进制身份、目录覆盖和逐例判据。每个算例目录保存源命令的日志及 `fy` 原生制品。测试要求使用离线输入，文件夹具的摘要随算例登记。

## 登记算例

在 `cases/module/` 或 `cases/workflow/` 添加 JSON。声明唯一 ID、套件、`argv`、`expect_exit` 和参考来源。以 `target` 登记公开算子 IRI 或内置预设名称。成功算例声明至少一条产物断言，拒绝算例须核对拒绝原因。使用 `{repo}` 引用冻结文件，`inputs` 存储仓库相对路径到 SHA-256 的映射。传给 `fy` 的输出路径由脚本分配。

判据用 `artifact` 和 JSON Pointer 定位数值或记录字段，指定单位、期望值或容差。支持相等、有限值、上下界、数值容差、跨制品比较、收支求和及量纲关系的乘积校验。物理算例的 `physics` 标记要求判据可以追溯到解析解、制造解、独立守恒关系或已登记参考。标注 `variants` 的算例必须显式选中相应模型分支。标注 `cross_step` 的算例须检查跨步输入或回读上游落盘制品。

退出码 `0` 表示所选算例和适用门禁通过。`1` 表示执行、物理判据或覆盖存在失败或阻塞。`2` 表示参数或算例清单错误。预设的结构预检、程序成功返回和科学判据各自记录。

## 当前验收边界

执行框架已纳入解析平衡、守恒关系、预设和数据制品回读算例。完整门仍以报告中的 `coverage.missing` 和 `coverage.missing_variants` 为准。部分公开算子的输入或输出契约不足以支撑计划中的物理判据。例如 ADAS 目录入口当前只发布物种清单，通用脉冲的两个内置预设当前只发布接口契约。

`scenario/` 目录下基于内置装置 `facts/builtin/`（`generic-d`、`generic-iter`、`generic-st`）的典型场景可通过 `python3 tools/verify_scenarios.py --fy target/debug/fy` 执行端到端 `fyo`/`spo` 输入输出回归。

真实装置的 1.5D 通用脉冲专项算例（`special.iter-15ma-univ`、`special.mast-u-st-univ`、`special.cfedr-15ma-univ`、`special.sparc-12t-univ`）已迁入私有 `fyFACTS` 仓的 `scenarios/validation-special/` 目录维护，不在本开源仓直接分发。

本仓 `cases/special/` 维护 4 个公开脱敏/解析端到端基准对标算例（`python3.14 tools/validate_physics.py run --fy target/debug/fy --suite special`）：
- `special.eq-solovev-e2e-benchmark`：65×65 固定边界 Solov'ev 平衡求解与形状/`li3`/MXH 几何分析端到端工作流；
- `special.pulse-15d-evolve-e2e`：1D/1.5D 芯部输运演化（含 L-H 转换事件定位、步长/方程误差预算比校验）；
- `special.ext-solovev-shm-e2e`：官方常驻 `shm-worker` Solov'ev 外部插件（`examples/plugins/solovev_shm`，零 `fy-kernel` 依赖，在 `cli_core` 下亦可通过）；
- `special.diag-reconstruct-e2e`：同时间片合成 M/D 平衡与电子温度剖面联合重构（含 `holdout-te-mid` 留出通道验证与 `mem008` 拟合锁定）。

实炮 M/D/K 诊断同化专项与 Challenge 盲测验证仍受 `fyDIDA` `FYDIDA-01..06` 标定证书与独立签收门控，待证书齐备后按同等契约增补至 `cases/special/`。

快速 CI 运行 Solov’ev 正例和网格拒绝例。完整 CI 使用锁定依赖的发布构建执行 `--all`（`--suite special` 可单独按专项执行）。本地 Cargo 路径覆盖可用于开发验证，发布报告应绑定无覆盖构建的制品。当前 `fy/Cargo.toml` 与 `fyDIDA/Cargo.toml` 已对齐锁定至包含 `module_catalog` 的内核修订，可支撑无覆盖构建核验。

预设诊断算例覆盖合成 M/D 观测、留出通道及 UQ 产物，并断言缺少源项时 K 层回执为阻塞。续跑回归覆盖相对路径原解析目录、未改输入复用、源文件原路径更新，以及输出文件删除或损坏后的重建。
