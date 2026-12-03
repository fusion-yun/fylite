---
title: Python 用法 (Using the Python Package)
---

# Python 用法

FyLite 提供基于 **Python >= 3.14** 纯标准库实现的轻量级 SDK（位于 [`python/fylite/`](../../python/fylite/__init__.py)）。它通过无横幅子进程与持久化 `fy host` JSON-lines 桥直接驱动原生 `fy` 二进制，无需编译 Python C 扩展，也不强绑定第三方重型依赖。

## 安装与定位 `fy`

```bash
# 本地可编辑安装（或直接 export PYTHONPATH=python）
python3.14 -m pip install -e python/

# 如需调用 .to_numpy() / .to_xarray()，安装可选科学计算依赖
python3.14 -m pip install -e "python/[scientific]"
```

SDK 查找 `fy` 可执行文件的优先级为：`FyClient(fy_bin=...)` → `$FY_BIN` → 仓根 `target/release/fy` → `target/debug/fy` → `$PATH` 中的 `fy`。

## 五行快速运行

```python
import fylite as fy

print(fy.doctor()["ok"])
check = fy.validate(device="generic-d", require_circuit=True, require_magnetics=True)
res = fy.design_0d("generic-d", ip_a=600_000, t_end_s=0.2)
print(res.run_state, res.ids_names)
print(res.trust_summary())
```

## 常用高级任务

### 1. 1.5D 输运演化与标量/数组提取

```python
import fylite as fy

res = fy.evolve_15d(
    "generic-d",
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

# 访问原始 IDS JSON-LD 字典
eq = res.ids("equilibrium")

# 惰性导出为 NumPy ndarray 或 xarray.Dataset（需安装 fylite[scientific]）
ip_arr = res.to_numpy(ids_name="summary", path="global_quantities/ip/value")
ds_summary = res.to_xarray(ids_name="summary")
```

### 2. 运行 L1 TOML/YAML 配置或 L2 JSON-LD 计划

```python
import fylite as fy

# 预检与干跑（dry_run=True 不落盘）
plan_preview = fy.run_config("pulse.toml", dry_run=True)
print(plan_preview.run_state)  # "dry-run"

# 实际运行并显式覆盖部分参数
res = fy.run_config("pulse.toml", record_dir="/tmp/fy-py-l1", ip_a=650_000)
```

### 3. 诊断同化与 UQ（`fy diag` 封装）

```python
import fylite as fy

# 支持传入 Python dict（SDK 自动落盘临时 JSON）或已有请求文件路径
assim_res = fy.assimilate("dida_request.json", record_dir="/tmp/fy-py-assim")
uq_res = fy.uq("dida_request.json", record_dir="/tmp/fy-py-uq")

# 指定其他 diag 子命令（例如时序平滑 reconstruct-temporal）
temporal = fy.assimilate("temporal_req.json", subcommand="reconstruct-temporal")
```

### 4. 使用 `FyClient` 管理外置语料与会话调用

`FyClient` 支持统一配置外部语料路径（`facts=...`）、自定义 `fy` 二进制或工作目录，并直接在原生 `fy` 上运行 `version()`、`doctor()`、`validate()`、`design_0d()`、`evolve_15d()`、`run_config()`、`assimilate()` 与 `uq()`（无需外挂动态内核）：

```python
from fylite import FyClient, FyError

try:
    with FyClient(facts=["/path/to/external-facts"]) as client:
        print("fy version:", client.version())
        print("doctor ok:", client.doctor()["ok"])

        res = client.design_0d("generic-d", ip_a=550_000, t_end_s=0.1)
        print(res.trust_summary())

        # 内置静态内核 Release 版也可直接通过持久化 fy host 会话调用 identity()：
        ident = client.identity()
        print("kernel_version:", ident.get("kernel_version"), "abi:", ident.get("abi"))
except FyError as exc:
    print(f"失败阶段={exc.stage}, 退出码={exc.returncode}, 信息={exc}")
```

`FyError` 保留 `.returncode`、`.stage`（如 `compose`、`device`、`host`）、`.command`、`.stderr` 与 `.stdout`，便于自动化流水线记录完整拒绝原因。完整函数签名与类型说明见 [API 速查](../reference/api.md)。
