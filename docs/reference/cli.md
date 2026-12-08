---
title: 命令行参考 (CLI Reference · `fy`)
---

# 命令行参考（`fy`）

原生可执行文件 `fy`（命令定义源为 [`fy/cli.json`](../../fy/cli.json)）是 FyLite 唯一且统一的命令行入口，顶层收敛为**六个正交核心动词 + `help`**（共 7 个一级入口）：`run`、`data`、`list`、`validate`、`doctor`、`serve`、`help`。

入口 `fy/src/main.rs` 直接复用 **`sp_data::cli::App::from_spec`** 统一承载 `--version`、解析前启动横幅（`before_parse`）、`Spec` 解析、`FY_` 环境变量前缀、预挂载的 `data`（`sp_data::cli::data::run`）与顶层命令路由（并对 `run diag` 保留对 `fy/src/cli/diag.json` 子命令规格的透传）。

:::{note}
单算子/节点库同源配置与回环接口请参见 [SpWorkbench 节点库集成](../guide/browser.md)。
:::

## 顶层命令架构与旧命令迁移

| 一级命令 | 职责边界 | 子命令 / 目标形式 | `cli_core` 无内置核构建可用性 |
| :--- | :--- | :--- | :--- |
| **`run`** | **唯一计算执行入口** | `<plan\|workflow\|builtin:*\|code/*\|->`；领域与算子子任务 `run <design\|eq\|pulse\|diag\|op\|plan\|resume\|inspect>` | 通用工作流、`builtin:data/*`、`ext/*` `--plugin`、`op`/`plan`/`resume`/`inspect` 可用；`design`/`eq`/`pulse`/`diag` 返回 `ERR_SCOPE` |
| **`data`** | **唯一数据与装置资产入口** | 文件/格式转换/COCOS、子命令 `info`/`fingerprint`/`tables`/`verify-record`/`restore-record`，以及装置包管理 **`data facts <action>`** | 完全可用 |
| **`list`** | **唯一只读资源发现入口** | `devices`、`experiments`、`scenarios`、`presets`、`facts`、`kernel`、`platform`、`lines`、`builtins`、`ops` | 完全可用（`kernel` 报告 `loaded=false`） |
| **`validate`** | **唯一静态预检入口** | `--device`/`--plan`/`--observations`/`--cert`，以及工作流校验 **`validate workflow`** | 完全可用 |
| **`doctor`** | **唯一环境诊断入口** | 无子命令（支持 `--facts` / `--cases` / `--kernel` / `--json`） | 完全可用 |
| **`serve`** | **唯一常驻服务 / 桥接入口** | 默认与 `serve [http]`（loopback HTTP，需 `--features serve`）；**`serve stdio`**（JSONL 进程桥接，取代旧 `host`） | `serve stdio` 完全可用；HTTP 需 `--features serve` |
| **`help`** | **统一帮助入口** | `fy help [command...]`（与 `-h` / `--help` 同源） | 完全可用 |

### 旧命令迁移动作与扩展规则

已退役的一级命令从 `fy/cli.json` 的 `"commands"` 中移除（仅保留在 `"retired"` 映射表给出明确错误迁移提示，不做静默兼容跳转）：
- `design` → `fy run design` · `eq` → `fy run eq` · `pulse` → `fy run pulse` · `diag` / `dida` → `fy run diag`
- `workflow` / `module` → `fy run`（其中 `workflow builtins` → `fy list builtins`、`workflow ops` → `fy list ops`、`workflow validate` → `fy validate workflow`、`workflow {run}` → `fy run`、`workflow {op,plan,resume,inspect}` → `fy run {op,plan,resume,inspect}`）
- `facts` → `fy data facts` · `host` → `fy serve stdio` · `workbench` → `fy serve`

扩展规则：新增物理域/求解器注册为 `builtin:*` 工作流、`code/*`/`ext/*` 算子或挂入 `fy run <domain>`；新增数据/包操作挂入 `fy data`；新增查询目录挂入 `fy list`；新增静态校验项挂入 `fy validate`；新增传输协议挂入 `fy serve <transport>`，不新增顶层动词。

## 全局选项

以下选项可在任意一级或二级子命令前后传入：

