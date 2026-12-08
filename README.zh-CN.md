# FyLite — 科学计算工作流与应用

[English](README.md) | **简体中文**

![FyLite](docs/assets/brand/banner.svg)

FyLite 面向托卡马克放电设计、剖面演化建模、磁平衡重构与实验反演分析，提供原生 **`fy` 命令行**、**轻量 Python SDK** 及可选无头 **`fy serve` 回环节点库 API**（面向外部 `SpWorkbench` 接入；已运行的算例结果不代表全面实验物理验证）。

## 核心入口与快速开始

- **原生 `fy` 命令行**：单可执行文件提供六个核心动词 + `help`（`run`、`data`、`list`、`validate`、`doctor`、`serve`、`help`），统一承载物理建模与 `WorkflowGraph`（`run`）、数据处理与 facts 包管理（`data` / `data facts`）、资源发现（`list`）、静态预检（`validate`）、自检（`doctor`）及回环服务/stdio 桥接（`serve` / `serve stdio`），内置零外部依赖的标准合成装置（`generic-d`、`generic-st`、`generic-iter`），开箱即用。
- **轻量 Python SDK**：基于 Python >= 3.14 纯标准库封装（[`python/`](python/pyproject.toml)），支持 0D/1.5D 建模、参数扫描与按需导出 NumPy / xarray，无需编译额外 C 扩展 wheel，用法见 [Python 用法](docs/guide/python.md)。
- **CLI 与原生动态库**：分别独立打包发布，[`releases/`](releases/) 下的发布锁清单记录已发布的可执行文件与原生库指纹。
- **SpWorkbench 节点库集成（[`fy/src/serve/`](fy/src/serve/) 与 [`fy/src/cli/workflow/mod.rs`](fy/src/cli/workflow/mod.rs)）**：通过无头 `fy serve`（`--features serve`）回环 API 提供算子与内置工作流发现、校验、原生执行与制品读取，并由内置 `BUILTIN_VIEWS`（`spo:View` / `spo:PresentationSpecification`）经 `GET /fylite/workbench/plugins/scientific-views.json` 为独立交付前端的 `SpWorkbench` 提供科学视图预设。

文档导航：[安装与运行](docs/guide/install.md) · [快速上手](docs/guide/quickstart.md) · [用户手册总览](docs/INDEX.md) · [SpWorkbench 节点库集成](docs/guide/browser.md)

## 构建 `fy` CLI

> **预编译二进制（推荐）**：静态 `fy` 可执行文件已随 [GitHub Releases](https://github.com/fusion-yun/fylite/releases) 发布，开箱即用支持 `facts/builtin/` 内置装置、`scenario/` 回归套件（`tools/verify_scenarios.py`）与纯标准库 Python SDK。从源码编译依赖上游 `spdata` / `fyKernel` / `fyDIDA`，待上游仓库公开后即可直接 `cargo build`。

需要 Rust 工具链（`1.98.1` 或更高）；默认全功能静态版需要 `cmake` 与 C/C++ 编译器。底层通用工作流与文档基础设施（`sp-doc` / `sp-data`）已与可选内置物理（`builtin-kernel`）及诊断同化（`diag`）解耦：

```bash
# 1. 默认全功能静态版（features = cli, static）：
#    包含 cli_core + builtin-kernel + diag，并静态编入 HDF5 / NetCDF / zlib
cargo build --release -p fy --bin fy

# 2. 纯 sp-data 通用工作流引擎（零 fy-kernel / fy-dida 依赖）：
#    2a) 完整 IO（HDF5 / NetCDF / Zarr / HTTP / mdsip）+ 通用工作流与外部插件（静态 C IO 库）
cargo build --release -p fy --no-default-features --features cli_core,static --bin fy
#    2b) 极简纯 Rust mdsip / JSON / EQDSK + 通用工作流（无需 CMake 或 C/C++ IO 库）
cargo build --release -p fy --no-default-features --features cli_static --bin fy

# 3. 按需组合内置物理或使用宿主系统动态链接：
cargo build --release -p fy --no-default-features --features cli_core,builtin-kernel,static --bin fy
cargo build --release -p fy --no-default-features --features cli --bin fy
```

纯工作流引擎零依赖验证（输出应为空）：
```bash
cargo tree -p fy --no-default-features --features cli_core | grep -E 'fy-kernel|fy-dida'
```

构建后可执行 `./target/release/fy --version` 与 `./target/release/fy doctor` 核验运行环境；算例数据可通过 `FYLITE_EQ_DATA`、`$SP_FACTS_PATH` 或 `--facts` 显式挂载，不由源码目录隐式替代。

## 当前能力与验证边界

| 能力 | 当前状态 |
| :--- | :--- |
| 0D 放电设计、1.5D 输运演化与合成装置开箱运行 | 已支持（`0d-design` / `1.5d-evolve`、`generic-d` / `generic-st` / `generic-iter`）；代理模型跨装置外推受域内契约门控 |
| Solov’ev 合成算例、EAST 94048 固定外压磁平衡路线 | 已完成原生运行与接口回归；94048 沿用磁测 5.760 s 与压力 6.510 s 历史配方，不构成同时间独立实验验收 |
| 反演与不确定度（UQ）制品与回环接口 | 已支持生成包含 2D 平衡、1D 后验不确定度带与可信度摘要徽章（Trust Badge）的运行束，供 CLI/Python/`SpWorkbench` 消费 |
| 个人修订、冻结工作流、DAG 步骤执行与运行监视 | 已接入可选无头回环 API（`--features serve`）与本地队列；仅对已适配并验证的模板开放计算 |
| 在线取数 | 支持 mdsip 只读协议（当前预设覆盖 EAST 既有通道映射）；失败不静默回退缓存 |
| 共享多用户认证、Slurm 调度全面验收、通用实验 M/D/K 认证 | 暂未作为当前单用户部署的交付承诺；Slurm 分支与多用户隔离需单独验收 |

发布与验收严格区分 `PASS / FAIL / SKIP / NOT_RUN`：缺少必需数据或制品时应阻止放行，不将跳过计为通过。

## 目录结构

| 路径 | 职责 |
| :--- | :--- |
| `fy/` | `fy` 原生命令行宿主源码与测试（`Cargo.toml` / `cli.json`） |
| `python/` | 轻量纯标准库 Python SDK（`fylite` 包） |
| `scenario/`、`facts/` | 内置装置描述与标准建模场景语料 |
| `docs/` | 用户指南、命令行参考与品牌图形资源 |
| `tools/`、`releases/`、`tests/` | 原生制品导入、身份锁校验（[`releases/`](releases/)）、交付打包与自动化测试 |

## 许可证与问题反馈

许可与第三方声明见 [LICENSE](LICENSE)、[LICENSE-BINARY](LICENSE-BINARY) 与 [ACKNOWLEDGEMENTS.md](ACKNOWLEDGEMENTS.md)。

问题反馈请附版本号（`fy --version`）、制品 SHA 与 ABI、工作流与输入标识及完整错误日志，切勿包含凭据或未授权实验数据。安全问题参见 [SECURITY.md](SECURITY.md)。
