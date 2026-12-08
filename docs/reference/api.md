---
title: Python SDK 与宿主协议参考 (API Reference)
---

# Python SDK 与宿主协议参考

FyLite 的 Python 包位于 [`python/fylite/`](../../python/fylite/)（[__init__.py](../../python/fylite/__init__.py)、[client.py](../../python/fylite/client.py)、[result.py](../../python/fylite/result.py)、[xarray_io.py](../../python/fylite/xarray_io.py)、[plot.py](../../python/fylite/plot.py)、[external.py](../../python/fylite/external.py)、[tight_coupling.py](../../python/fylite/tight_coupling.py)），要求 **Python 3.14+**。当编译了可选 PyO3 扩展 `fylite._native`（默认包含 `builtin-kernel,diag`，亦可用 `--no-default-features` 编译纯引擎版）时默认走进程内直调，否则透明回退到原生 `fy` CLI / `fy serve stdio` JSON-lines 协议，并按需支持 FYO（IMAS DD 4.1.1）多维 `xarray.Dataset` 导出（`fylite[scientific]`）与 Matplotlib 快速绘图（`fylite[plot]`）。

## 1. 模块级便捷函数（六动词 + `help`）

与 [命令行参考](cli.md) 一致，下列符号全部由 `fylite` 顶层导出（`__all__`），已退役的旧物理别名不再保留活别名，调用时给出明确迁移 `AttributeError`：

```python
# 子模块、核心类型与后端探测
external         # fylite.external (ExternalPlan / run_cli，详见 external-operators.md)
tight_coupling   # fylite.tight_coupling (PortSpec / CoupledNode / solve_coupled_jfnk，详见 tight-coupling.md)
plot             # fylite.plot (plot_equilibrium / plot_radial_profiles / plot_timeseries / plot_posterior_band，需 fylite[plot])
has_native_backend() -> bool
resolve_fy_binary(fy_bin: str | os.PathLike[str] | None = None) -> Path

# 六个正交动词 + help
run(
    target: str | os.PathLike[str],
    *args: Any,
    device: str | None = None,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    observations: str | os.PathLike[str] | None = None,
    shot: int | None = None,
    time: float | str | None = None,
    **overrides: Any,
) -> FyResult | dict[str, Any]
# target 示例: "0d-design" | "1.5d-evolve" | "reconstruct" | "pulse.toml"
#            | "eq/solovev" | "eq/reconstruct" | "eq/inspect"
#            | "diag/assimilate" | "diag/uq" | "diag/reconstruct-temporal"

data(action: str, *args: Any, **kwargs: Any) -> Any
# action 示例: "load" (读取落盘目录 -> FyResult) | "toml" (解析 L1 TOML)
#            | "info" | "tables" | "fingerprint" | "verify-record" | "restore-record" | "facts"

list(kind: str = "devices") -> Any
# kind 示例: "devices" | "scenarios" | "presets" | "builtins" | "ops" | "facts" | "kernel" | "platform"

validate(
    *,
    device: str | dict[str, Any] | None = None,
    plan: str | os.PathLike[str] | dict[str, Any] | None = None,
    observations: str | os.PathLike[str] | dict[str, Any] | None = None,
    cert: str | os.PathLike[str] | dict[str, Any] | None = None,
    require_circuit: bool = False,
    require_magnetics: bool = False,
) -> dict[str, Any]

doctor() -> dict[str, Any]
serve(transport: str = "stdio") -> FyClient
help(topic: str | None = None) -> str
```

## 2. `FyClient`（原生扩展 / CLI 自动调度与持久化宿主会话）

需显式切换执行后端（`backend="auto" | "native" | "cli"`，或 `FYLITE_BACKEND`）、指定 `fy` 可执行文件、额外 `--facts` 语料根、历史 `--kernel` 路径、工作目录，或在同一常驻 `fy serve stdio` 进程上连续发出 JSON-lines 请求时，使用 `FyClient`：

```python
class FyClient:
    def __init__(
        self,
        fy_bin: str | os.PathLike[str] | None = None,
        *,
        backend: Literal["auto", "native", "cli"] | None = None,
        facts: list[str] | None = None,
        kernel: str | os.PathLike[str] | None = None,
        workdir: str | os.PathLike[str] | None = None,
    ) -> None: ...
```

### 主要属性与方法