| 选项 | 环境变量替代 | 说明 |
| :--- | :--- | :--- |
| `-h`, `--help` | — | 输出当前命令或子命令的用法帮助并退出 |
| `--nobanner` | `FY_NO_BANNER=1` | 抑制启动横幅输出（通知仍保留）；脚本读取 `--json` 时建议始终传入 |
| `--version` | — | 在任意位置打印单行构建身份并退出：`<VERSION>+<commit> <flavour> <mode> <link> sp=<ver> kernel=<ver\|external\|none>`（无 `builtin-kernel` 时为 `kernel=none`） |

## 退出码语义

| 退出码 | 含义 |
| :---: | :--- |
| `0` | 命令成功执行并完成输出（运行记录仍需结合 `fylite:trust_badge` 判读可信度） |
| `1` | 计划已组合但在 `device`、`measurements` 或 `kernel` 阶段被门控拒绝（运行记录目录仍会落盘拒绝 `stage` 与消息） |
| `2` | CLI 参数错误、L1 配置校验失败、`compose` 阶段拒绝或无记录的用法错误 |

---

## 1. `fy run`（统一执行与领域子命令）

```text
fy run [<target>... | builtin:<name> | -] [-c <SPEC>] [--from-record <DIR>] [--param <K=SPEC>] [options]
fy run <design|eq|pulse|diag|op|plan|resume|inspect> [options]
```

`fy run` 统一承接多节点 `WorkflowGraph` DAG、内置领域工作流、单物理/数据算子（`operator: <name>` 自动升格为 1 节点 `WorkflowGraph`）、外部物理模块（`--plugin`）以及四大物理领域子命令（`design` / `eq` / `pulse` / `diag`），基于 `fylite` 本地的 `workflow_engine`：
- **`SpDataExecutor`**（`code/spdata_{read,convert,merge,write}`）：始终内置，零 `fyKernel` 依赖；
- **`KernelExecutor`**（`fy_kernel` `code/*`）：仅在启用 `builtin-kernel` 特性时注册；
- **`DidaExecutor`**（`fyDIDA` `code/dida_*`）：仅在启用 `diag` 特性时注册；
- **`ExternalProcessExecutor`**（`ext/*`）：由用户显式通过 `--plugin` / `FYLITE_EXTERNAL_OPS` 加载，支持 `cli` 与 `shm-worker` 两种传输协议（参见 [外部物理模块接口规范](external-operators.md)）。
- 上游 `spdata`（`sp-doc` / `sp-data`）仅提供静态 `WorkflowGraph` 契约、Flat Tree / 检查点 / 门协议 / 耦合框架及 IO 原语。

支持四类等价输入源：
- **文档路径**：`<file>`（`.jsonld` / `.json` / `.yaml`）；
- **内置领域工作流（`builtin:<track>/<name>`）**：共 33 项预设（含 7 项多步跨领域 DAG），涵盖 `design/*`、`eq/*`（含自由边界、电磁力、自由边界回路演化及多步 `eq/solve-and-analyze`、`eq/analyze-file`、`eq/breakdown-and-forces`、`eq/solve-and-bootstrap`、`eq/solve-and-ec`）、`pulse/*`（含 H&CD、ICRH、NBI、自举电流、湍流闭合、1D 输运、SOL、台基、ADAS 辐射、`core-edge` 与聚变产额）、`diag/*` 与 `data/*`（多步 `data/convert`、`data/merge`），如 `fy run builtin:pulse/sol`、`fy run builtin:eq/breakdown-and-forces`、`fy run builtin:eq/solve-and-ec --bind step_1.equilibrium=seed:solovev-eq`；`fy list builtins` 与 `fy run plan builtin:<name>` 会列出 `REQUIRED` 覆盖提示与 `Example` 命令，`fy run` 终端输出会按步摘要关键物理量；同时 `fy run design/eq/pulse/diag` 均支持 `--emit-workflow` 输出等价 `WorkflowGraph` JSON-LD；
- **行内规格（`-c` / `--spec`）**：如 `fy run -c 'operator: rf_ray, toroidal_angle_deg: 15'` 或 `fy run -c '{"operator":"pedestal"}'`；
- **标准输入管道（`-` 或非 TTY 管道）**：如 `fy run op pedestal --template | fy run - --from-record out/rec/`。

