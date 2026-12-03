# FyLite — 科学计算工作流与应用

[English](README.md) | **简体中文**

![FyLite](docs/assets/brand/banner.svg)

FyLite 面向托卡马克放电设计、剖面演化建模、磁平衡重构与综合诊断反演分析，提供**内置物理核的单文件静态 `fy` 命令行**、**轻量 Python >= 3.14 SDK** 与**离线浏览器统一工作台**。当前版本处于 **Alpha 预发布阶段（`v0.0.1-alpha.1`）**；默认合成装置与演示算例用于工程集成与科研试算，不构成实验装置运行安全验收。

## 快速安装（推荐：Release 单文件静态发行包）

FyLite 核心求解器（`fylite_kernel`）以非商用闭源二进制形式按 [LICENSE-BINARY](LICENSE-BINARY) 随 GitHub Release 分发；Python SDK、离线工作台与文档以 Apache-2.0（[LICENSE](LICENSE)）开源：

1. 从本仓库 **Releases** 页面下载 `fylite-v0.0.1-alpha.1-linux-x86_64.tar.gz` 与 `SHA256SUMS`。
2. 校验完整性并解压运行：

```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf fylite-v0.0.1-alpha.1-linux-x86_64.tar.gz
cd fylite-v0.0.1-alpha.1-linux-x86_64

./bin/fy --version
./bin/fy --nobanner doctor --json
./bin/fy --nobanner run 0d-design --device generic-d --ip_a 600000 --t_end_s 0.2 -o /tmp/fy-0d
```

- **开箱单文件，零外部 `.so` 依赖**：`bin/fy` 已静态编入 `fylite_kernel`（ABI 163，全部 70 项代码条目）、`sp-data`（IMAS DD 4.1.1）、HDF5 / NetCDF / zlib 与 `fy diag`（在 x86_64 Linux 上 `ldd` 仅依赖核心系统库）。
- **外部实验装置语料**：内置 `generic-d`、`generic-st` 与 `generic-iter` 三台合成参考装置；公开文献装置描述位于 [`facts/`](facts/README.md)，外部自有装置可通过 `--facts <dir>` 或 `$FY_FACTS_PATH` 挂载。

## 核心入口

- **原生 `fy` 命令行**：单可执行文件集成物理建模、数据转换（JSON / JSON-LD / YAML / EQDSK / HDF5 / NetCDF / IMAS-HDF5 / Zarr / HTTPS / 只读 `mdsip`）、前置校验（COCOS 17、单位与探针角度）及 `fy diag` 综合同化与 UQ（详参 [命令行用法](docs/guide/cli.md)）。
- **轻量 Python >= 3.14 SDK（[`python/`](python/pyproject.toml)）**：纯标准库封装，支持 `design_0d`、`evolve_15d`、`reconstruct`、`run_config`、`assimilate`、`uq` 与持久化 `FyClient` 会话，按需导出 NumPy / xarray（用法见 [Python 用法](docs/guide/python.md)）。
- **离线统一工作台（[`delivery/`](delivery/portal/index.html)）**：由纯标准库脚本 [`tools/eq_delivery.py`](tools/eq_delivery.py) 启动本地回环 HTTP 门户 `/fylite/`（覆盖 **0D/1.5D 脉冲工作台** `/fylite/pulse/`、**磁平衡工作台** `/fylite/eq/` 与 **DIDA UQ 视图** `/fylite/dida/`），静态绘图库完全本地化（详见 [离线统一工作台](docs/guide/browser.md)）。

## 文档导航

- [文档总览](docs/INDEX.md) · [安装与运行](docs/guide/install.md) · [快速上手](docs/guide/quickstart.md) · [场景语料说明](scenario/README.md)
- [命令行参考](docs/reference/cli.md) · [Python SDK 参考](docs/reference/api.md) · [数据层参考](docs/reference/data-layer.md) · [内核代码目录](docs/reference/kernels.md)

## 仓库目录结构

| 路径 | 职责 |
| :--- | :--- |
| `docs/` | 用户手册、参考手册与品牌图标资源 |
| `python/` | 轻量纯标准库 Python >= 3.14 SDK（`fylite` 包） |
| `delivery/` | 离线统一门户、前端页面、`EQ-B0-SOLOVEV` 算例与本地 vendored 资源 |
| `scenario/`、`facts/` | 内置合成/公开文献装置事实目录与通用场景算例模板 |
| `tools/` | 离线工作台宿主（`eq_delivery.py`）与标定证书校验器（`validate_calibration_cert.py`） |

## 许可证与安全反馈

开源部分遵循 [LICENSE](LICENSE)（Apache-2.0），预编译二进制内核遵循 [LICENSE-BINARY](LICENSE-BINARY)（PolyForm Noncommercial 1.0.0），第三方组件署名见 [ACKNOWLEDGEMENTS.md](ACKNOWLEDGEMENTS.md)。  
安全漏洞或异常报告请按 [SECURITY.md](SECURITY.md) 私信联系，并附 `fy --version`、`fy doctor --json` 与 `sha256sum`，切勿包含未经脱敏的受限实验数据。
