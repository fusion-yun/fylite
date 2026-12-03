---
title: 怎么开始 (Getting Started)
---

# 怎么开始

本手册回答两个核心问题：**怎么把 FyLite 跑起来**，以及 **算出来的结果该怎么读与判断边界**。全部章节汇总见 [文档总览](../INDEX.md)。

## 三种使用入口

| 入口 | 适用方式 | 适合场景 |
| :--- | :--- | :--- |
| **原生 `fy` 命令行**（[命令行用法](cli.md)） | 单可执行文件 `fy`（默认全功能静态链接） | 0D/1.5D 脉冲建模、L1 TOML/YAML 配置运行、2D 参数扫描、数据格式转换、`fy diag` 同化与 UQ |
| **轻量 Python 3.14 SDK**（[Python 用法](python.md)） | 纯标准库 `fylite` 包，按需导出 NumPy / xarray | 科研批处理脚本、参数研究、持久化 `fy host` JSON-lines 会话调用 |
| **离线统一工作台**（[离线统一工作台](browser.md)） | `tools/eq_delivery.py` 托管本地 HTTP 门户（`/fylite/`） | 浏览器交互配置 0D/1.5D 脉冲、磁平衡工作流（Solov’ev）与 UQ 后验剖面可视化 |

## 推荐阅读顺序

1. **安装与构建**：[安装与运行](install.md) → [快速上手](quickstart.md)
2. **三大入口深入**：[命令行用法](cli.md) · [Python 用法](python.md) · [离线统一工作台](browser.md)
3. **输入结构与结果解读**：[输入模式](input-modes.md) → [结果怎么读](reading-results.md) → [能力与边界](limits.md)
4. **物理专题与约束说明**：[约束与权重](constraints.md) · [正解与演化](forward-and-evolution.md) · [平衡反演](reconstruction.md) · [稳定性与控制](stability-and-control.md)
5. **场景模板与查表参考**：[场景语料](../../scenario/README.md) · [命令行参考](../reference/cli.md) · [API 速查](../reference/api.md) · [保真度边界](../reference/fidelity.md)