与工作流/算子配套的命令分布在正交职责入口：`fy list builtins`、`fy list ops`、`fy validate workflow` 负责查询与预检；`fy run` 下的 `op <name> [--template|--json]`、`plan`、`resume` 与 `inspect` 负责算子模板与 DAG 规划/续跑/查验。其中 `fy run resume --resume-from <DIR>` 按拓扑顺序核对每个节点的 `operator + settings + resolved_inputs` SHA-256 指纹，命中且记录状态为 `succeeded` 时直接复用上游输出端口并跳过重复执行；`--param <step_id>.<key>=<lo:hi:n|v1,v2>` 支持跨节点 1D/2D 混合 DAG 扫描。

`fy run` 同时继续兼容以下四类 `<target>` 形态：
- **L0 快捷模式**：`0d-design`、`1.5d-evolve`、`reconstruct`；
- **L1 配置文件**：`.toml` / `.yaml`（如 `fy run pulse.toml`）；
- **L2 计划文档**：一张或多张 `spo:ComputationPlan` JSON-LD 文档；
- **传统场景线**：`<line> [<scenario>]`（`analysis` 默认 `reconstruction`，`model` 默认 `evolve`）。

### 主要选项

| 选项 | 说明 |
| :--- | :--- |
| `--device <NAME\|PATH>` | 内置装置（`generic-d`、`generic-st`、`generic-iter`）、`facts` 中的装置名或清单文件路径 |
| `--shot <SHOT>` | 实验炮号（用于语料查找或 `mdsip` 取数，不用于推测装置名） |
| `--time <T>` | 时刻或时间窗选择 |
| `--preset <NAME>` | 应用 `scenario/` 中命名预设配置 |
| `--plan <FILE>` | 附加计划文档（可重复） |
| `--input <FILE>` | 绑定目标场景模板主输入端口（`measurements` / `points` / `equilibrium`） |
| `--bind <port=path>` | 显式绑定命名输入端口（可重复） |
| `--code <IRI>` | 多入口计划中指定执行的代码 IRI |
| `-c, --spec <SPEC>` | 行内 workflow 或单算子规格字符串（YAML、逗号短写 `operator: ...` 或 JSON） |
| `--from-record <RECORD\|DIR>` | 从既有运行记录提取冻结背景（`equilibrium` / `core_profiles` / `device` 等） |
| `--param <[STEP.]NAME=SPEC>` | 1D/2D 敏感性扫参轴（`[step_id.]key=v1,v2,...` 或 `[step_id.]key=lo:hi:n`，最多 2 轴；多节点 DAG 需指定 `<step_id>.`） |
| `--cases <PATH>` | 前插场景语料根路径至 `$FY_CASES_PATH` 之前（可重复） |
| `--facts <PATH>` | 前插装置事实语料根路径至 `$FY_FACTS_PATH` 之前（可重复） |
| `-o, --record <DIR>` | 指定运行记录输出目录（默认 `$FYLITE_RUN_DIR/<timestamp>-<scenario>/`） |
| `--format <FMT>` | 输出数据集格式：`jsonld` \| `hdf5` \| `netcdf` \| `imas-hdf5` |
| `--plugin <MANIFEST\|DIR>` | 加载外部物理模块 `spo:CapabilityDeclaration` 清单或目录（可重复；亦可用 `FYLITE_EXTERNAL_OPS`） |
| `--replace-op <[STEP=]OP>` | 将 `builtin:*` 或工作流中指定步骤的内置算子替换为外部/等价兼容算子（单步工作流可省略 `<STEP>=`） |
| `--kernel <PATH>` | 历史兼容选项（启用 `builtin-kernel` 时物理核已静态链接，传入外部 `.so` 路径将被拒绝；无 `builtin-kernel` 时不支持动态加载） |
| `--snapshot-every <SECONDS>` | Fast 通用脉冲与全图输运的快照周期（默认 `1800` 秒，及结束时各写一次） |
| `--resume <SNAPSHOT>` | 从已校验的 `pulse-snapshot.json` 恢复续算 |
| `--resume-from <RECORD\|DIR>` | 从既有运行记录 `record.jsonld` 或目录延续演化或原生检查点 |
| `--allow-kernel-drift` | 允许演化延续时跨内核版本并在溯源中显式记录 |
| `--allow-lag-reset` | 允许 `--resume-from` 在缺少滞后数组时复位 `lag_reset=1` 并记录溯源 |
| `--mdsip <HOST[:PORT]>` | 指定 `mdsip` 只读服务器，覆写 `$FYLITE_MDSIP_SERVER` 与装置清单 |
| `--mds-user <NAME>` | 指定 `mdsip` 用户名（默认 `$FYLITE_MDSIP_USER`，其次 `$USER`） |
| `--timeout-ms <MS>` | `mdsip` 请求超时毫秒数（默认 `10000`） |
| `--offline` | 严禁打开网络套接字；测量仅从 `--input` 或本地语料解析（等效 `$FYLITE_OFFLINE=1`） |
| `--dry-run` | 仅组合并打印计划与解析表，不取数、不加载内核 |
| `--grid <NAME=V1,V2,...>` | 显式二维参数扫描（须精确给出两个轴）；逐格运行入 `<record>/cell-r<i>-c<j>/` 并写出 `scan.jsonld` |
| `--json` | `--dry-run` 时输出计划 JSON；运行模式下将完整记录及数据集内联输出到 stdout |
| `--quiet` | 抑制进度输出行 |

