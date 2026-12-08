---
title: 安装与运行 (Install & Environment)
---

# 安装与运行

FyLite 的核心文档层、Flat Tree、检查点、门协议与通用紧耦合求解器已下沉至 **Apache-2.0 共享层 `sp-doc`**，`fy` CLI 路由与内置数据算子由 **`sp-data`** 提供；重型物理模块 **`fyKernel`**（`builtin-kernel`）与 **`fyDIDA`**（`builtin-dida` / `diag`）均改为可选构建特性。

FyLite 提供 `fy` CLI 与 `fy-py`（`fylite._native`）原生 PyO3 扩展，以及 Python >= 3.14 SDK（[`python/`](../../python/pyproject.toml)）。发布锁清单见 [`releases/`](../../releases/)。

---

## 方式一：从源码构建原生 `fy` CLI

### 环境依赖
- **Rust 工具链**：`1.98.1` 或更高（`cargo` / `rustc`）
- **默认静态 IO 构建（推荐）**：需要 `cmake` 与 C/C++ 编译器（`gcc` / `g++`），用于在构建期将 HDF5、NetCDF 与 zlib 静态打包进 `fy` 可执行文件。
- **最小依赖构建（`cli_static`）**：**无需** `cmake` 或任何 C/C++ HDF5 / NetCDF 库。

```bash
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

# 1. 默认全功能静态版（default = ["cli", "static"]）
cargo build --release -p fy --bin fy

# 2. 验证版本与运行健康检查
./target/release/fy --version
./target/release/fy doctor
./target/release/fy run diag --help
```

### 构建档位对照

`fy/Cargo.toml` 将底层数据/工作流引擎与可选物理算子严格解耦：

| Cargo 特性参数 | 包含能力 | 是否依赖 `fy-kernel` / `fy-dida` |
| :--- | :--- | :--- |
| 默认（`cli,static`） | 全功能静态版：`cli_core` + `builtin-kernel` + `diag`（全套内置物理、`fy run diag`）+ 静态 HDF5/NetCDF/zlib | 包含 `fy-kernel` 与 `fy-dida` |
| `--no-default-features --features cli_core` | **纯通用工作流引擎**：多算子工作流 DAG、外置 `--plugin`（`cli` / `shm-worker`）、`tight_coupling`、`spdata_*` 数据算子、完整 `sp-data` IO（HDF5/NetCDF/Zarr/HTTP/MDSplus）；加 `static` 可静态打包 C IO 库 | **均不依赖（0 边）** |
| `--no-default-features --features cli_static` | **极简纯引擎**：纯 Rust `sp-data` IO（JSON/JSON-LD、YAML、EQDSK、`mdsip`）+ 通用工作流 + `tight_coupling`；**无需** `cmake` 或系统 C/C++ 库 | **均不依赖（0 边）** |
| `--no-default-features --features cli_core,builtin-dida` | 纯工作流引擎 + 轻量 `fy-dida/io`（无完整同化求解器） | 仅 `fy-dida` (`io`)，**0 `fy-kernel`** |
| `--no-default-features --features cli_core,builtin-kernel` | 仅编入 `builtin-kernel`（`kernel` 别名）内置物理码，不含 `fy run diag` | 仅 `fy-kernel` |
| `--no-default-features --features cli` | 全功能但动态链接宿主系统 `libhdf5` / `libnetcdf` / `libcurl` | 包含 `fy-kernel` 与 `fy-dida` |

在仅启用 `cli_core` 或 `cli_static` 时，可用 `cargo tree` 直接验证零依赖收敛效果（输出应为空）：

```bash
cargo tree -p fy --no-default-features --features cli_core,serve | grep -E "fy-kernel|fy-dida"
cargo tree -p fy-py --no-default-features | grep -E "fy-kernel|fy-dida"
```

如需交叉检查其它机器或外置语料环境，可使用环境变量挂载路径，或通过 `fy data facts` 包管理器安装由 `fyFACTS` 发布的版本化装置包：

