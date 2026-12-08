---
title: 正解与演化 (Forward Solve & Evolution)
---

# 正解与演化

本页介绍 FyLite 的两类前向计算能力：**开箱即用的 0D/1.5D 通用脉冲管线（`code/universal_pulse`）** 与 **电磁回路耦合自由边界演化模型**。

## 1. 0D 运行点设计与 1.5D 耦合演化

通过 `fy run` 的 L0 模式或 L1 TOML/YAML 配置，无需外挂动态内核即可执行：

- **0D 运行点设计（`0d-design` / Python `fy.run("0d-design", ...)`）**：
  基于零维能量、粒子与电流约束模型快速扫描与估算主等离子体参数，用于核对靶标 $I_p$、$B_0$、辅助加热功率与脉冲持续时间的可行性。
  ```bash
  fy --nobanner run 0d-design --device generic-d \
    --ip_a 600000 --b0_t 2.2 --p_ec_w 1500000 --t_end_s 0.5 -o runs/0d-case
  ```
- **1.5D 平衡-输运耦合演化（`1.5d-evolve` / Python `fy.run("1.5d-evolve", ...)`）**：
  将 1D 径向输运（`n_cells` 个通量面单元上的电子/离子热量方程、电流扩散与辅助沉积/自举份额）与 2D 平衡几何度量耦合推进，并可按 `[fidelity]` 与 `[physics_closure]` 精细启闭物理模块（见[保真度边界参考](../reference/fidelity.md)）。

### 断点快照与续算

面向较长放电时程，`code/universal_pulse`（及嵌入式全图传输路径）支持确定性检查点恢复：
- `--snapshot-every <SECONDS>`（默认 `1800`）：在验收时间窗及运行结束时输出校验后的 `pulse-snapshot.json`。
- `--resume <SNAPSHOT>`：从已核验的快照文件恢复续算，不丢失守恒状态。
- `--resume-from <RECORD|DIR>`：续算既有原生演化记录，恢复声明的延拓参数与端口绑定；若在知情条件下变更内核版本或允许滞后数组复位，需显式传入 `--allow-kernel-drift` 或 `--allow-lag-reset`，操作记录会忠实写入运行溯源中。

## 2. 电磁导体回路与自由边界演化原理

静态 Grad–Shafranov 平衡方程本身不包含电阻矩阵 $R$，而在含时演化与反馈控制问题中，全部动态电磁耦合取决于多绕组互感矩阵 $M$、电阻矩阵 $R$ 与等离子体耦合梯度：

$$
M\,\frac{\mathrm{d}I}{\mathrm{d}t} + R\,I + \frac{\mathrm{d}\psi_{\mathrm{plasma}}}{\mathrm{d}t} = U_{\mathrm{ext}}
$$

- **单一装置几何出处**：主动极向场（PF）线圈位置、匝数（电流统一以 **安培·总匝 A·turns** 表述）与被动结构（真空室外壳与稳定板分段几何、电阻率）均来自同一份装置文档（经 `fy validate --device ... --require-circuit` 校验）。
- **被动结构涡流的关键作用**：真空室被动导体在本征时间常数区间内分流外部电压阶跃或等离子体位移带来的感应电动势；关闭被动涡流路径会导致位形漂移速度与 $q_{95}$ 响应出现明显失真。

## 3. 内置典型场景与扩展动态内核

- `scenario/` 目录提供基于内置零版权装置（`generic-d`、`generic-iter`、`generic-st`）的可复现 `input/` 与 `output/` 典型场景（如 `design/generic-d-point`、`pulse/generic-iter-evolve` HDF5 演化、`pulse/generic-st-evolve` 等，详见 [`scenario/README.md`](../../scenario/README.md)）；真实装置专项算例位于私有 `fyFACTS` 仓。
- 对高阶自由边界与专项代码条目（如 `code/forward`、`code/evolve`、`code/evolve_free_boundary`、`code/fixed_boundary` 等 `fyKernel` 内置 62 项 `code/*` 条目，见[内核目录参考](../reference/kernels.md)），已静态编入启用 `builtin-kernel` 的 `fy` 可执行文件中；日常使用优先通过 `fy run eq` / `fy run pulse` / `fy run` 调用（`fy run` 保留为简写兼容入口）。