场景标量参数可按以下任一等价形式传入（参数名中的 `-` 与 `_` 等价）：
`key=value`、`--key=value`、`--key value`、`--key`（置 `true`）、`--no-key`（置 `false`）。

对多步 `WorkflowGraph` 工作流，`fy run` 支持按 `<step_id>` 前缀覆盖单步参数与输入端口：
`<step_id>.<key>=<value>`（或 `<step_id>.inputs.<port>=<value>`）以及 `--bind [<step_id>.]<port>=<path>`。输入端口与 `spdata_read` 路径支持四类内置诊断/物理种子 URI：`seed:solovev-eq`（Solov'ev 平衡）、`seed:core-profiles`（1D D-T 核心剖面）、`seed:pf-currents`（`generic-d` 14 通道 PF 线圈安匝）与 `seed:ec-launchers`（110 GHz X-mode ECRH 发射器），如 `--bind equilibrium=seed:solovev-eq`、`--bind discharge=seed:pf-currents`、`--bind core_profiles=seed:core-profiles`、`--bind ec_launchers=seed:ec-launchers` 或 `step_1.path=seed:solovev-eq`，无需先手动生成外部文件。

---

## 2. `fy list`

```text
fy list <command> [...] [--facts PATH]... [--cases PATH]... [--kernel PATH] [--json|--format json]
```

只读检索当前构建与语料可用资源，支持 10 条子命令：

| 子命令 | 返回内容 |
| :--- | :--- |
| `devices` | 装置标识、简介、声明许可、携带 IDS 与来源根（`<buildin>` 表示内置于二进制） |
| `experiments` | 语料中的实验炮号条目的装置、炮号、时间片与来源根 |
| `scenarios` | 场景模板名、所属场景线、对应代码 IRI、参数表及端口定义 |
| `presets` | 场景语料中命名预设（算例名、代码 IRI、声明装置、根路径） |
| `facts` | 当前生效的装置事实检索路径顺序与内置条目统计 |
| `kernel` | 启用 `builtin-kernel` 时列出代码表（`codes`）及其 `kind`、`entry`、`gloss` 与参数元信息；无 `builtin-kernel` 时明确提示内置核已禁用（`loaded=false`） |
| `platform` | 平台 HTTPS 根地址、信任证书与令牌授予元信息（只读，不显露令牌原文） |
| `lines` | 场景线列表（`analysis`、`model`）及其默认场景模板与 ConOps 标识 |
| `builtins` | 内置领域工作流目录（`--track design\|eq\|pulse\|diag\|data`） |
| `ops` | 当前构建内置与 `--plugin` 外部算子目录（`--domain` / `--all`） |

---

## 3. `fy data`

