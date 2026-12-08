---
title: 命令行用法 (Using the Command Line)
---

# 命令行用法

FyLite 的全部命令行能力统一由原生可执行文件 **`fy`** 提供：CLI 参数解析、帮助与 `--version` 处理、`FY_` 环境变量前缀与 `fy data` 前端复用 **`sp_data::cli::App`**（定义源为 `fy/cli.json`），组织为**六个核心动词 + `help`**（完整命令规范见[命令行参考](../reference/cli.md)）：`run`、`data`、`list`、`validate`、`doctor`、`serve`、`help`。

全局标志可在任意子命令前后使用：
- `-h` / `--help`：输出帮助信息。
- `--nobanner`（或环境变量 `FY_NO_BANNER=1`）：抑制启动横幅输出，适合脚本与管道消费 `--json` 输出。
- `--version`：向标准输出打印单行构建身份（`<VERSION>+<commit> <flavour> <mode> <link> sp=<spdata> kernel=<ver|external|none>`）并退出 `0`。

> 若采用无内置物理核的 `cli_core` / `cli_static` 构建，`fy --version` 会输出 `kernel=none`，`fy run <workflow.jsonld>` / `fy run op|plan|resume|inspect` 与 `fy data`（含 `data facts`）/ `validate`（含 `validate workflow`）/ `doctor` / `list`（含 `list builtins|ops`）/ `serve stdio` 照常可用，而 `fy run design` / `fy run eq` / `fy run pulse` / `fy run diag` 等依赖 `builtin-kernel` / `diag` 的物理子任务会明确以 `ERR_SCOPE` 非零退出。

### 六动词 + `help` 顶层命令速览

| 入口 | 定位 | 典型用途 |
| :--- | :--- | :--- |
| `fy run` | 统一计算执行 | L0/L1/L2 运行、`spo:Workflow` DAG、`builtin:*`、`--plugin` 外部算子及领域子命令（`design` / `eq` / `pulse` / `diag` / `op` / `plan` / `resume` / `inspect`） |
| `fy data` | 数据 IO、COCOS 与装置包 | IDS / EQDSK / HDF5 / NetCDF / Zarr 读写、`--from-cocos` 显式 COCOS 转换、记录校验及 `data facts` 装置包管理与 `init-device` 脚手架 |
| `fy list` | 只读发现 | 列出 `devices`、`scenarios`、`presets`、`facts`、`kernel`、`builtins`、`ops`、`platform`、`lines`、`experiments` |
| `fy validate` | 静态预检 | 装置完整度、L1/L2 计划、观测文件、标定证书及 `validate workflow` DAG 静态校验 |
| `fy doctor` | 环境诊断 | 检查构建特性、内置装置、facts 语料与核状态 |
| `fy serve` | 常驻服务与桥接 | 默认 loopback HTTP 节点库服务（`--features serve`），以及 **`fy serve stdio`** JSON-lines 标准输入输出桥接 |
| `fy help` | 用法帮助 | `fy help [command...]`，等价于 `<command> --help` |

---

## 1. 统一执行与领域子命令（`fy run`）

日常建模可直接使用带语义的领域子命令，或直接传入声明式计划/工作流：
```bash
fy run design point --device generic-d --ip-ma 1.0 --bt-t 5.0
fy run eq solovev --json
fy run eq reconstruct --device generic-d --dry-run
fy run pulse evolve --help
```

作为统一执行入口，`fy run <target>... [options] [key=value...]` 同样直接承接四种目标形态与 `WorkflowGraph`：

| 形态 | 示例 | 说明 |
| :--- | :--- | :--- |
| **L0 快捷模式** | `fy run 0d-design --device generic-d` | 可选 `0d-design`、`1.5d-evolve`、`reconstruct` |
| **L1 配置文件** | `fy run pulse.toml` / `fy run pulse.yaml` | 编译强校验 SI 配置至 L2 计算计划并执行（见 [输入模式](input-modes.md)） |
| **L2 计划文档** | `fy run plan.jsonld --bind measurements=obs.json` | 直接合成并运行 L2 `.jsonld` 计算计划文档 |
| **传统场景线** | `fy run analysis reconstruction --device ...` | 按场景线（`analysis` / `model`）与场景名组装运行 |

