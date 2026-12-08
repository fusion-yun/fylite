---
title: 稳定性与控制 (Stability & Control)
---

# 稳定性与控制

围绕垂直位移不稳定性分析、被动导体抑制、控制回路建模及运行极限交接，FyLite 在装置电路验证、线性控制内核条目与 1.5D 运行包络之间保持严格一致性。

## 1. $n=0$ 垂直不稳定性与被动导电结构

拉长截面托卡马克的高比压/高拉长位形在外部垂直维持场曲率作用下会产生无质量轴对称（$n=0$）垂直失稳趋势，其外部场刚度为：

$$
k = I_p \, \frac{\partial^2 \psi_{\mathrm{ext}}}{\partial Z^2} \quad (k > 0 \text{ 表示存在垂直失稳驱动})
$$

周围真空室壳层与近等离子体被动稳定板通过等离子体-导体耦合梯度 $G_k = \partial M_{pk} / \partial Z_p$ 感应出阻尼涡流，线性质心模式增长率 $\gamma$ 满足如下广义色散关系：

$$
k = \gamma \, I_p^2 \, G^{\mathsf{T}} (\gamma M + R)^{-1} G
$$

- **判读分级**：稳定（`stable`）、阻性壁模式（`resistive-wall`）与理想不稳（`ideal-unstable`）。
- **被动稳定板的决定性影响**：最靠近等离子体的铜/导电被动稳定板对压低 $\gamma$ 起主导作用；若建模时遗漏被动稳定结构或只保留远端壳层，会大幅高估垂直增长率甚至错判可控窗口。因此进行电路与垂直稳定性研究前，建议执行 `fy validate --device ... --require-circuit` 确保主动与被动导体段完备。
- **准静态力平衡适用域**：当额外计入等离子体惯性 $m\gamma^2$ 且满足 $\gamma \ll \sqrt{k/m}$ 时，无质量逐步平衡在阻性壁时间尺度上高度精确；若运行点逼近理想不稳或微秒级快增长区域，需按破裂控制边界移交处理。

## 2. 垂直反馈状态空间模型

将无质量等离子体垂直力平衡通过肖尔（Schur）/秩一修正消元折合进多导体回路互感矩阵：

$$
M^* = M - \frac{I_p^2}{k} G G^{\mathsf{T}}
$$

在小信号线性域内，等离子体位移反作用于多绕组电路，构成标准状态空间方程：

$$
M^* \dot{I} + R I = U_{\mathrm{ctrl}}
$$

该模型可检验开环特征值 $eig(-M^{*-1} R)$ 与色散关系求解结果的一致性，并在快控线圈（IC）限幅、诊断噪声与传感器观测器延迟约束下评估闭环稳定性（相关内核条目包括 `code/vstab`、`code/vertical`、`code/wall`、`code/forces`，见[内核目录参考](../reference/kernels.md)）。

## 3. 边界闭合、SOL 耦合与猝灭移交

在开箱即用的 `1.5d-evolve` / `code/universal_pulse` 脉冲管线中，运行边界与失稳防护通过 `[physics_closure]` 中的显式闭合标志进行跟踪：

- `coupled_sol_divertor`：启用扩展两区（two-point）刮削层/偏滤器耦合，检验 $P_{\mathrm{sep}}$ 与靶板约束并在运行记录输出 `sol_receipt`；
- `eped_pedestal_coupling` 与 `allow_pedestal_fallback`：约束 H 模台基高度与宽度并严格界定回归域外是否允许有记录回退；
- `disruption_quench_handoff`：在密度、安全因子或比压触及破坏运行极限时触发猝灭状态移交，并在结果记录中写入 `quench_receipt`，供下游控制评估与可信度徽章（`fylite:trust_badge`）核验。