```text
fy data [FILES]... [options] [--facts PATH]...
fy data <subcommand> [...] [--facts PATH]...
```

统一数据层命令（当前内置数据字典 **IMAS DD 4.1.1**，与 `sp data` 共用统一前端，支持直接路径工作流、5 个数据查询/辅助子命令及 `data facts` 装置包生命周期管理；详参[数据层参考](data-layer.md)）：

- `fy data <files>... [--input SOURCE]... [-o <out>] [--format json|geqdsk|hdf5|netcdf|imas-hdf5|zarr|onetwo] [--layout fyo|imas] [--from ...] [--policy error|keep|overwrite] [--merge-key KEY] [--select ids[/path]]...`：统一读写、选取、多文档合并、本地/只读装配（`--from assembly`）与装置信息补全。
- `info <file>... [--json|--format json] [--summary]`：按内容魔数探测格式与布局（`fyo` / `imas`），列出 IDS 及前 40 条叶子，或以 `--summary` 输出有界摘要 / 批处理汇总。
- `fingerprint --device <name|machine.jsonld> --ids a,b --shot N [--list]`：通过 `getnci` 散列 MDSplus 节点 `TIME_INSERTED` 时间戳（不拉取信号波形）。
- `tables [--json|--format json]`：打印内置 IMAS DD 版本及全部受支持 IDS 名称清单。
- `verify-record <record>`：校验证件（workflow record）中已观测本地输入文件的 SHA256。
- `restore-record <record> --source-index N --output PATH`：校验哈希后从工作流记录恢复指定索引的本地原始输入到新文件。
- `facts <resolve|inspect|verify|get|install|status|activate|init-device>`：装置 facts 包解析、拉取、校验、激活与 `init-device` 跨装置卡脚手架（原 `fy facts` 已合并至此）。

---

## 4. `fy run diag`

仅在含 `diag` 特性的构建中可用（`diag = ["builtin-dida", "builtin-kernel", "fy-dida/fylite"]`，默认 `cli,static` 已开启；`cli_core` / `cli_static` / 仅 `builtin-dida` 未开启时会明确以 `ERR_SCOPE` 退出）。内部直连 `fyDIDA` 诊断同化、M/D/K 阶梯重构、`compare` 确定性比对与 UQ 门（原 `fyKernel` 内 `code/kinetic` 及 8 项诊断/反演门已退役并统一迁移至 `fyDIDA` / `code/dida_reconstruct` / `fy run diag`；自由边界平衡求解器继续保留在 `fyKernel`），支持以下 14 个核心子命令（含 `ingest`/`fit`/`smooth`/`replay` 规范别名）：

- **重构、检查、比对与规划**：`reconstruct`、`reconstruct-temporal`（别名 `smooth`）、`inspect <RECORD> [--stage M|D|K] [--compare DIR]`、`compare <SUBJECT> <REFERENCE> [--sawtooth FILE]`、`validate`、`plan`、`replay-plan`（别名 `replay`）
- **诊断摄入与拟合**：`ingest-diagnostic`（别名 `ingest`）、`inspect-thomson`、`fit-point`、`fit-thomson`、`fit-magnetic`（别名 `fit` 统一按 `--diagnostic` 分发）
- **综合同化与 UQ**：`assimilate`、`uq`

> [!NOTE]
> `fy run diag reconstruct`（以及 `inspect` 汇总）为 M/D/K 三阶段记录三层正交状态：`execution_status`、`convergence_status` 与 `physics_check_status`（`PHYS_BOUNDS` 门控与源函数振荡指标），自动附带跨时刻样本对齐审计（`time_alignment_warnings`），并在任一阶段 `no_solution` 时剥离替代产物；`--compare` 支持逐阶段物理标量与指标差值比对。

---

## 5. `fy validate`

```text
fy validate [--device NAME|PATH] [--plan FILE] [--observations FILE] [--cert FILE] [--facts PATH]... [--require-circuit] [--require-magnetics] [--json]
fy validate workflow [<file> | -c <SPEC> | -] [--replace-op ...] [--plugin ...] [--json]
```