- **后端自省**：`@property backend -> str`（返回 `"native"` 或 `"cli"`）；`auto` 模式在已编译 `fylite._native` 且未显式指定 `fy_bin` / `kernel` 时自动启用进程内原生扩展。
- **上下文管理**：`__enter__() -> FyClient`、`__exit__(...) -> None`、`open_host() -> FyClient`、`close() -> None`（管理持久化 `fy serve stdio` 子进程生命周期）。
- **直连协议调用**（经进程内 `fy serve stdio` 桥接调用，需 `builtin-kernel`）：
  - `host_call(operation: str, **payload: Any) -> Any`
  - `identity() -> dict[str, Any]`
- **环境与六动词主入口**：`version() -> str`、`run(target, ...)`、`data(action, ...)`、`list(kind=...)`、`validate(...)`、`doctor()`、`serve(transport="stdio")`、`help(topic=None)`。

### 2.1 原生扩展模块 `fylite._native`（`fy-py`）

`fylite._native` 暴露以下底层函数及零拷贝视图类型：
- **核心入口**：`capabilities() -> str`、`validate(kind, payload, options_json=None) -> str`、`compile_l1(text, format="toml", device=None, overrides_json=None) -> str`、`dispatch(request_jsonld) -> str`、`run_plan(plan_jsonld, record_dir=None, base_dir=None) -> str`、`run_eq(action, request_json, record_dir) -> str`。
- **零拷贝紧耦合与 Flat Tree**（见 [tight-coupling.md](tight-coupling.md)）：`encode_flat_tree`、`solve_coupled_jfnk`、`ReadOnlyF64View`、`WritableF64View`、`FlatTreeView`、`FlatSegmentView`、`DomainError`、`BranchChangedError`。
- **特性差异**：`capabilities()` 返回 JSON 中的 `builtin_kernel`、`builtin_dida`、`diag_enabled` 与 `features` 字段反映编译特性。以 `cargo build -p fy-py --no-default-features` 编译的无核纯引擎下，`capabilities`、`validate`、`compile_l1`、`encode_flat_tree` 与 `solve_coupled_jfnk` 均完全可用，而依赖物理核的 `dispatch` / `run_plan` / `run_eq` 返回带 `ERR_SCOPE` 前缀的错误。

## 3. `FyResult` 与 `FyError`

### `FyResult` 字段与方法

```python
@dataclass
class FyResult:
    mode: str
    record_dir: Path | None = None
    plan: dict[str, Any]
    record: dict[str, Any]
    outputs: dict[str, dict[str, Any]]
    scalars: dict[str, float]
    run_state: str = "unknown"
    stdout: str = ""
    stderr: str = ""
```

| 成员 | 返回类型 | 说明 |
| :--- | :--- | :--- |
| `@property ids_names` | `list[str]` | 本次运行产出的全部 IDS 名称列表 |
| `@property trust_badge` | `dict[str, Any]` | 解析记录中 `fylite:trust_badge`（schema `fylite.trust-badge/1`） |
| `from_record_dir(record_dir, *, mode="loaded")` | `FyResult` | 类方法：从落盘运行目录恢复 `FyResult`（对应 `fy.data("load", ...)`） |
| `ids(name: str)` | `dict[str, Any]` | 获取指定 IDS 完整文档字典 |
| `trust_summary()` | `str` | 格式化可读的置信状态摘要（`tier` / `status` / 守恒与回退说明） |
| `to_numpy(ids_name="summary", path="time")` | `Any` | 按需将指定 IDS 路径导出为 `numpy.ndarray`（运行时按需导入 NumPy） |
| `to_xarray(ids_name="summary", *, squeeze=False)` | `Any` | 按需将 FYO（IMAS DD 4.1.1）嵌套多维 IDS（`equilibrium` / `core_profiles` / `core_sources` / `core_transport` / `pf_active` / `summary` / `uq` 等）导出为 `xarray.Dataset`，使用规范 DD 4.1.1 路径作为变量名并保留 `fyo_path`、`units` 与 `*_error_upper`/`*_error_lower`（运行时按需导入 NumPy/xarray） |
| `plot_equilibrium(**kwargs)` | `(Figure, Axes)` | 快捷绘制平衡等值面与边界（委托 `fylite.plot.plot_equilibrium`） |
| `plot_profiles(**kwargs)` | `(Figure, list[Axes])` | 快捷绘制径向剖面（委托 `fylite.plot.plot_radial_profiles`） |
| `plot_timeseries(**kwargs)` | `(Figure, list[Axes])` | 快捷绘制脉冲时序（委托 `fylite.plot.plot_timeseries`） |
| `plot_posterior(**kwargs)` | `(Figure, Axes)` | 快捷绘制后验置信误差带（委托 `fylite.plot.plot_posterior_band`） |

