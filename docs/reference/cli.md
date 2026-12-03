---
title: 命令行参考 (CLI Reference · `fy`)
---

# 命令行参考（`fy`）

原生可执行文件 `fy`是 FyLite 唯一且统一的命令行入口，承载全部 7 个一级命令：`run`、`list`、`data`、`diag`、`doctor`、`validate` 与 `host`。

## 全局选项

以下选项可在任意一级或二级子命令前后传入：

| 选项 | 环境变量替代 | 说明 |
| :--- | :--- | :--- |
| `-h`, `--help` | — | 输出当前命令或子命令的用法帮助并退出 |
| `--nobanner` | `FY_NO_BANNER=1` | 抑制启动横幅输出（通知仍保留）；脚本读取 `--json` 时建议始终传入 |
| `--version` | — | 在任意位置打印单行构建身份并退出：`unknown+<commit>` 等 `<VERSION>+<commit> <flavour> <mode> <link> sp=<ver> kernel=<ver>` |

## 退出码语义

| 退出码 | 含义 |
| :---: | :--- |
| `0` | 命令成功执行并完成输出（运行记录仍需结合 `fylite:trust_badge` 判读可信度） |
| `1` | 计划已组合但在 `device`、`measurements` 或 `kernel` 阶段被门控拒绝（运行记录目录仍会落盘拒绝 `stage` 与消息） |
| `2` | CLI 参数错误、L1 配置校验失败、`compose` 阶段拒绝或无记录的用法错误 |

---

## 1. `fy run`

```text
fy run <target>... [options] [key=value...]
```

支持四类 `<target>` 形态：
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
| `--cases <PATH>` | 前插场景语料根路径至 `$FY_CASES_PATH` 之前（可重复） |
| `--facts <PATH>` | 前插装置事实语料根路径至 `$FY_FACTS_PATH` 之前（可重复） |
| `-o, --record <DIR>` | 指定运行记录输出目录（默认 `$FYLITE_RUN_DIR/<timestamp>-<scenario>/`） |
| `--format <FMT>` | 输出数据集格式：`jsonld` \| `hdf5` \| `netcdf` \| `imas-hdf5` |
| `--kernel <PATH>` | 指定外部内核共享库 `libfylite_kernel.so` 路径 |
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

---

## 2. `fy list`

```text
fy list <command> [...] [--facts PATH]... [--cases PATH]... [--kernel PATH] [--json]
```

只读检索当前构建与语料可用资源，支持 8 条子命令：

| 子命令 | 返回内容 |
| :--- | :--- |
| `devices` | 装置标识、简介、声明许可、携带 IDS 与来源根（`<buildin>` 表示内置于二进制） |
| `experiments` | 语料中的实验炮号条目的装置、炮号、时间片与来源根 |
| `scenarios` | 场景模板名、所属场景线、对应代码 IRI、参数表及端口定义 |
| `presets` | 场景语料中命名预设（算例名、代码 IRI、声明装置、根路径） |
| `facts` | 当前生效的装置事实检索路径顺序与内置条目统计 |
| `kernel` | 代码表（`codes`）及其 `kind`、`entry`、`gloss` 与参数元信息 |
| `platform` | 平台 HTTPS 根地址、信任证书与令牌授予元信息（只读，不显露令牌原文） |
| `lines` | 场景线列表（`analysis`、`model`）及其默认场景模板与 ConOps 标识 |

---

## 3. `fy data`

```text
fy data <command> [...] [--facts PATH]...
```

统一数据层命令（当前内置数据字典 **IMAS DD 4.1.1**，共 8 个只读/转换/装配子命令；详参[数据层参考](data-layer.md)）：

