---
title: Python 用法 (Using the Python Package)
---

# Python 用法

FyLite 提供 **Python >= 3.14** 纯标准库 SDK（位于 [`python/fylite/`](../../python/fylite/__init__.py)），在存在已编译的 PyO3 扩展 `fylite._native`（`abi3-py312`，支持全内置或无 `fy-kernel` 的 `--no-default-features` 纯引擎构建）时自动优先走进程内零拷贝 / JSON-LD 调用，未编译 `_native` 时透明回退到持久化 `fy serve stdio` / `fy` CLI 子进程（可通过 `fy.has_native_backend()` 与 `client.backend` 查看当前模式）。

## 安装与定位 `fy`

```bash
# 本地可编辑安装（或直接 export PYTHONPATH=python）
python3.14 -m pip install -e python/

# 如需调用 .to_numpy() / .to_xarray()，安装可选科学计算依赖
python3.14 -m pip install -e "python/[scientific]"

# 如需调用快速绘图（fylite.plot / res.plot_*()），安装绘图依赖或全量安装
python3.14 -m pip install -e "python/[plot]"
python3.14 -m pip install -e "python/[all]"
```

SDK 查找 `fy` 可执行文件的优先级为：`FyClient(fy_bin=...)` → `$FY_BIN` → 仓根 `target/release/fy` → `target/debug/fy` → `$PATH` 中的 `fy`。

## 五行快速运行

```python
import fylite as fy

# 查看后端模式（"native" 或 "cli"）、帮助摘要及能力声明
print("has_native_backend:", fy.has_native_backend())
print(fy.help())
print("doctor ok:", fy.doctor()["ok"])
check = fy.validate(device="generic-d", require_circuit=True, require_magnetics=True)
res = fy.run("0d-design", device="generic-d", ip_a=600_000, t_end_s=0.2)
print(res.run_state, res.ids_names)
print(res.trust_summary())
```

## 常用高级任务

### 1. 1.5D 输运演化与标量/数组提取

```python
import fylite as fy

res = fy.run(
    "1.5d-evolve",
    device="generic-d",
    ip_a=600_000,
    te0_ev=3200.0,
    ne0_m3=5.0e19,
    t_end_s=0.1,
    dt_s=0.02,
    record_dir="/tmp/fy-py-15d",
)

print("run_state:", res.run_state)
print("trust_badge:", res.trust_summary())
print("scalars:", res.scalars)

# 访问原始 IDS 字典，或从已有落盘目录恢复 FyResult
eq = res.ids("equilibrium")
reloaded = fy.data("load", "/tmp/fy-py-15d")

# 惰性导出为 NumPy ndarray 或 FYO (IMAS DD 4.1.1) 多维 xarray.Dataset（需安装 fylite[scientific]）
ip_arr = res.to_numpy(ids_name="summary", path="global_quantities/ip/value")
ds_summary = res.to_xarray(ids_name="summary")
ds_eq = res.to_xarray("equilibrium")       # time_slice/profiles_1d/*, boundary/*, profiles_2d/psi(time, r, z)
ds_cp = res.to_xarray("core_profiles")     # profiles_1d/electrons/*(time, rho_tor_norm), ion/*(time, ion, rho_tor_norm)

# 快速可视化（需安装 fylite[plot]）
res.plot_equilibrium(save_path="/tmp/eq.png")
res.plot_profiles(time_index=[0, -1], save_path="/tmp/profiles.png")
res.plot_timeseries(save_path="/tmp/summary.png")
```

### 2. 快速绘图与 UQ 后验误差带（`fylite[plot]`）

`fylite.plot` 支持直接传入 `FyResult`、FYO `xarray.Dataset` 或原始 JSON-LD 字典，覆盖平衡等值面（`plot_equilibrium`）、径向剖面（`plot_radial_profiles`）、时序演化（`plot_timeseries`）与 DIDA/数组后验不确定度带（`plot_posterior_band`）：

```python
import fylite as fy

# Solov'ev 2D 平衡等值面与 q 剖面并排展示（fy.run("eq/solovev") 直接返回 FyResult）
sol = fy.run("eq/solovev", nr=65, record_dir="/tmp/fy-solovev")
sol.plot_equilibrium(show_q_profile=True, save_path="/tmp/solovev_eq.png")

# 后验均值与 ±1σ / ±2σ / 95% 区间误差带（兼容数组与 DIDA profiles_uq / multi_model_envelope）
fy.plot.plot_posterior_band(
    x=[0.0, 0.25, 0.5, 0.75, 1.0],
    mean=[3000.0, 2400.0, 1600.0, 750.0, 120.0],
    std=[120.0, 100.0, 80.0, 50.0, 20.0],
    xlabel=r"$\rho_{\mathrm{tor,norm}}$",
    ylabel=r"$T_e$ [eV]",
    save_path="/tmp/te_posterior.png",
)
```

