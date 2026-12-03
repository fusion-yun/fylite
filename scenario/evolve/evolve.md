---
title: 典型算例 · 含时演化 (Worked Example · Time Evolution)
---

# 含时演化：多通道随时间推进

**关注的问题**：在给定装置几何与辅助加热功率下，电子与离子能量通道、粒子密度及极向磁通剖面如何随时间协同演化，并核对宏观守恒残差与 `fylite:trust_badge`。

## 1. 通用脉冲 L0 / L1 / 预设调用

使用内置静态内核版 `fy` 可直接基于内置合成装置或公开预设运行 1.5D 演化：

```bash
# 使用内置合成装置运行 L0 1.5D 演化
fy --nobanner run 1.5d-evolve --device generic-d --ip_a 600000 --t_end_s 0.2 -o rec-15d/

# 查看公开算例计划（如 ITER / SPARC / MAST-U / JT-60SA）
fy --nobanner run model --preset evolve-iter-15ma --dry-run
```

## 2. 输出与验收判据读法

- `equilibrium.fyo.jsonld` / `core_profiles.fyo.jsonld` / `summary.fyo.jsonld`：按 IMAS DD `4.1.1` 组织的结果文档；可通过 `--format imas-hdf5` 直接导出 `imas/master.h5` 数据入口。
- `record.jsonld` 中的 `fylite:trust_badge`（schema `fylite.trust-badge/1`）忠实报告守恒残差、步长限制与参数有效域，绝不将未开启通道的零值伪装为实测为零，也不把回退结果静默标为全精度。

更多 L1 TOML 配置字段见 [输入模式与装置契约](../../docs/guide/input-modes.md) 与 [结果怎么读](../../docs/guide/reading-results.md)。
