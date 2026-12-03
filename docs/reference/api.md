---
title: Python SDK 与宿主协议参考 (API Reference)
---

# Python SDK 与宿主协议参考

FyLite 的 Python 包位于 [`python/fylite/`](../../python/fylite/)（[__init__.py](../../python/fylite/__init__.py)、[client.py](../../python/fylite/client.py)、[result.py](../../python/fylite/result.py)），要求 **Python 3.14+**。包核心仅使用 Python 标准库，通过子进程或持久化 `fy host` JSON-lines 协议调用原生 `fy` 二进制，并按需支持 NumPy 与 xarray 导出。

## 1. 模块级便捷函数

下列符号全部由 `fylite` 顶层导出（`__all__`）：

```python
resolve_fy_binary(fy_bin: str | os.PathLike[str] | None = None) -> Path
doctor() -> dict[str, Any]
validate(
    *,
    device: str | None = None,
    plan: str | os.PathLike[str] | None = None,
    observations: str | os.PathLike[str] | None = None,
    require_circuit: bool = False,
    require_magnetics: bool = False,
) -> dict[str, Any]
list_devices() -> list[dict[str, Any]]
list_scenarios() -> list[dict[str, Any]]

design_0d(
    device: str = "generic-d",
    *,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    **overrides: Any,
) -> FyResult

evolve_15d(
    device: str = "generic-d",
    *,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    **overrides: Any,
) -> FyResult

reconstruct(
    device: str = "generic-d",
    *,
    observations: str | os.PathLike[str] | None = None,
    shot: int | None = None,
    time: float | str | None = None,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    **overrides: Any,
) -> FyResult

run_config(
    config_path: str | os.PathLike[str],
    *,
    device: str | None = None,
    record_dir: str | os.PathLike[str] | None = None,
    dry_run: bool = False,
    snapshot_every: float | None = None,
    resume: str | os.PathLike[str] | None = None,
    **overrides: Any,
) -> FyResult

assimilate(
    request_or_path: dict[str, Any] | str | os.PathLike[str],
    *,
    record_dir: str | os.PathLike[str] | None = None,
    subcommand: str = "assimilate",
) -> FyResult | dict[str, Any]

uq(
    request_or_path: dict[str, Any] | str | os.PathLike[str],
    *,
    record_dir: str | os.PathLike[str] | None = None,
    subcommand: str = "uq",
) -> FyResult | dict[str, Any]
```

## 2. `FyClient`（持久化宿主会话与自定义路径）

需要显式指定 `fy` 可执行文件、额外 `--facts` 语料根、外部 `--kernel` 动态库、工作目录，或在同一常驻 `fy host` 进程上连续发出低延迟 JSON-lines 请求时，使用 `FyClient`：

```python
class FyClient:
    def __init__(
        self,
        fy_bin: str | os.PathLike[str] | None = None,
        *,
        facts: list[str] | None = None,
        kernel: str | os.PathLike[str] | None = None,
        workdir: str | os.PathLike[str] | None = None,
    ) -> None: ...
```

### 主要方法

- **上下文管理**：`__enter__() -> FyClient`、`__exit__(...) -> None`、`open_host() -> FyClient`、`close() -> None`（管理持久化 `fy host` 子进程生命周期）。
- **直连协议调用**（需已挂载外部 `libfylite_kernel.so`，否则返回 `"kernel identity unavailable"` 等拒收错误）：
  - `host_call(operation: str, **payload: Any) -> Any`
  - `identity() -> dict[str, Any]`
- **环境与列表**（无需外部内核 `.so` 即可运行）：`version() -> str`、`doctor() -> dict[str, Any]`、`validate(...) -> dict[str, Any]`、`list_devices() -> list[dict[str, Any]]`、`list_scenarios() -> list[dict[str, Any]]`、`load_toml_config(path) -> dict[str, Any]`（依赖 Python 标准库 `tomllib`）。
- **物理运行**：`design_0d(...)`、`evolve_15d(...)`、`reconstruct(...)`、`run_config(...)`、`assimilate(...)`、`uq(...)`，签名与同名模块函数一致（其中通用脉冲与 `fy diag` 开箱即用）。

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
| `ids(name: str)` | `dict[str, Any]` | 获取指定 IDS 完整文档字典 |
| `trust_summary()` | `str` | 格式化可读的置信状态摘要（`tier` / `status` / 守恒与回退说明） |
| `to_numpy(ids_name="summary", path="time")` | `Any` | 按需将指定 IDS 路径导出为 `numpy.ndarray`（运行时按需导入 NumPy） |
| `to_xarray(ids_name="summary")` | `Any` | 按需将指定 IDS 导出为 `xarray.Dataset`（运行时按需导入 xarray） |

### `FyError` 异常

非零退出或门控拒绝时统一抛出 `FyError(RuntimeError)`：

| 属性 | 类型 | 说明 |
| :--- | :--- | :--- |
| `returncode` | `int` | 原生子进程退出码（`1` 为组合后拒绝，`2` 为参数或组合前失败） |
| `command` | `list[str] \| None` | 触发错误的完整命令行序列 |
| `stage` | `str \| None` | 拒绝发生阶段（`compose` / `device` / `measurements` / `kernel` 等） |
| `stdout` / `stderr` | `str` | 原生标准输出与错误文本 |
| `record` | `dict[str, Any] \| None` | 若写入了运行记录，则为解析后的 `record.jsonld` 字典 |

## 4. `fy host` JSON-lines 宿主桥接协议

`fy host`（文档核操作需通过 `--kernel` 或 `$FYLITE_KERNEL_LIB` 加载 `libfylite_kernel.so`）从标准输入按行读取 JSON 请求并向标准输出按行写回 JSON 响应：

- **请求格式**：`{"operation": "<op-name>", ...payload}`
- **成功响应**：`{"ok": true, "result": <value>}`
- **失败响应**：`{"ok": false, "error": "<message>"}`

受支持的操作集（`operation`，由内置原生文档桥接实现）：

| 类别 | 操作名称 |
| :--- | :--- |
| 会话与身份 | `identity`、`device`、`case`、`tree`、`tree-output`、`batch` |
| 计划与延拓 | `prepare`、`canonical`、`continue`、`check-carried`、`carry-tree`、`geometry-transition` |
| 通用脉冲窗口 | `evolve-window-response`、`publish-pulse`、`pulse-contract` |

## 5. 仓库附属 Python 运维工具

- [`tools/eq_delivery.py`](../../tools/eq_delivery.py)：纯标准库离线交付宿主与打包工具（`package`、`verify-install`、`serve`、`import-artifacts`、`fetch-artifacts`、`probe`、`run`）。
- [`tools/validate_calibration_cert.py`](../../tools/validate_calibration_cert.py)：Fail-closed 标定证书校验器（核查 `device`、`shot > 0`、整数 `time_ns`、唯一通道与有限正 `sigma`、可选 SPD `covariance`、`stages`、`owner_signoff` 及 64 位小写 `sha256`）。
