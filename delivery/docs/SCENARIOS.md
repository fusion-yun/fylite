# 工作台计算场景说明

离线统一门户（`/fylite/`）覆盖以下公开计算场景：

- **0D/1.5D 通用脉冲工作台（`/fylite/pulse/`）**：调用原生 `fy run 0d-design` / `1.5d-evolve` 支持内置合成装置 `generic-d`、`generic-st` 与 `generic-iter`，实时产出 6 个 IDS 与 `fylite:trust_badge`。
- **EQ 合成平衡工作台（`/fylite/eq/`）**：包含 `EQ-B0-SOLOVEV` 解析固定边界基准算例，校验 Grad–Shafranov 离散求解收敛与个人目录隔离运行。
- **DIDA 反演与 UQ 视图（`/fylite/dida/`）**：本地离线查看 `fydida.door_record/1` 运行束中的 2D 等值面、剖面后验误差带与残差对比。
