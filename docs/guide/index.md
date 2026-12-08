---
title: 怎么开始 (Getting Started)
---

# 怎么开始

本手册回答两个核心问题：**怎么根据目标构建配置把 FyLite 跑起来**（通用零内核引擎或完整内置物理算子），以及 **算出来的结果该怎么读与判断边界**。全部章节汇总见 [文档总览](../INDEX.md)。

## 三种使用入口

| 入口 | 适用方式 | 适合场景 |
| :--- | :--- | :--- |
| **原生 `fy` 命令行**（[命令行用法](cli.md)） | 单可执行文件 `fy`（围绕 `run`/`data`/`list`/`validate`/`doctor`/`serve` 六个核心动词 + `help` 组织；支持纯引擎 `cli_core`/`cli_static` 或默认全内置 `cli,static`） | 多物理工作流 DAG 与外部算子调用、IMAS IDS / EQDSK 格式转换与 COCOS 标准化，以及内置 0D/1.5D 脉冲、平衡分析、2D 扫描与 `fy run diag` 同化 UQ |
| **Python 3.14 SDK / 原生扩展**（[Python 用法](python.md)） | 纯标准库 SDK + 可选 PyO3 `fylite._native`（默认或 `--no-default-features` 无内核纯引擎），按需导出 NumPy / xarray | 科研批处理、进程内零拷贝 `tight_coupling` 耦合求解、持久化 `fy serve stdio` 会话调用 |
| **SpWorkbench 节点库**（[集成指南](browser.md)） | 原生 `fy serve` 无头回环 API 与视图清单（Fail-closed 禁止 `ext/*` 外部算子） | 向外部 `SpWorkbench` 提供内置算子目录、校验、原生执行与运行产物读取接口 |

## 推荐阅读顺序

1. **安装与构建**：[安装与运行](install.md) → [快速上手](quickstart.md)
2. **三大入口深入**：[命令行用法](cli.md) · [Python 用法](python.md) · [SpWorkbench 节点库集成](browser.md)
3. **输入结构与结果解读**：[输入模式](input-modes.md) → [结果怎么读](reading-results.md) → [能力与边界](limits.md)
4. **物理专题与约束说明**：[约束与权重](constraints.md) · [正解与演化](forward-and-evolution.md) · [平衡反演](reconstruction.md) · [稳定性与控制](stability-and-control.md)
5. **场景模板与查表参考**：[场景语料](../../scenario/README.md) · [命令行参考](../reference/cli.md) · [外部物理模块](../reference/external-operators.md) · [零拷贝紧耦合](../reference/tight-coupling.md) · [API 速查](../reference/api.md) · [保真度边界](../reference/fidelity.md)
