# 典型场景 Jupyter Notebook 示例

本目录提供与 [`scenario/`](../../scenario/README.md) 各典型场景一一对应的交互式 Jupyter Notebook，演示如何通过 FyLite Python SDK（`run`、`data`、`list`、`validate`、`doctor`、`serve`、`help`）加载参考结果或实时运行求解、以 **FYO（IMAS DD 4.1.1）** 规范路径导出 `xarray.Dataset`，并使用 `fylite[plot]` 快速绘制平衡等值面、径向剖面、脉冲时序与后验不确定度带。

## 安装与启动

```bash
# 在 fylite 仓根目录下安装完整科学计算与绘图可选依赖（以及 jupyterlab）
python3.14 -m pip install -e "python/[all]" jupyterlab

# 启动 JupyterLab（可从仓根目录或本目录启动）
jupyter lab python/notebooks/
```

## 示例目录

| Notebook | 对应场景清单 | 涵盖内容 |
| :--- | :--- | :--- |
| [`01_design_0d_generic_d.ipynb`](01_design_0d_generic_d.ipynb) | [`design/generic-d-point`](../../scenario/design/generic-d-point/scenario.jsonld) | `fy.data("load", ...)` 与 `fy.run("0d-design", ...)`、置信徽章、`summary` 导出 `xarray.Dataset`、脉冲时序绘图 |
| [`02_equilibrium_2d_solovev.ipynb`](02_equilibrium_2d_solovev.ipynb) | [`eq/generic-d-solovev`](../../scenario/eq/generic-d-solovev/scenario.jsonld) | `fy.run("eq/solovev", ...)`、`profiles_2d/psi(r, z)` 与 COCOS-17 导出、2D 等值面与 `q` 剖面并排绘图 |
| [`03_evolve_15d_generic_st.ipynb`](03_evolve_15d_generic_st.ipynb) | [`pulse/generic-st-evolve`](../../scenario/pulse/generic-st-evolve/scenario.jsonld) | 球形托卡马克 1.5D 多时间片演化的 6 类 FYO IDS 导出（含多离子种类与 PF 线圈）、多时刻径向剖面与线圈电流绘图 |
| [`04_diag_reconstruct_uq.ipynb`](04_diag_reconstruct_uq.ipynb) | [`diag/generic-d-reconstruct`](../../scenario/diag/generic-d-reconstruct/scenario.jsonld) | 诊断同化 `record.jsonld` 加载、2D 重建平衡、`Te`/`ne` 边际与同步后验误差带及参数空间后验分布 |