参数覆写同时支持四种等价写法：
```bash
ip_a=600000      --ip_a=600000      --ip_a 600000
probes=true      --probes           --no-probes
```

### 常用控制选项

- `--dry-run`：仅完成合成与输入检查并打印计划（配合 `--json` 输出 JSON 计划），不调用求解器、不写输出目录。
- `-o, --record DIR`：指定运行记录输出目录（默认 `$FYLITE_RUN_DIR/<timestamp>-<scenario>/`）。
- `--format jsonld|hdf5|netcdf|imas-hdf5`：输出数据集格式。`jsonld` 为默认格式；`imas-hdf5` 写为单个 IMAS 数据入口目录（`imas/master.h5` + 各 IDS 的 `.h5`）。（`cli_static` 构建仅支持 `jsonld`，要求写 `hdf5`/`netcdf` 时会明确拒绝并提示所需特性。）
- `--grid NAME=V1,V2,...`：扫描两个显式参数轴（须恰好指定两次 `--grid`），结果分别落入 `<record>/cell-r<i>-c<j>/` 与总表 `scan.jsonld`。被门控拒绝的格点记录为 `rejected`，不会中断整个扫描。
- `--snapshot-every SECONDS` / `--resume SNAPSHOT`：控制 0D/1.5D 演化按接收窗口周期写出（默认 1800 秒）或从已校验快照文件继续运行。
- `--resume-from RECORD|DIR`（配合 `--allow-kernel-drift` / `--allow-lag-reset`）：从前次原生演化或反演记录继续运行。
- `--offline`（或 `$FYLITE_OFFLINE=1`）：严禁打开任何网络套接字；测量数据只能来自 `--input` 或本地语料。
- `--facts PATH` / `--cases PATH`：前置搜索外置装置 facts 与场景模板目录。内置物理核已静态编入 `fy`（启用 `builtin-kernel` 特性时）；挂载外部求解器请使用 `fy run --plugin`。

> 已退役的旧顶层命令词（`fy eq`、`fy design`、`fy pulse`、`fy diag`、`fy workflow`、`fy facts`、`fy host`、`fy case`）已从顶层移除并登记于 `retired` 表，输入时会显式报错并提示新命令；外挂动态共享库加载方式也已退役。

---

## 2. 环境体检与前置校验（`fy doctor` / `fy validate`）

### `fy doctor`
检查构建特性、内嵌 `sp-data` 接口版本、内置合成装置、外部 `--facts` / `--cases` 根目录与内核状态：
```bash
fy --nobanner doctor --json
```

### `fy validate`
在耗时的求解前一次性校验装置完整度、L1/L2 计划或诊断观测文件：
```bash
# 校验装置几何、COCOS 17、电路电阻与磁测量通道
fy --nobanner validate --device generic-d --require-circuit --require-magnetics --json

# 校验 L1/L2 计划文档
fy --nobanner validate --plan pulse.toml --json

# 校验观测文件（探针名、几何、1-sigma > 0、单位与 COCOS 17）
fy --nobanner validate --observations obs.json --json
```

---

## 3. 只读发现（`fy list`）

`fy list` 只做发现与自省，不触发网络读取或写盘（全面支持 `--json` / `--format json`）：

```bash
fy --nobanner list devices [--json]       # 可用内置装置与外部 facts 装置
fy --nobanner list lines [--json]         # 场景线列表（analysis / model）
fy --nobanner list scenarios [--json]     # 场景模板、参数与端口声明
fy --nobanner list presets [--json]       # 预设算例
fy --nobanner list facts [--json]         # facts 搜索路径与覆盖关系
fy --nobanner list kernel [--json]        # 内核代码表（code/*）与参数声明
fy --nobanner list experiments [--json]   # 外部实验炮号记录
fy --nobanner list platform [--json]      # 数据平台地址、CA 根与令牌状态（不登录、不打令牌原文）
```

---

## 4. 数据读写、COCOS 转换与装置包（`fy data` / `fy data facts`）

`fy data` 基于统一 `sp-data` 前端围绕 IMAS DD 4.1.1 树结构提供数据检视、选取、显式 COCOS 转换、合并、装配、只读 MDSplus 读取、工作流记录校验与 `data facts` 装置包生命周期管理：

