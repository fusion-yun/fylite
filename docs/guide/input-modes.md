---
title: 输入模式与装置契约 (Input Modes & Device Contract)
---

# 输入模式与装置契约

FyLite 通过原生可执行文件 `fy` 的统一前端与验证管线接收输入，确保命令行、Python SDK 与工作台看到同一套物理契约与单位检查。

## 1. 四级输入形态

`fy run` 支持从极简快捷参数到完备计算计划文档的四级渐进输入：

| 层级 | 命令行写法 | Python 入口 | 适用场景 |
| :--- | :--- | :--- | :--- |
| **L0 快捷模式** | `fy run 0d-design --device generic-d` | `fy.run("0d-design", ...)` / `fy.run("1.5d-evolve", ...)` / `fy.run("reconstruct", ...)` | 快速 0D 选型、1.5D 演化与单炮反演 |
| **L1 声明式配置** | `fy run pulse.toml`（支持 `.toml` / `.yaml`） | `fy.run("pulse.toml")` / `fy.data("toml", "pulse.toml")` | 可复现脉冲参数卡，强制 SI 键名与数值预检 |
| **L2 计划文档** | `fy run plan.jsonld --bind port=path` | `FyClient.host_call("prepare", ...)` | 多端口显式装配的 L2 计算计划文档（详见[场景与协议参考](../reference/scenario.md)） |
| **场景模板与预置** | `fy run <line> [<scenario>]` / `--preset <name>` | `fy.list("scenarios")` / `fy.run(...)` | 调用 `scenario/` 下命名场景模板与预设算例 |

### L1 配置结构（TOML / YAML）

L1 配置采用两层映射结构（[配置校验源码 `fy/src/l1_config.rs`](../../fy/src/l1_config.rs)），统一强制采用 **SI 单位**（温度 `[eV]` 除外，与 IMAS DD 保持一致）：

- **顶层必填/可选键**：
  - `mode`：`0d-design` | `1.5d-evolve` | `reconstruct`
  - `device`：装置标识（内置 `generic-d`、`generic-st`、`generic-iter`，或外部 `--facts` 中的装置名/清单路径）
- **`[plasma]` 等离子体几何与初值**：
  `ip_a`（`[A]`）、`b0_t`（`[T]`）、`te0_ev`（`[eV]`）、`ti0_ev`（`[eV]`）、`ne0_m3`（`[m^-3]`）、`r0_m`（`[m]`）、`a_m`（`[m]`）、`elongation`、 `delta_upper`、`delta_lower`、`n_cells`
- **`[heating]` 辅助加热功率 `[W]`**：
  `p_ec_w`、`p_nbi_w`、`p_icrh_w`、`p_lh_w`
- **`[time]` 时间窗与步长 `[s]`**：
  `t_start_s`、`t_end_s`、`dt_s`、`maximum_steps`
- **`[fidelity]` 各物理模块保真度层级**：
  `equilibrium`、`current`、`transport`、`fast_ions`、`pedestal_boundary`、`mhd`、`circuit`、`fuelling_radiation`（详解见[物理保真度参考](../reference/fidelity.md)）
- **`[physics_closure]` 闭合开关**：
  `predictive_particle_transport`、`multispecies_impurity_transport`、`coupled_sol_divertor`、`eped_pedestal_coupling`、`allow_pedestal_fallback`、`disruption_quench_handoff`
- **`[startup]` 击穿启动参数**：
  `burnthrough`、`v_loop_v`（`[V]`）、`prefill_pa`（`[Pa]`）
- **`[reconstruct]` 反演输入与先验**：
  `observations`、`probes`、`curvature_prior`、`shot`、`time_s`

:::{note}
任何非标准键名、旧式缩写（如 `ip` 替代 `ip_a`）或单位后缀缺失均会在编译到 L2 计划前被 L1 校验器直接拒绝，并提示对应的规范 SI 键名。可通过 `fy validate --plan pulse.toml --json` 离线预检而不触发计算。
:::

## 2. 测量、文件与 MDSplus 数据源绑定

1. **显式文件端口绑定**：
   - `--input <FILE>` 绑定目标场景模板的主输入端口（如 `measurements`、`points` 或 `equilibrium`）。
   - `--bind <port>=<path>` 显式指定任意命名输入端口（可重复）。
   - 支持的内容格式（自动识别内容魔数，不依赖扩展名）：JSON / JSON-LD、YAML、HDF5、netCDF、EFIT g-file / a-file 以及 IMAS HDF5 目录入口（详见[数据层参考](../reference/data-layer.md)）。
2. **外部装置语料与只读 MDSplus**：
   - **内置合成装置**：`generic-d`、`generic-st`、`generic-iter` 已嵌入 `fy` 二进制中，不依赖外部磁盘目录即可运行。
   - **外部装置语料**：使用 `--facts PATH`（前插至 `$FY_FACTS_PATH` 之前）加载实验装置描述与工程几何；**禁止通过炮号反推装置名**。
   - **只读 `mdsip` 取数**：未提供 `--input` 且语料未命中时，通过 `--mdsip <host[:port]>`（或 `$FYLITE_MDSIP_SERVER`）及装置清单执行只读取数；传 `--offline` 或 `$FYLITE_OFFLINE=1` 将严格禁止任何网络套接字打开。

## 3. 装置准备度与 COCOS 17 预检

在运行平衡、电路演化或反演前，建议使用 `fy validate` 核对输入文档的物理一致性：

```bash
fy validate --device generic-d --require-circuit --require-magnetics --json
fy validate --observations obs.json --json
```

预检器执行以下硬性契约：
- **COCOS 17**：装置与平衡文档须声明 `cocos == 17`（$\psi$ 按全匝或规范声明与符号支定义自洽）。
- **真空场强单位**：`tf/b_field_phi_vacuum_r/unit` 须严格等于 `"T.m"`。
- **磁测量命名与角度**：`magnetics/flux_loop` 与 `magnetics/b_field_pol_probe` 下所有通道须具备非空且唯一的 `name`；极向磁探针的 `poloidal_angle` 须以**弧度**给出且落在 $[-2\pi, 2\pi]$ 内（防止把角度制 `[deg]` 误作弧度制传入）。
- **线圈电流口径**：PF 线圈电流统一按**安培·总匝（A·turns）**描述，与电路方程及 `pf_active` 保持一致。
- **可选硬门槛**：`--require-circuit` 校验 PF 线圈电阻与被动壁结构就绪；`--require-magnetics` 校验磁通环与极向磁探针齐全；标定证书可通过 `fy validate --cert <cert.json> --json` 验证 `sigma > 0`、协方差正定性与 `sha256` 完整性。
