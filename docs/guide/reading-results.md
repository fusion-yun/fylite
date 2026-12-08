---
title: 结果怎么读 (Reading Results)
---

# 结果怎么读

FyLite 每次运行（以及每次组合后拒绝）都会将输入快照、计算计划、IDS 输出与可信度凭据结构化落盘，帮助使用者快速区分“求解收敛”“带回退通过”与“条件不满足被拒绝”。

## 1. 运行记录目录结构

通过 `fy run ... -o <dir>`（或默认写至 `$FYLITE_RUN_DIR/<timestamp>-<scenario>/`）生成自包含记录目录：

```text
<record-dir>/
├── plan.jsonld             # 经 compose 后的标准计算计划文档（L2 Plan）
├── record.jsonld           # 标准运行记录（状态、内核标识、阶段回执、可信度徽章）
├── summary.fyo.jsonld      #（随场景与 --format 而异）IMAS DD 4.1.1 IDS 输出文档
├── equilibrium.fyo.jsonld  # 平衡位形 IDS
├── core_profiles.fyo.jsonld# 一维温度/密度/安全因子剖面 IDS
└── pulse-snapshot.json     # 长脉冲自适应快照（Fast / 全图传输，默认每 1800 s 及完成时写入）
```

- 通过 `--format jsonld|hdf5|netcdf|imas-hdf5` 可直接以 HDF5、netCDF 或标准 IMAS HDF5 目录（`imas/master.h5` + 每 IDS 一个 `.h5`）写出结果。
- 随时可用 `fy data info <file>` 查看文档包含的 IDS、occurrence 编号与前 40 条叶子字段；用 `fy data <file> --select <ids/path>` 抽取 JSON 子树；用 `fy data <file> -o <out>` 转换为 EFIT g-file、netCDF 或 `imas-hdf5`。

在 Python SDK 中，`FyResult` 自动加载目录或内联记录（见[Python 用法](python.md)）：
- `res.ids_names` 与 `res.ids(name)`：按 IDS 名提取完整 IDS 树文档。
- `res.scalars`：提取标量汇总。
- `res.to_numpy(ids_name, path)` / `res.to_xarray(ids_name)`：按需导出数值数组，不强绑可选科学包。

## 2. 可信度徽章（`fylite:trust_badge`）

对于 `code/universal_pulse` 等通用脉冲路径，记录中嵌入规范化徽章对象（schema `"fylite.trust-badge/1"`），可在 `record.jsonld` 或 Python `res.trust_badge` / `res.trust_summary()` 中读取：

| 字段 | 含义与常见取值 | 判读要点 |
| :--- | :--- | :--- |
| `tier` | 执行保真层级（如 `Fast` 等） | 明确实际执行的物理近似档位，不与高保真档混同 |
| `status` | `verified` \| `caution` \| `degraded` | `verified` 表示守恒残差与数值门控全通；`caution` / `degraded` 明示触发了回退或约束报警 |
| `conservation` | 能量、粒子数与磁通守恒残差块 | 核查相对漂移是否落在当前求解器容差内 |
| `domain` | 物理假设与有效域核查 | 识别参数或台基/密度极限是否越出模型有效范围 |
| `solver` | 步长、迭代步数与收敛判定信息 | 判断是否出现步长压缩到底、上限截断或残差未达标 |
| `benchmark` | 锚定的基准校验快照信息 | 引用 [`fy/meta/benchmark/kernel.json`](../../fy/meta/benchmark/kernel.json) 与 [`fy/meta/benchmark/kernel-vv-receipt.json`](../../fy/meta/benchmark/kernel-vv-receipt.json) 中的单源基准校验状态 |

:::{important}
FyLite 的核心准则：**宁可在 `trust_badge` 中如实标明 `caution` / `degraded`，也绝不静默降级后伪装成全精度结果**。任何回退开关（例如 `allow_pedestal_fallback`）触发时，状态与回执都会显式留痕。
:::

## 3. 物理回执与检查点

- **边界与闭合回执**：启用耦合 SOL/偏滤器或破裂猝灭交接时，记录会携带对应 `sol_receipt`、`quench_receipt` 等结构化回执，给出功率分配、分离面状态与触发阈值，供独立审计。
- **自适应检查点**：开启 `--snapshot-every <SECONDS>`（默认 `1800`）时，长脉冲运行会在验收时间窗保存经过校验的 `pulse-snapshot.json`，可通过 `fy run ... --resume <SNAPSHOT>` 续算；面向历史演化运行记录的延续可使用 `--resume-from <RECORD|DIR>`（并在显式知情下按需使用 `--allow-kernel-drift` / `--allow-lag-reset`）。

## 4. 按名拒绝与退出码语义

| 退出码 | 发生阶段 | 是否写记录目录 | 典型原因与排查 |
| :---: | :--- | :---: | :--- |
| `0` | 完成 | 是 | 求解正常完成（仍需核对 `trust_badge` 与守恒指标） |
| `2` | CLI 参数 / `compose` / L1 校验 | 否 | 参数拼写错误、L1 非 SI 键名、计划语法错误或 `offline` 模式下缺少本地输入 |
| `1` | `device` / `measurements` / `kernel` | **是** | 组合成功但门控按名拒绝：`record.jsonld` 写入精确的拒绝 `stage` 与诊断消息；Python SDK 抛出携带 `.stage` / `.record` 的 `FyError` |

遇到拒绝时，优先查看 `record.jsonld` 中的 `stage` 字段与消息详情，并使用 `fy validate` 与 `fy doctor --json` 定位缺失数据或外部内核库配置。