### 3.1 快速绘图函数（`fylite.plot`）

`fylite.plot`（`pip install 'fylite[plot]'`）在运行时惰性导入 `numpy` 与 `matplotlib.pyplot`，均兼容 `FyResult`、FYO `xarray.Dataset` 与原始 `fyo:*` 字典：

- `plot_equilibrium(source, *, time_index=-1, time=None, levels=20, filled=True, show_boundary=True, show_axis=True, show_xpoints=True, show_q_profile=False, ax=None, cmap="viridis", title=None, save_path=None, **contour_kwargs)`
- `plot_radial_profiles(source, *, variables=None, ids_name="core_profiles", time_index=-1, time=None, show_uncertainty=True, ncols=2, axes=None, title=None, save_path=None, **plot_kwargs)`
- `plot_timeseries(source, *, variables=None, ids_name="summary", show_uncertainty=True, ncols=2, axes=None, title=None, save_path=None, **plot_kwargs)`
- `plot_posterior_band(source=None, *, x=None, mean=None, std=None, lower=None, upper=None, aleatoric_std=None, epistemic_std=None, profile=None, observations=None, holdout=None, sigma_levels=(1.0, 2.0), xlabel=None, ylabel=None, label="Posterior mean", ax=None, title=None, save_path=None, **plot_kwargs)`

### `FyError` 异常

非零退出或门控拒绝时统一抛出 `FyError(RuntimeError)`：

| 属性 | 类型 | 说明 |
| :--- | :--- | :--- |
| `returncode` | `int` | 原生子进程退出码（`1` 为组合后拒绝，`2` 为参数或组合前失败） |
| `command` | `list[str] \| None` | 触发错误的完整命令行序列 |
| `stage` | `str \| None` | 拒绝发生阶段（`compose` / `device` / `measurements` / `kernel` 等） |
| `stdout` / `stderr` | `str` | 原生标准输出与错误文本 |
| `record` | `dict[str, Any] \| None` | 若写入了运行记录，则为解析后的 `record.jsonld` 字典 |

## 4. `fy serve stdio` JSON-lines 宿主桥接协议

`fy serve stdio`（直接调度进程内静态链接的 `fylite_kernel` 文档核）从标准输入按行读取 JSON 请求并向标准输出按行写回 JSON 响应：

- **请求格式**：`{"operation": "<op-name>", ...payload}`
- **成功响应**：`{"ok": true, "result": <value>}`
- **失败响应**：`{"ok": false, "error": "<message>"}`

受支持的操作集（`operation`，见 [`fy/src/cli/host.rs`](../../fy/src/cli/host.rs) 与物理核文档桥接）：

| 类别 | 操作名称 |
| :--- | :--- |
| 会话与身份 | `identity`、`device`、`case`、`tree`、`tree-output`、`batch` |
| 计划与延拓 | `prepare`、`canonical`、`continue`、`check-carried`、`carry-tree`、`geometry-transition` |
| 通用脉冲窗口 | `evolve-window-response`、`publish-pulse`、`pulse-contract` |

## 5. 仓库附属验证与门禁工具

- [`tools/validate_physics.py`](../../tools/validate_physics.py)：离线物理案例回归与公开算子/预设覆盖率校验工具（`list`、`run --case/--suite/--all`）。
- `fy validate --cert <CERT>`：Fail-closed 标定证书校验器（核查 `device`、`shot > 0`、整数 `time_ns`、唯一通道与有限正 `sigma`、可选 SPD `covariance`、`stages`、`owner_signoff` 及 64 位小写 `sha256`）。
- [`tools/check_three_repo_locks.mjs`](../../tools/check_three_repo_locks.mjs) / [`tools/check_frontend.mjs`](../../tools/check_frontend.mjs)：三仓依赖锁、文档链接与 `SpWorkbench` 插件清单/退役清理一致性门禁。
