---
title: SpWorkbench 节点库集成
---

# SpWorkbench 节点库集成

SpWorkbench 独立构建和发布通用 Node 编辑器。FyLite 以节点库接入，`fy serve` 的回环 API 提供算子、工作流模板、校验、执行和运行产物。FyLite CLI 与原生动态库分别打包。

## 1. 典型场景交互 Viewer（5 类视图插件）

[科学视图清单（BUILTIN_VIEWS / `spo:View`）](../../fy/src/cli/workflow/mod.rs)与内置算子、工作流同源维护，运行时通过 `GET /fylite/workbench/plugins/scientific-views.json` 提供（并在 `GET /api/v1/workflow/builtins` 与 `ops` 中关联 `recommended_views` / `presentation`）。前端从 `GET /api/v1/runs/:id/artifacts` 查找科学制品，再通过 `GET /api/v1/runs/:id/artifact?name=<name>` 读取。下表列出视图声明对应的输入制品。[原生路由](../../fy/src/serve/mod.rs)

| 视图 `id` | `plot_kind` | 适用场景 | 交互能力与数据源 |
| :--- | :--- | :--- | :--- |
| `equilibrium` | `eq2d` | 2D 磁平衡（`fy run eq`） | `equilibrium.fyo.jsonld` / `workflow_record.jsonld`：2D $\psi(R,Z)$ 等值线/热图切换、边界与磁轴、$q(\psi_N)$ 曲线与时间片 |
| `radial-profiles` | `profile` | 1.5D 输运剖面（`fy run pulse`） | `core_profiles.fyo.jsonld` + `equilibrium.fyo.jsonld`：$T_e$、$T_i$、$n_e$、$q$ 剖面、$T_e(0)/T_i(0)/n_e(0)$ KPI 与时间片滑动切换 |
| `pulse-summary` | `summary` | 0D/1.5D 脉冲时序（`fy run design` / `fy run pulse`） | `summary.fyo.jsonld`：$I_p$、$W_{\text{th}}$、$P_{\text{aux}}$、$P_{\text{rad}}$ 时序波形及终态 $q_{95}/\beta_N$ KPI |
| `diag-uq` | `dida_uq` | 诊断同化与 UQ（`fy run diag`） | `door_record.json` / `diag_reconstruct.json`：时序反演预测曲线及 $\pm 1\sigma$ 后验不确定度带与守恒误差 KPI |
| `param-sweep` | `sweep` | 1D/2D 参数扫描（`fy run --param` / `--grid`） | `sweep.jsonld` / `scan.jsonld`：1D 扫描曲线，及 2D 扫描输出场等值线/热图与多输出轴切换 |

## 2. 编译与启动

```bash
# 在 FyLite 仓库构建 CLI
cargo build --locked --release -p fy --features serve --bin fy

# 在相邻的 SpWorkbench 仓库启动 API 和开发前端
cd ../SpWorkbench
node typescript/gui/scripts/dev-fy.mjs --fy ../fylite/target/release/fy --personal-root ~/fylite-personal-runs
```

打开终端给出的 SpWorkbench 地址。独立部署前端时，将 `/api/v1/` 和 `/fylite/workbench/plugins/` 同源代理到 `fy serve` 的回环端口。

`fy serve` 绑定 `127.0.0.1`，校验 `Host`、`Origin`、请求令牌与 `--personal-root` 路径边界。
