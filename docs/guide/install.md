---
title: 安装与运行 (Install & Environment)
---

# 安装与运行

FyLite 面向终端用户以 **GitHub Release 预编译单文件静态 `fy` 二进制**、**纯标准库 Python >= 3.14 SDK**（[`python/`](../../python/pyproject.toml)）以及 **离线统一工作台**（[`delivery/`](../../delivery/portal/index.html)）三件套形式发布。

---

## 方式一：下载单文件静态 `fy` CLI（推荐）

从 `fusion-yun/fylite` 的 **Releases** 页面下载 `fylite-v0.0.1-alpha.1-linux-x86_64.tar.gz` 与 `SHA256SUMS`：

```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf fylite-v0.0.1-alpha.1-linux-x86_64.tar.gz
cd fylite-v0.0.1-alpha.1-linux-x86_64

# 验证版本与运行健康状态
./bin/fy --version
./bin/fy --nobanner doctor
./bin/fy --nobanner diag --help
```

- **单文件内含全栈能力**：Release 中的 `./bin/fy`（特性 `cli,static,kernel`）已静态编入 `fylite_kernel`（ABI 163，全部 70 项代码条目）、嵌入式 `sp-data`（IMAS DD `4.1.1`）、静态 HDF5 / NetCDF / zlib / Zarr / HTTP / 只读 `mdsip` 以及内建 `fy diag` 管线。
- **极简运行库依赖**：在 Linux x86_64（glibc >= 2.35）上 `ldd ./bin/fy` 仅依赖核心系统库，无需预先安装 HDF5、NetCDF 或外挂 `.so` 动态库。

可选环境变量（用于挂载外部语料或指定运行输出目录）：

```bash
export FY_FACTS_PATH=/path/to/facts        # 外置装置目录（前置优先于内置合成装置）
export FY_CASES_PATH=/path/to/scenario     # 外置场景模板目录
export FYLITE_NN_DIR=/path/to/models       # 外置神经网络权重目录
export FYLITE_RUN_DIR=/path/to/records     # 默认运行记录输出目录
```

---

## 方式二：安装 Python 3.14 轻量 SDK

Python SDK（[`python/`](../../python/pyproject.toml)）仅依赖 **Python >= 3.14** 标准库（无需编译任何 Python C 扩展）：

```bash
# 本地可编辑安装（或设置 PYTHONPATH=python/）
python3.14 -m pip install -e python/

# 可选：按需安装 NumPy / xarray 科学计算导出支持
python3.14 -m pip install -e "python/[scientific]"
```

如果 `fy` 未放在系统 `$PATH`，通过环境变量指定 Release 中的二进制路径即可：

```bash
export FY_BIN=/path/to/fylite-v0.0.1-alpha.1-linux-x86_64/bin/fy
```

SDK 查找顺序为：`FyClient(fy_bin=...)` → `$FY_BIN` → 仓库 `target/release/fy` → `target/debug/fy` → `$PATH` 中的 `fy`。完整用法见 [Python 用法](python.md)。

---

## 方式三：启动离线统一工作台

Release 解压目录（与公开仓库根目录）已包含 [`delivery/`](../../delivery/portal/index.html) 与纯标准库宿主 [`tools/eq_delivery.py`](../../tools/eq_delivery.py)：

```bash
mkdir -p "$HOME/fylite-cases"
python3.14 tools/eq_delivery.py serve   --personal-root "$HOME/fylite-cases"   --backend direct   --port 8765
```

服务端默认仅绑定回环地址 `127.0.0.1`；远程集群节点访问时通过 SSH 本地端口转发进入浏览器：

```bash
ssh -N -L 8765:127.0.0.1:8765 <your-ssh-host>
```

随后在浏览器打开 `http://127.0.0.1:8765/fylite/`。更多工作台页面说明见 [离线统一工作台](browser.md)。
