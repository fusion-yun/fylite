---
title: FyLite 文档总览 (Documentation)
---

# FyLite 文档

FyLite 面向聚变等离子体与托卡马克工作流提供统一执行引擎、原生 **`fy` 命令行**（CLI 层与通用算子架构复用 `sp-data`）、**Python 3.14 SDK / 原生 PyO3 扩展（`fylite._native`）** 及可选无头 **`fy serve` 节点库回环 API**。

既可按极简纯工作流引擎（`cli_core` / `cli_static`，不依赖 `fyKernel` / `fyDIDA`，内置通用 `spo:Workflow`、`spdata_*` 数据算子、外置 `--plugin` 与零拷贝 `tight_coupling`）编译部署，也可按需编入可选内置物理算子（`builtin-kernel` / `builtin-dida` / `diag`）。

本册组织为三个部分，按“上手 → 运行 → 查证”顺序阅读：

| 分篇 | 回答什么 | 推荐入口 |
| :--- | :--- | :--- |
| **用户手册（User Guide）** | 怎么安装构建、怎么通过 CLI / Python / 节点库回环 API 运行、结果怎么读、边界在哪里 | [怎么开始](guide/index.md) · [快速上手](guide/quickstart.md) |
| **场景与算例（Scenarios）** | 可复用的完整场景模板、演化与反演案例输入及预期结构 | [场景语料总览](../scenario/README.md) |
| **参考手册（Reference）** | 命令参数全表、六动词接口规范、Python SDK 与 `fy serve stdio` 协议、数据格式、算子 IRI 与保真度判据 | [命令行参考](reference/cli.md) · [API 速查](reference/api.md) |

## 按角色快速定位

- **构建与 CLI / Python / 节点库入口**：[安装与运行](guide/install.md) → [快速上手](guide/quickstart.md) → [命令行用法](guide/cli.md) · [Python 用法](guide/python.md) → [SpWorkbench 节点库集成](guide/browser.md)
- **外部物理模块与零拷贝紧耦合（`fyo/spo` & Flat Tree / SHM）**：[外部物理模块接口规范](reference/external-operators.md) · [零拷贝紧耦合与共享内存交换](reference/tight-coupling.md) · [内核目录与可选内置边界](reference/kernels.md)
- **判断结果可信度与边界**：[结果怎么读](guide/reading-results.md) → [能力与边界](guide/limits.md) → [保真度边界](reference/fidelity.md)
- **三仓测试、Benchmark 划分与 CI 门禁规范**：[三仓测试与 Benchmark 管理规范](reference/testing-and-benchmark-policy.md) → [基准测试与校验参考](reference/benchmark.md)
- **CLI 命令行、API 与数据层参考**：[命令行参考](reference/cli.md) · [API 速查](reference/api.md) · [数据层参考](reference/data-layer.md)
- **许可与第三方声明**：[致谢与出处](../ACKNOWLEDGEMENTS.md) · [开源许可（Apache-2.0）](../LICENSE) · [二进制许可](../LICENSE-BINARY)

## 本地文档构建（MyST）

全书目录由唯一的 [myst.yml](myst.yml) 管理：

```bash
cd docs
myst build --html        # 生成静态 HTML
myst start               # 启动本地预览服务
myst build --strict      # 严格检查（警告视作错误）
```
