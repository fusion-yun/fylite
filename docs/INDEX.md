---
title: FyLite 文档总览 (Documentation)
---

# FyLite 文档

FyLite 面向托卡马克放电设计、剖面演化建模、磁平衡重构与实验反演分析，提供原生 **`fy` 命令行**、**轻量 Python 3.14 SDK** 与**离线统一浏览器工作台**。

本册组织为三个部分，按“上手 → 运行 → 查证”顺序阅读：

| 分篇 | 回答什么 | 推荐入口 |
| :--- | :--- | :--- |
| **用户手册（User Guide）** | 怎么安装构建、怎么通过 CLI / Python / 网页运行、结果怎么读、边界在哪里 | [怎么开始](guide/index.md) · [快速上手](guide/quickstart.md) |
| **场景与算例（Scenarios）** | 可复用的完整场景模板、演化与反演案例输入及预期结构 | [场景语料总览](../scenario/README.md) |
| **参考手册（Reference）** | 命令参数全表、Python SDK 与 `fy host` 协议、数据格式、算子 IRI 与保真度判据 | [命令行参考](reference/cli.md) · [API 速查](reference/api.md) |

## 按角色快速定位

- **初次安装与命令行运行**：[安装与运行](guide/install.md) → [快速上手](guide/quickstart.md) → [命令行用法](guide/cli.md)
- **Python 科研脚本调用**：[Python 用法](guide/python.md) → [API 速查](reference/api.md)
- **离线网页工作台操作**：[离线统一工作台](guide/browser.md) → [安装与运行（交付部署）](guide/install.md#方式三部署并运行离线统一工作台)
- **判断结果可信度与边界**：[结果怎么读](guide/reading-results.md) → [能力与边界](guide/limits.md) → [保真度边界](reference/fidelity.md)
- **许可与第三方声明**：[致谢与出处](../ACKNOWLEDGEMENTS.md) · [开源许可（Apache-2.0）](../LICENSE) · [二进制许可](../LICENSE-BINARY)

## 本地文档构建（MyST）

全书目录由唯一的 [myst.yml](myst.yml) 管理：

```bash
cd docs
myst build --html        # 生成静态 HTML
myst start               # 启动本地预览服务
myst build --strict      # 严格检查（警告视作错误）
```
