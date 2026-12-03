---
title: 典型算例 · 诊断分析与反演 (Worked Example · Reconstruction & Tomography)
---

# 诊断分析：平衡反演与弦层析

FyLite 的分析路径支持面向磁测与多诊断联合约束的二维平衡反演（`reconstruct`、`fy diag`）以及解析弦层析示例。

## 1. 原生双视角弦层析示例（`code/tomography`）

[`tomography-native.jsonld`](tomography-native.jsonld) 提供自包含的双视角 36 弦（18 竖直 + 18 水平）Fourier–Bessel 层析反演计划，输入与读数均由独立解析高斯发射率模型构造，不依赖外部实验库：

```bash
fy --nobanner run tomography-native.jsonld --dry-run
```

- 正则化模式支持 `reg = "truncation"`（基于奇异值截断与模数阶数截断）与 `reg = "ridge"`（显式 Tikhonov 正则）。
- 单视角垂直弦组条件数病态，双视角扇形交汇弦组可准确重建 $(m, l)$ 模态分布与反演半径。

## 2. 综合诊断同化与 UQ（`fy diag`）

针对包含磁探针、通量环与 Thomson 散射剖面的观测请求，可通过内置 `fy diag` 或 Python SDK [`fylite.assimilate` / `fylite.uq`](../../docs/guide/python.md) 获取后验标量 $1\sigma$、剖面置信带与残差报告，详见 [平衡反演与诊断同化](../../docs/guide/reconstruction.md)。