```bash
fy data info g133221.01150 --json
fy data out/summary.fyo.jsonld --select summary/global_quantities/ip
fy data g133221.01150 --from-cocos 1 --to-cocos 17 -o eq.jsonld
fy data eq.jsonld -o imas_out --format imas-hdf5 --layout imas
fy data a.jsonld b.jsonld --policy keep -o merged.jsonld
fy data tables [--json]
fy data verify-record record.json

# 从 g-file / equilibrium 文档提取环向磁场规范化因子与 2D 限制器轮廓，生成 COCOS 17 装置描述卡骨架
fy data facts init-device --from g133221.01150 --name demo-tok --from-cocos 1 -o device.jsonld
```

更多子命令与全部选项（`--from assembly`、`--from-cocos`、`--cocos-q-abs`、`--select`、`fingerprint`、`verify-record`、`restore-record`）见 [数据层参考](../reference/data-layer.md)。

---

## 5. 诊断同化与不确定度量化（`fy run diag`）

`fy run diag` 将诊断建模、磁测量/汤姆逊散射/POINT 拟合、联合同化与贝叶斯 UQ 直接集成进 `fy`（默认 `cli` 特性启用）：

```bash
fy run diag --help
fy run diag init-request --device generic-d -o dida_request.json
fy run diag reconstruct --device east --shot 137985 --time 4.0 --out rec/
fy run diag assimilate dida_request.json --out rec-assim/
fy run diag uq dida_request.json --out rec-uq/
fy run diag reconstruct-temporal temporal_req.json
```

若使用 `--features cli_static` 构建（未开启 `diag`），调用 `fy run diag` 会明确以非零退出码提示需要开启 `diag` 特性，不会静默失败。

---

## 6. 统一工作流与外部算子（`fy list` / `fy validate workflow` / `fy run`）

算子/模板发现归 `fy list`，工作流校验归 `fy validate workflow`，运行、单算子模板导出、规划、续跑与检查归 `fy run`（在任意构建档位下均内置可用）：

```bash
# 查看当前构建认识的全部算子（纯引擎下包含 spdata_*，加载插件后包含 ext/*）
fy --nobanner list ops [--domain data|external] [--all] [--json]
fy --nobanner run op spdata_read --template

# 校验工作流 DAG，并通过 `fy run` / `--plugin` / `--replace-op` 调用外部模块（cli / shm-worker）
fy validate workflow my_workflow.jsonld --plugin ./my_plugin
fy run my_workflow.jsonld --plugin ./my_plugin -o /tmp/wf_rec --json
fy run resume --plugin ./my_plugin --resume-from /tmp/wf_rec --json
```

外部算子规范、清单格式与进程内/共享内存交换协议见 [外部物理模块接口规范](../reference/external-operators.md) 与 [零拷贝紧耦合与共享内存交换](../reference/tight-coupling.md)；开箱即用示范插件见 [官方插件示例](../../examples/plugins/README.md)。

---

## 7. 常驻服务与持久化会话桥（`fy serve` / `fy serve stdio`）

- `fy serve --personal-root <DIR> [--port 8765]`（或 `fy serve http ...`，需 `--features serve`）：启动供 `SpWorkbench` 接入的 loopback HTTP 服务；
- `fy serve stdio`（全特性构建与纯引擎 `cli_core` 下均可用，取代旧 `fy host`）：从标准输入按行读取 JSON 请求并逐行向标准输出返回 JSON 响应。协议细节见 [API 速查](../reference/api.md#fy-serve-stdio-json-lines-宿主桥接协议)。

---

## 常见环境变量

| 变量名 | 用途 |
| :--- | :--- |
| `FY_NO_BANNER` | 设为 `1` 等价于传入 `--nobanner` |
| `FY_FACTS_PATH` / `SP_FACTS_PATH` | 前置装置 facts 目录（以路径分隔符串联） |
| `FY_CASES_PATH` | 前置场景模板根目录 |
| `FYLITE_RUN_DIR` | 未显式传 `--record` 时的默认输出根目录 |
| `FYLITE_OFFLINE` | 设为 `1` 禁止一切网络套接字连接 |
| `FYLITE_MDSIP_SERVER` / `FYLITE_MDSIP_USER` | 默认 MDSplus 服务器（`host[:port]`）与用户名 |
| `FYLITE_PLATFORM` / `FYLITE_CA_BUNDLE` | HTTPS 数据平台根地址与自定义 CA 根证书路径 |