> **Jupyter 交互场景示例**：仓库在 [`python/notebooks/`](../../python/notebooks/README.md) 提供了 0D 运行点设计、Solov'ev 2D 平衡、`generic-st` 1.5D 输运演化以及诊断同化与 UQ 后验带 4 个可直接运行的 Notebook。

### 3. 运行 L1 TOML/YAML 配置或 L2 计算计划文档

```python
import fylite as fy

# 预检与干跑（dry_run=True 不落盘）
plan_preview = fy.run("pulse.toml", dry_run=True)
print(plan_preview.run_state)  # "dry-run"

# 实际运行并显式覆盖部分参数
res = fy.run("pulse.toml", record_dir="/tmp/fy-py-l1", ip_a=650_000)
```

### 4. 诊断同化与 UQ（`fy run diag` 封装）

```python
import fylite as fy

# 支持传入 Python dict（SDK 自动落盘临时 JSON）或已有请求文件路径
assim_res = fy.run("diag/assimilate", "dida_request.json", record_dir="/tmp/fy-py-assim")
uq_res = fy.run("diag/uq", "dida_request.json", record_dir="/tmp/fy-py-uq")

# 指定其他 diag 子命令（例如时序平滑 reconstruct-temporal）
temporal = fy.run("diag/reconstruct-temporal", "temporal_req.json")
```

### 5. 外部算子与进程内零拷贝紧耦合（`fylite.external` / `fylite.tight_coupling`）

若需以外部 Python/NumPy 求解器接入 `fy run` `WorkflowGraph` DAG 或直接参与无序列化 JFNK 耦合迭代（不依赖 `fy-kernel` 也可用于纯 `fy-py --no-default-features` 构建）：

```python
import array
from fylite import external, tight_coupling as tc

# 方式 A：编写外部 CLI / shm-worker 算子（能力声明 CapabilityDeclaration）
def solve_step(plan: external.ExternalPlan) -> dict:
    eq = dict(plan.inputs["equilibrium"])
    return {"equilibrium": eq}

# 方式 B：进程内 Buffer Protocol 零拷贝耦合求解（Graph::solve_jfnk 驱动 sp_doc::coupling）
p_x = tc.PortSpec(name="x", width=2, units="keV")
p_y = tc.PortSpec(name="y", width=2, units="keV")

def rhs(inputs, outputs, t_start, dt):
    with memoryview(inputs["x"]) as mv, memoryview(outputs["y"]) as out:
        for i in range(2):
            out[i] = 2.0 * mv[i] + 1.0
    # 亦可在异常工况抛出 tc.DomainError / tc.BranchChangedError

node = tc.CoupledNode(name="heat", inputs=[p_x], outputs=[p_y], solve=rhs)
result = tc.solve_coupled_jfnk(
    [node],
    [p_x],
    {"x": array.array("d", [3.0, 4.0]), "y": array.array("d", [0.0, 0.0])},
    options=tc.JfnkOptions(tolerance=1e-10),
    check_reentrancy=True,
)
```

更多接口参数（含 4 段 Flat Tree `encode_flat_tree`、`run_shm_worker` 与 `FlatTreeView`）见 [外部物理模块接口规范](../reference/external-operators.md) 与 [零拷贝紧耦合与共享内存交换](../reference/tight-coupling.md)；完整示范插件见 [官方插件示例](../../examples/plugins/README.md)。

---

### 6. 使用 `FyClient` 管理外置语料与会话调用

`FyClient` 支持统一配置外部语料路径（`facts=...`）、自定义 `fy` 二进制或工作目录，按六动词 + `help`（`run`、`data`、`list`、`validate`、`doctor`、`serve`、`help`）在原生 `fy` 上运行：

```python
from fylite import FyClient, FyError

try:
    with FyClient(facts=["/path/to/external-facts"]).serve("stdio") as client:
        print("fy version:", client.version())
        print("doctor ok:", client.doctor()["ok"])
        print("devices:", [d["id"] for d in client.list("devices")])

        res = client.run("0d-design", device="generic-d", ip_a=550_000, t_end_s=0.1)
        print(res.trust_summary())

        # 无需外挂动态内核；可通过持久化 fy serve stdio 会话调用 identity() / host_call()：
        # ident = client.identity()
except FyError as exc:
    print(f"失败阶段={exc.stage}, 退出码={exc.returncode}, 信息={exc}")
```

`FyError` 保留 `.returncode`、`.stage`（如 `compose`、`device`、`host`）、`.command`、`.stderr` 与 `.stdout`，便于自动化流水线记录完整拒绝原因。完整函数签名与类型说明见 [API 速查](../reference/api.md)。
