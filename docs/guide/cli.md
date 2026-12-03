---
title: 命令行用法 (Using the Command Line)
---

# 命令行用法

FyLite 的全部命令行能力统一由原生可执行文件 **`fy`** 提供，支持七个一级命令：`run`、`list`、`data`、`diag`、`doctor`、`validate`、`host`。

全局标志可在任意子命令前后使用：
- `-h` / `--help`：输出帮助信息。
- `--nobanner`（或环境变量 `FY_NO_BANNER=1`）：抑制启动横幅输出，适合脚本与管道消费 `--json` 输出。
- `--version`：向标准输出打印单行构建身份（`<VERSION>+<commit> <flavour> <mode> <link> sp=<spdata> kernel=<ver>`）并退出 `0`。

---

## 1. 运行建模与分析（`fy run`）

`fy run <target>... [options] [key=value...]` 支持四种目标形态：

| 形态 | 示例 | 说明 |
| :--- | :--- | :--- |
| **L0 快捷模式** | `fy run 0d-design --device generic-d` | 可选 `0d-design`、`1.5d-evolve`、`reconstruct` |
| **L1 配置文件** | `fy run pulse.toml` / `fy run pulse.yaml` | 编译强校验 SI 配置至 L2 计划并执行（见 [输入模式](input-modes.md)） |
| **L2 计划文档** | `fy run plan.jsonld --bind measurements=obs.json` | 直接合成并运行一张或多张 `spo:ComputationPlan` JSON-LD 计划 |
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
- `--facts PATH` / `--cases PATH` / `--kernel PATH`：前置搜索外置装置与场景目录，或显式指定动态内核 `.so`。

> 旧版已退役的 `fy case run` 命令词不再存在，输入时会被显式拒绝并提示改用 `fy run`。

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

`fy list` 只做发现与自省，不触发网络读取或写盘（全面支持 `--json`）：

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

## 4. 数据读写、转换与取数（`fy data`）

`fy data` 围绕 IMAS DD 4.1.1 树结构提供数据检视、转换、合并、装配与只读 MDSplus 读取：

```bash
fy data info g133221.01150 --json
fy data dump out/summary.fyo.jsonld --path global_quantities/ip --compact
fy data convert g133221.01150 eq.jsonld --to json
fy data convert eq.jsonld imas_out --to imas-hdf5 --layout imas
fy data merge a.jsonld b.jsonld -o merged.jsonld
fy data tables
```

更多子命令（`assemble`、`fetch`、`fingerprint`）与全部选项见 [数据层参考](../reference/data-layer.md)。

---

## 5. 诊断同化与不确定度量化（`fy diag`）

`fy diag` 将诊断建模、磁测量/汤姆逊散射/POINT 拟合、联合同化与贝叶斯 UQ 直接集成进 `fy`（默认 `cli` 特性启用）：

```bash
fy diag --help
fy diag reconstruct request.json --out rec/
fy diag assimilate request.json --out rec-assim/
fy diag uq request.json --out rec-uq/
fy diag reconstruct-temporal temporal_req.json
```

若使用 `--features cli_static` 构建（未开启 `diag`），调用 `fy diag` 会明确以非零退出码提示需要开启 `diag` 特性，不会静默失败。

---

## 6. 持久化会话桥（`fy host`）

`fy host` 从标准输入按行读取 JSON 请求并逐行向标准输出返回 JSON 响应，供 Python SDK 等编排进程复用，避免频繁冷启动。协议细节见 [API 速查](../reference/api.md#fy-host-json-lines-协议)。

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
| `FYLITE_KERNEL_LIB` | 外置共享内核库路径覆写 |
| `FYLITE_PLATFORM` / `FYLITE_CA_BUNDLE` | HTTPS 数据平台根地址与自定义 CA 根证书路径 |