- `info <file> [--json]`：按内容魔数探测格式与布局（`fyo` / `imas`），列出 IDS 及前 40 条叶子。
- `dump <file> [--ids A] [--path P] [--compact] [--raw]`：以 JSON 打印指定 IDS/路径子树；`--raw` 用于非 IDS JSON/YAML（清单/装配文档）。
- `convert <in> <out> [--to json|geqdsk|hdf5|netcdf|imas-hdf5|zarr] [--layout fyo|imas] [--ids a,b] ...`：跨格式与布局无损/受审计转换，并支持 `--device-data` 装置信息补全与 `--device-strict` 预检。
- `merge <inputs>... -o <out> [--layout fyo|imas] [--keep] [--to ...] [--merge-key name|none]`：多文档合并（默认后者覆盖前者，同名数组按 `--merge-key` 对齐）。
- `assemble <assembly> -o <out> [--shot N] [--time T] [--max-points N] [--select ids[/path]]... [--param k=v]...`：按 JSON-LD / YAML 装配文档汇总本地与只读 MDSplus（server-side 时间裁剪）数据。
- `fetch --device <name|machine.jsonld> --ids a,b --shot N ...`：从装置清单展开几何与 MDSplus 绑定并装配指定 IDS。
- `fingerprint --device <name|machine.jsonld> --ids a,b --shot N [--list]`：通过 `getnci` 散列 MDSplus 节点 `TIME_INSERTED` 时间戳（不拉取信号波形）。
- `tables`：打印内置 IMAS DD 版本及全部受支持 IDS 名称清单。

---

## 4. `fy diag`

仅在含 `diag` 特性的构建中可用（默认 `cli,static` 已开启，`cli_static` 关闭）。内部直连诊断同化与 UQ 门，支持以下 12 个子命令：

- **重构与规划**：`reconstruct`、`reconstruct-temporal`、`validate`、`plan`、`replay-plan`
- **诊断摄入与拟合**：`ingest-diagnostic`、`inspect-thomson`、`fit-point`、`fit-thomson`、`fit-magnetic`
- **综合同化与 UQ**：`assimilate`、`uq`

---

## 5. `fy validate`

```text
fy validate [--device NAME|PATH] [--plan FILE] [--observations FILE] [--facts PATH]... [--require-circuit] [--require-magnetics] [--json]
```

预检入口，用于计算前发现契约冲突：
- `--device`：校验装置几何、`cocos == 17`、`tf/b_field_phi_vacuum_r/unit == "T.m"`、极向探针弧度角 `[-2π, 2π]` 与通量环/探针命名唯一性；附加 `--require-circuit` 核对线圈电阻与被动结构，附加 `--require-magnetics` 核对磁诊断存在性。
- `--plan`：校验 `.toml` / `.yaml`（L1 配置）或 `.jsonld` / `.json`（L2 计划）。
- `--observations`：校验诊断观测或 DIDA 请求（探针名、几何、`sigma > 0`、COCOS 17 与单位）。

---

## 6. `fy doctor`

```text
fy doctor [--facts PATH]... [--cases PATH]... [--kernel PATH] [--json]
```

输出运行时健康报告（检查 `fy_build` 特性与版本、`sp_data` 契约版本、`builtin_devices`、`facts_corpus`、`scenario_corpus` 与 `kernel_library` 加载状况）。外部 `libfylite_kernel.so` 缺失时 `kernel_library` 返回 `WARN` 并列出查找路径，内置 `code/universal_pulse`、`validate` 与 `diag` 仍可正常运作。

---

## 7. `fy host`

无参数交互子命令，从 `stdin` 逐行读取 JSON 请求并向 `stdout` 逐行输出 JSON 响应（供 Python SDK [`FyClient`](api.md) 持久化会话与原生状态传输使用）。

---

## 环境变量一览

| 变量名 | 作用 |
| :--- | :--- |
| `FY_NO_BANNER` | 设为 `1` 等价 `--nobanner` |
| `FY_FACTS_PATH` | 外部装置事实语料路径列表（位于 `--facts` 之后、内置装置之前） |
| `FY_CASES_PATH` | 外部场景语料根路径列表（位于 `--cases` 之后） |
| `FYLITE_KERNEL_LIB` | 外部 `libfylite_kernel.so` 共享库绝对路径 |
| `FYLITE_RUN_DIR` | 默认运行记录根目录 |
| `FYLITE_MDSIP_SERVER` | 默认 `mdsip` 服务器 `host[:port]` |
| `FYLITE_MDSIP_USER` | 默认 `mdsip` 登录用户名 |
| `FYLITE_OFFLINE` | 设为 `1` 时禁止所有网络连接 |
| `FYLITE_PLATFORM` | HTTPS 数据平台根 URL |
| `FYLITE_PLATFORM_TOKEN` / `FYLITE_CLIENT_ID` / `FYLITE_CLIENT_SECRET` | 非交互式脚本平台认证凭据 |
| `FYLITE_CA_BUNDLE` / `SSL_CERT_FILE` | 自定义 HTTPS 信任根证书（覆写内置 Mozilla 根） |