预检入口，用于计算前发现契约冲突：
- `--device`：校验装置几何、`cocos == 17`、`tf/b_field_phi_vacuum_r/unit == "T.m"`、极向探针弧度角 `[-2π, 2π]` 与通量环/探针命名唯一性；附加 `--require-circuit` 核对线圈电阻与被动结构，附加 `--require-magnetics` 核对磁诊断存在性。
- `--plan`：校验 `.toml` / `.yaml`（L1 配置）或 `.jsonld` / `.json`（L2 计划）。
- `--observations`：校验诊断观测或 DIDA 请求（探针名、几何、`sigma > 0`、COCOS 17 与单位）。
- `workflow`：静态校验 `spo:Workflow`（`@graph`）DAG、端口契约与 `--replace-op` 兼容性。

---

## 6. `fy doctor`

```text
fy doctor [--facts PATH]... [--cases PATH]... [--kernel PATH] [--json]
```

输出运行时健康报告（检查 `fy_build` 特性与版本、`sp_data` 契约版本、`builtin_devices`、`facts_corpus`、`scenario_corpus` 与 `kernel_library` 就绪状况）。仅当显式传入外部 `.so` 路径被拒绝，或未启用 `builtin-kernel`（提示使用 `--plugin` 外部算子）时 `kernel_library` 返回 `WARN`。

---

## 7. `fy serve`（`http` 回环服务与 `stdio` 桥接）与 `fy help`

`fy data facts` 的常用命令序列：

```text
fy data facts resolve  --catalog <CATALOG.json> --package <ID@VER> [--output LOCK] [--dry-run] [--json]
fy data facts get      --lock <LOCK> --cache <DIR> [--offline] [--json]
fy data facts verify   --lock <LOCK> (--root <DIR> | --cache <DIR> [--check-runtime] [--check-providers]) [--json]
fy data facts install  --lock <LOCK> --cache <DIR> --root <MANAGED_DIR> [--fetch] [--offline] [--json]
fy data facts status   --root <MANAGED_DIR> [--generation <SHA256>] [--json]
fy data facts activate --root <MANAGED_DIR> --generation <SHA256> [--dry-run] [--json]
```

### `fy serve`

- `fy serve --personal-root <DIR> [--port <PORT>] [--facts <DIR>]`（或 `fy serve http ...`）：启动单用户 loopback HTTP 服务，供外部 `SpWorkbench` 接入（需 `--features serve`）。
- `fy serve stdio`：无参数常驻 JSON-lines 桥接子命令，从 `stdin` 逐行读取 JSON 请求并向 `stdout` 逐行输出 JSON 响应（供 Python SDK [`FyClient`](api.md) 持久化会话与原生状态传输使用，取代已退役的 `fy host`）。

### `fy help`

- `fy help [command...]`：与 `-h` / `--help` 同源输出任意命令或子命令的用法帮助（如 `fy help run eq`、`fy help data facts`）。

---

## 环境变量一览

| 变量名 | 作用 |
| :--- | :--- |
| `FY_NO_BANNER` | 设为 `1` 等价 `--nobanner` |
| `FY_FACTS_PATH` | 外部装置事实语料路径列表（位于 `--facts` 之后、内置装置之前） |
| `FY_CASES_PATH` | 外部场景语料根路径列表（位于 `--cases` 之后） |
| `FYLITE_KERNEL_LIB` | 历史兼容环境变量（内核已进程内静态链接，设置外部 `.so` 路径将被拒绝） |
| `FYLITE_RUN_DIR` | 默认运行记录根目录 |
| `FYLITE_MDSIP_SERVER` | 默认 `mdsip` 服务器 `host[:port]` |
| `FYLITE_MDSIP_USER` | 默认 `mdsip` 登录用户名 |
| `FYLITE_OFFLINE` | 设为 `1` 时禁止所有网络连接 |
| `FYLITE_PLATFORM` | HTTPS 数据平台根 URL |
| `FYLITE_PLATFORM_TOKEN` / `FYLITE_CLIENT_ID` / `FYLITE_CLIENT_SECRET` | 非交互式脚本平台认证凭据 |
| `FYLITE_CA_BUNDLE` / `SSL_CERT_FILE` | 自定义 HTTPS 信任根证书（覆写内置 Mozilla 根） |