```bash
# 方式 A：直接挂载外部事实目录
export FY_FACTS_PATH=/path/to/fyFACTS/sources  # 外置装置目录（前置优先于内置合成装置）
export FY_CASES_PATH=/path/to/scenario         # 外置场景模板目录
export FYLITE_NN_DIR=/path/to/models           # 外置神经网络权重目录
export FYLITE_RUN_DIR=/path/to/records         # 默认运行记录输出目录

# 方式 B：使用 fy data facts 安装不可变代次库并在 fy data 中锁定读取
fy data facts resolve --catalog catalog.json --package fy-facts-open-devices@0.1.0 --output facts.lock.json --json
fy data facts get --lock facts.lock.json --cache ./facts-cache --json
fy data facts verify --lock facts.lock.json --cache ./facts-cache --check-runtime --check-providers --json
fy data facts install --lock facts.lock.json --cache ./facts-cache --root ./facts-managed --json
fy data <input> --facts-manager ./facts-managed --facts-generation <SHA256> --format json -o -
```

---

## 方式二：安装 Python 3.14 SDK 与可选 PyO3 扩展（`fylite._native`）

Python SDK（[`python/`](../../python/pyproject.toml)）以 **Python >= 3.14** 纯标准库实现，默认自动优先调用进程内编译的 PyO3 原生模块 `fylite._native`（见 `fy-py/`，ABI `abi3-py312`），未编译原生模块时自动回退至原生 `fy` CLI（可用 `fy.has_native_backend()` 检查）：

```bash
# 本地可编辑安装（或直接设置 PYTHONPATH=python/）
python3.14 -m pip install -e python/

# 可选：按需安装 NumPy / xarray 科学计算导出支持
python3.14 -m pip install -e "python/[scientific]"

# 可选：编译进程内 PyO3 原生扩展 python/fylite/_native.abi3.so
# 1) 默认全功能（含 builtin-kernel 与 diag）
PYO3_PYTHON="$HOME/.local/bin/python3.14" cargo build --release -p fy-py
cp target/release/lib_native.so python/fylite/_native.abi3.so

# 2) 或无内置物理核的纯引擎版（支持 validate / compile_l1 / tight_coupling / Flat Tree，零 fy-kernel 依赖）
PYO3_PYTHON="$HOME/.local/bin/python3.14" cargo build --release -p fy-py --no-default-features
```

回退走 CLI 模式时，SDK 按顺序自动定位 `fy` 可执行文件：`fy_bin` 参数 → `$FY_BIN` → 仓库 `target/release/fy` → `target/debug/fy` → `$PATH` 中的 `fy`。详细 API 用法见 [Python 用法](python.md) 与 [零拷贝紧耦合](../reference/tight-coupling.md)。

---

## 将 FyLite 节点库接入 SpWorkbench

在 FyLite 仓库构建带 Workflow API 的 CLI。

```bash
cargo build --locked --release -p fy --bin fy --features serve
```

在相邻的 SpWorkbench 仓库安装前端依赖后，启动两个独立进程。

```bash
node typescript/gui/scripts/dev-fy.mjs --fy ../fylite/target/release/fy --personal-root "$HOME/fylite-cases"
```

打开终端给出的 SpWorkbench 地址。FyLite 工作流面板可浏览算子及预设、将节点插入 FyO 图并查看原生运行产物。部署方式与视图清单见 [SpWorkbench 节点库集成](browser.md)。

---

## 许可说明


- 主机与工具源码遵循 **Apache-2.0**（见仓根 [LICENSE](../../LICENSE)）。
- 预编译内核二进制制品遵循 **PolyForm Noncommercial 1.0.0**（见 [LICENSE-BINARY](../../LICENSE-BINARY)）。
- 上游科学方法出处与第三方许可致谢见 [ACKNOWLEDGEMENTS.md](../../ACKNOWLEDGEMENTS.md)。
